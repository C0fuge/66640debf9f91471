//! Linux freedesktop notifications. No message text or contact names leave the app.
use std::{
    collections::{BTreeMap, VecDeque},
    future::Future,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use ch_app::{App, DesktopNotification, NotificationDelivery, NotificationEvents, NotificationThread};
use futures_util::{StreamExt, future::join_all};
use tauri::{AppHandle, Emitter, Manager};
use zbus::{Proxy, proxy::CacheProperties, zvariant::Value};

const SERVICE: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
const BUS_TIMEOUT: Duration = Duration::from_secs(1);
const MAX_DISPLAYED: usize = 128;
static NEXT_REPLY_ACTION: AtomicU64 = AtomicU64::new(1);

struct NotificationActions {
    reply: Option<String>,
}

impl NotificationActions {
    fn new(reaction: bool) -> Self {
        // A same-thread replacement reuses the numeric ID. Use a new action
        // key so a delayed Reply for the earlier notification cannot match it.
        let reply = (!reaction).then(|| {
            let sequence = NEXT_REPLY_ACTION.fetch_add(1, Ordering::Relaxed);
            format!("reply-{sequence}")
        });
        Self { reply }
    }

    fn advertised(&self) -> Vec<&str> {
        let mut actions = vec!["default", "Open"];
        if let Some(reply) = self.reply.as_deref() {
            actions.extend([reply, "Reply"]);
        }
        actions
    }

    fn compose(&self, action: &str) -> Option<bool> {
        if action == "default" {
            Some(false)
        } else {
            (self.reply.as_deref() == Some(action)).then_some(true)
        }
    }
}

struct Displayed {
    id: u32,
    candidate: DesktopNotification,
    actions: NotificationActions,
}

type DisplayedThreads = BTreeMap<NotificationThread, Displayed>;

struct Session {
    proxy: Proxy<'static>,
    bus: Proxy<'static>,
    owner: String,
    signals: zbus::proxy::SignalStream<'static>,
}

pub(crate) fn start(handle: AppHandle, app: Arc<App>) {
    let mut events = app.notification_events();
    let stop = app.shutdown_signal();
    tauri::async_runtime::spawn(async move {
        loop {
            // Keep consuming while offline. A successful reconnect never replays
            // messages that arrived while no notification service was available.
            let connecting = connect();
            tokio::pin!(connecting);
            let session = loop {
                tokio::select! {
                    _ = stop.cancelled() => return,
                    batch = events.recv() => if batch.is_none() { return; },
                    result = &mut connecting => break result,
                }
            };
            if let Ok(session) = session {
                events.discard_pending();
                serve(&handle, &app, &mut events, session).await;
            }
            if stop.is_cancelled() {
                return;
            }
            let retry = tokio::time::sleep(Duration::from_secs(2));
            tokio::pin!(retry);
            loop {
                tokio::select! {
                    _ = stop.cancelled() => return,
                    batch = events.recv() => if batch.is_none() { return; },
                    _ = &mut retry => break,
                }
            }
        }
    });
}

async fn bounded<T>(future: impl Future<Output = zbus::Result<T>>) -> Result<T, ()> {
    tokio::time::timeout(BUS_TIMEOUT, future)
        .await
        .map_err(|_| ())?
        .map_err(|_| ())
}

async fn connect() -> Result<Session, ()> {
    // Bound the entire handshake, including match rule registration.
    bounded(async {
        let connection = zbus::Connection::session().await?;
        let bus = zbus::proxy::Builder::<Proxy<'_>>::new(&connection)
            .destination("org.freedesktop.DBus")?
            .path("/org/freedesktop/DBus")?
            .interface("org.freedesktop.DBus")?
            .cache_properties(CacheProperties::No)
            .build()
            .await?;
        let owner: String = bus.call("GetNameOwner", &(SERVICE,)).await?;
        // Both methods and signal matches are pinned to this unique owner.
        // Numeric notification IDs from a restarted daemon are never reused.
        let proxy = zbus::proxy::Builder::<Proxy<'_>>::new(&connection)
            .destination(owner.clone())?
            .path(PATH)?
            .interface(SERVICE)?
            .cache_properties(CacheProperties::No)
            .build()
            .await?;
        let signals = proxy.receive_all_signals().await?;
        Ok(Session {
            proxy,
            bus,
            owner,
            signals,
        })
    })
    .await
}

impl Session {
    async fn owns_name(&self) -> bool {
        let result: Result<String, ()> = bounded(self.bus.call("GetNameOwner", &(SERVICE,))).await;
        result.is_ok_and(|owner| owner == self.owner)
    }
}

async fn serve(
    handle: &AppHandle,
    app: &App,
    events: &mut NotificationEvents,
    mut session: Session,
) {
    let stop = app.shutdown_signal();
    let mut displayed = DisplayedThreads::new();
    let mut pending = VecDeque::new();
    let mut ticks = tokio::time::interval(Duration::from_millis(250));
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    'session: loop {
        tokio::select! {
            _ = stop.cancelled() => break,
            _ = ticks.tick() => {
                if !session.owns_name().await { break; }
                let mut stale = Vec::new();
                for (thread, entry) in &displayed {
                    if !app.notification_allowed(&entry.candidate).await {
                        stale.push(thread.clone());
                    }
                }
                let ids = stale.into_iter().filter_map(|thread| displayed.remove(&thread).map(|entry| entry.id));
                close_all(&session.proxy, ids).await;
            }
            batch = events.recv() => {
                let Some(batch) = batch else { break; };
                for candidate in batch {
                    if pending.len() == MAX_DISPLAYED { pending.pop_front(); }
                    pending.push_back(candidate);
                }
            }
            _ = std::future::ready(()), if !pending.is_empty() => {
                let Some(candidate) = pending.pop_front() else { continue; };
                if stop.is_cancelled() { break 'session; }
                if !session.owns_name().await { break 'session; }
                if !app.notification_allowed(&candidate).await { continue; }
                if !displayed.contains_key(&candidate.thread) && displayed.len() >= MAX_DISPLAYED
                    && let Some((_, entry)) = displayed.pop_first() {
                    // Eviction is deterministic and closes only our own ID.
                    close_all(&session.proxy, [entry.id]).await;
                }
                let replaces = displayed.get(&candidate.thread).map_or(0, |entry| entry.id);
                // Recheck popup and sound together after any asynchronous eviction/owner lookup.
                let delivery = app.notification_delivery(&candidate).await;
                if delivery == NotificationDelivery::Suppress { continue; }
                let actions = NotificationActions::new(candidate.reaction);
                let Ok(id) = notify(&session.proxy, replaces, &candidate, &delivery, &actions).await else { break 'session; };
                if id != 0 && !app.notification_allowed(&candidate).await {
                    forget(&mut displayed, id);
                    close_all(&session.proxy, [id]).await;
                    continue;
                }
                if id != 0 {
                    remember(&mut displayed, id, candidate, actions);
                }
            }
            signal = session.signals.next() => {
                let Some(signal) = signal else { break; };
                let header = signal.header();
                // Defense in depth in addition to the unique-owner match rule.
                if header.sender().map(|name| name.as_str()) != Some(session.owner.as_str()) { continue; }
                match header.member().map(|name| name.as_str()) {
                    Some("NotificationClosed") => {
                        if let Ok((id, _reason)) = signal.body().deserialize::<(u32, u32)>() {
                            forget(&mut displayed, id);
                        }
                    }
                    Some("ActionInvoked") => {
                        let Ok((id, action)) = signal.body().deserialize::<(u32, String)>() else { continue; };
                        let Some((thread, entry)) = displayed.iter().find(|(_, entry)| entry.id == id) else { continue; };
                        let Some(compose) = entry.actions.compose(&action) else { continue; };
                        if !session.owns_name().await { break; }
                        let thread = thread.clone();
                        let Some(entry) = displayed.remove(&thread) else { continue; };
                        // Core revalidates and stores a pending target.
                        // The renderer also consumes it at startup: an event alone
                        // would be lost while its listener was not mounted.
                        if app.queue_notification_open(&entry.candidate, compose).await {
                            let _ = handle.emit("desktop-notification-open", ());
                            if let Some(window) = handle.get_webview_window("main") {
                                let _ = window.show();
                                let _ = window.unminimize();
                                let _ = window.set_focus();
                            }
                        }
                        close_all(&session.proxy, [id]).await;
                    }
                    _ => {}
                }
            }
        }
    }
    // The pinned owner prevents a shutdown race closing a new daemon's IDs.
    // All closes share one deadline, even when the map is full.
    close_all(&session.proxy, displayed.values().map(|entry| entry.id)).await;
}

fn remember(
    displayed: &mut DisplayedThreads,
    id: u32,
    candidate: DesktopNotification,
    actions: NotificationActions,
) {
    // Keep at most one entry per numeric ID, even if a daemon returns a
    // duplicate. Reply also requires the action key specific to that entry.
    forget(displayed, id);
    displayed.insert(
        candidate.thread.clone(),
        Displayed {
            id,
            candidate,
            actions,
        },
    );
}

fn forget(displayed: &mut DisplayedThreads, id: u32) {
    displayed.retain(|_, entry| entry.id != id);
}

async fn close_all(proxy: &Proxy<'_>, ids: impl IntoIterator<Item = u32>) {
    let closes = ids.into_iter().map(|id| async move {
        let _: zbus::Result<()> = proxy.call("CloseNotification", &(id,)).await;
    });
    let _ = tokio::time::timeout(BUS_TIMEOUT, join_all(closes)).await;
}

fn sound_hints(delivery: &NotificationDelivery) -> std::collections::HashMap<&'static str, Value<'_>> {
    let mut hints = std::collections::HashMap::new();
    let silent = matches!(delivery, NotificationDelivery::Suppress | NotificationDelivery::Silent);
    hints.insert("suppress-sound", Value::from(silent));
    match delivery {
        NotificationDelivery::CustomSound(path) => {
            hints.insert("sound-file", Value::from(path.as_str()));
        }
        NotificationDelivery::Sound => {
            hints.insert("sound-name", Value::from("message-new-instant"));
        }
        NotificationDelivery::Silent | NotificationDelivery::Suppress => {}
    }
    hints
}

async fn notify(
    proxy: &Proxy<'_>,
    replaces: u32,
    candidate: &DesktopNotification,
    delivery: &NotificationDelivery,
    actions: &NotificationActions,
) -> Result<u32, ()> {
    let hints = sound_hints(delivery);
    let body = if candidate.reaction {
        "New reaction"
    } else {
        "New message"
    };
    bounded(proxy.call(
        "Notify",
        &(
            "Contact Hub",
            replaces,
            "",
            "Contact Hub",
            body,
            actions.advertised(),
            hints,
            -1_i32,
        ),
    ))
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reply_key_matches_only_the_display_that_advertised_it() {
        let previous = NotificationActions::new(false);
        let replacement = NotificationActions::new(false);
        let previous_actions = previous.advertised();
        let replacement_actions = replacement.advertised();
        assert_eq!(&previous_actions[..2], ["default", "Open"]);
        assert_eq!(previous_actions[3], "Reply");
        assert_eq!(replacement_actions[3], "Reply");
        assert_eq!(previous.compose(previous_actions[2]), Some(true));
        assert_eq!(replacement.compose(previous_actions[2]), None);
        assert_eq!(replacement.compose(replacement_actions[2]), Some(true));
        assert_eq!(replacement.compose("default"), Some(false));
        assert_eq!(replacement.compose("mark-read"), None);

        let reaction = NotificationActions::new(true);
        assert_eq!(reaction.advertised(), ["default", "Open"]);
        assert_eq!(reaction.compose(previous_actions[2]), None);
        assert_eq!(reaction.compose("default"), Some(false));
    }

    #[test]
    fn native_hints_use_one_audio_source_and_preserve_suppression() {
        let custom = NotificationDelivery::CustomSound("/isolated/synthetic.wav".into());
        let default = NotificationDelivery::Sound;
        let silent = NotificationDelivery::Silent;
        for (delivery, sound_file, sound_name, suppressed) in [
            (&custom, Some("/isolated/synthetic.wav"), false, false),
            (&default, None, true, false),
            (&silent, None, false, true),
        ] {
            let hints = sound_hints(delivery);
            assert_eq!(hints.get("sound-file"), sound_file.map(Value::from).as_ref());
            assert_eq!(hints.contains_key("sound-name"), sound_name);
            assert_eq!(hints["suppress-sound"], Value::from(suppressed));
        }
    }
}
