//! Linux freedesktop notifications. No message text or contact names leave the app.
use std::{
    collections::{BTreeMap, HashSet, VecDeque},
    future::Future,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use ch_app::{
    App, DesktopNotification, NotificationDelivery, NotificationEvents, NotificationRead,
    NotificationReply, NotificationThread,
};
use futures_util::{StreamExt, future::join_all};
use tauri::{AppHandle, Emitter};
use zbus::{Message, Proxy, proxy::CacheProperties, zvariant::Value};

const SERVICE: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
const BUS_TIMEOUT: Duration = Duration::from_secs(1);
const MAX_DISPLAYED: usize = 128;
const MAX_INLINE_IDS: usize = 4096;
const INLINE_REPLY: &str = "inline-reply";
static NEXT_ACTION: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, PartialEq, Eq)]
enum Action {
    Open,
    Compose,
    MarkRead,
}

struct NotificationActions {
    reply: Option<String>,
    mark_read: Option<String>,
    inline: bool,
}

impl NotificationActions {
    fn new(reaction: bool, can_mark_read: bool, inline: bool) -> Self {
        // A same-thread replacement reuses the numeric ID. Use a new action
        // key for each non-default action on the earlier popup.
        let sequence = NEXT_ACTION.fetch_add(1, Ordering::Relaxed);
        let inline = !reaction && inline;
        let reply = (!reaction && !inline).then(|| format!("reply-{sequence}"));
        let mark_read = (!reaction && can_mark_read).then(|| format!("mark-read-{sequence}"));
        Self { reply, mark_read, inline }
    }

    fn advertised(&self) -> Vec<&str> {
        let mut actions = vec!["default", "Open"];
        if self.inline {
            actions.extend([INLINE_REPLY, "Reply"]);
        } else if let Some(reply) = self.reply.as_deref() {
            actions.extend([reply, "Reply"]);
        }
        if let Some(mark_read) = self.mark_read.as_deref() {
            actions.extend([mark_read, "Mark as read"]);
        }
        actions
    }

    fn invoked(&self, action: &str) -> Option<Action> {
        if action == "default" {
            Some(Action::Open)
        } else if self.reply.as_deref() == Some(action) {
            Some(Action::Compose)
        } else {
            (self.mark_read.as_deref() == Some(action)).then_some(Action::MarkRead)
        }
    }
}

struct Displayed {
    id: u32,
    candidate: DesktopNotification,
    actions: NotificationActions,
    read: Option<NotificationRead>,
    reply: Option<NotificationReply>,
}

type DisplayedThreads = BTreeMap<NotificationThread, Displayed>;

struct Session {
    proxy: Proxy<'static>,
    bus: Proxy<'static>,
    owner: String,
    recipient: Option<String>,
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
    let mut session = bounded(async {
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
            recipient: None,
            signals,
        })
    })
    .await?;
    let capabilities: Result<Vec<String>, ()> = bounded(session.proxy.call("GetCapabilities", &())).await;
    if capabilities.is_ok_and(|caps| caps.iter().any(|cap| cap == INLINE_REPLY)) {
        session.recipient = session.proxy.connection().unique_name().map(ToString::to_string);
    }
    Ok(session)
}

impl Session {
    async fn owns_name(&self) -> bool {
        let result: Result<String, ()> = bounded(self.bus.call("GetNameOwner", &(SERVICE,))).await;
        result.is_ok_and(|owner| owner == self.owner)
    }
}

async fn serve(
    handle: &AppHandle,
    app: &Arc<App>,
    events: &mut NotificationEvents,
    mut session: Session,
) {
    let stop = app.shutdown_signal();
    let mut displayed = DisplayedThreads::new();
    let mut inline_ids = HashSet::new();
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
                let inline_session = session.recipient.is_some();
                if inline_session {
                    if inline_ids.len() == MAX_INLINE_IDS { break 'session; }
                    // NotificationReplied has no action key. Give each popup a fresh
                    // ID and retain all previously assigned IDs on this connection.
                    if let Some(entry) = displayed.remove(&candidate.thread) {
                        close_all(&session.proxy, [entry.id]).await;
                    }
                }
                let replaces = displayed.get(&candidate.thread).map_or(0, |entry| entry.id);
                let reply = if inline_session { app.observe_notification_reply(&candidate).await } else { None };
                let read = app.observe_notification_read(&candidate).await;
                // Recheck popup and sound together after the original read observation.
                let delivery = app.notification_delivery(&candidate).await;
                if delivery == NotificationDelivery::Suppress { continue; }
                let actions = NotificationActions::new(candidate.reaction, read.is_some(), reply.is_some());
                let Ok(id) = notify(&session.proxy, replaces, &candidate, &delivery, &actions).await else { break 'session; };
                if inline_session && !inline_ids.insert(id) {
                    forget(&mut displayed, id);
                    if id != 0 { close_all(&session.proxy, [id]).await; }
                    continue;
                }
                if id != 0 && !app.notification_allowed(&candidate).await {
                    forget(&mut displayed, id);
                    close_all(&session.proxy, [id]).await;
                    continue;
                }
                if id != 0 {
                    remember(&mut displayed, id, candidate, actions, read, reply);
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
                    Some("NotificationReplied") => {
                        // KDE directs this signal to the connection that called Notify.
                        // After reconnect, delayed signals for the old connection
                        // cannot authorize replies even if the daemon repeats an ID.
                        let Some((id, text)) = inline_submission(&signal, &session.owner, session.recipient.as_deref())
                        else { continue; };
                        let Some((thread, _)) = displayed.iter().find(|(_, entry)| {
                            entry.id == id && entry.actions.inline && entry.reply.is_some()
                        }) else { continue; };
                        if !session.owns_name().await { break; }
                        let thread = thread.clone();
                        let Some(entry) = displayed.remove(&thread) else { continue; };
                        if let Some(reply) = entry.reply {
                            let app = app.clone();
                            tauri::async_runtime::spawn(async move {
                                app.reply_to_notification(reply, text).await;
                            });
                        }
                        close_all(&session.proxy, [id]).await;
                    }
                    Some("ActionInvoked") => {
                        let Ok((id, action)) = signal.body().deserialize::<(u32, String)>() else { continue; };
                        let Some((thread, entry)) = displayed.iter().find(|(_, entry)| entry.id == id) else { continue; };
                        let Some(action) = entry.actions.invoked(&action) else { continue; };
                        if !session.owns_name().await { break; }
                        let thread = thread.clone();
                        let Some(entry) = displayed.remove(&thread) else { continue; };
                        match action {
                            Action::MarkRead => {
                                if let Some(read) = entry.read {
                                    let app = app.clone();
                                    tauri::async_runtime::spawn(async move {
                                        app.mark_notification_read(read).await;
                                    });
                                }
                            }
                            Action::Open | Action::Compose => {
                                // The renderer consumes this target even at startup,
                                // when its event listener may not be mounted yet.
                                if app.queue_notification_open(&entry.candidate, action == Action::Compose).await {
                                    let _ = handle.emit("desktop-notification-open", ());
                                    let window_handle = handle.clone();
                                    let _ = handle.run_on_main_thread(move || {
                                        crate::tray::show_window(&window_handle, true);
                                    });
                                }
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

fn inline_submission(signal: &Message, owner: &str, recipient: Option<&str>) -> Option<(u32, String)> {
    let header = signal.header();
    if recipient.is_none()
        || header.destination().map(|name| name.as_str()) != recipient
        || header.sender().map(|name| name.as_str()) != Some(owner)
        || header.member().map(|name| name.as_str()) != Some("NotificationReplied")
    {
        return None;
    }
    let body = signal.body();
    let (id, text) = body.deserialize::<(u32, &str)>().ok()?;
    (id != 0 && NotificationReply::valid_text(text)).then(|| (id, text.to_owned()))
}

fn remember(
    displayed: &mut DisplayedThreads,
    id: u32,
    candidate: DesktopNotification,
    actions: NotificationActions,
    read: Option<NotificationRead>,
    reply: Option<NotificationReply>,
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
            read,
            reply,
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
    let mut hints = sound_hints(delivery);
    if actions.inline {
        hints.insert("x-kde-reply-placeholder-text", Value::from("Type a reply…"));
        hints.insert("x-kde-reply-submit-button-text", Value::from("Send"));
    }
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
    fn quick_actions_match_only_the_display_that_advertised_them() {
        let previous = NotificationActions::new(false, true, false);
        let replacement = NotificationActions::new(false, true, false);
        let previous_actions = previous.advertised();
        let replacement_actions = replacement.advertised();
        assert_eq!(&previous_actions[..2], ["default", "Open"]);
        assert_eq!(previous_actions[3], "Reply");
        assert_eq!(replacement_actions[3], "Reply");
        assert_eq!(previous_actions[5], "Mark as read");
        assert_eq!(previous.invoked(previous_actions[2]), Some(Action::Compose));
        assert_eq!(replacement.invoked(previous_actions[2]), None);
        assert_eq!(replacement.invoked(replacement_actions[2]), Some(Action::Compose));
        assert_eq!(replacement.invoked("default"), Some(Action::Open));
        assert_eq!(replacement.invoked("mark-read"), None);
        assert_eq!(previous.invoked(previous_actions[4]), Some(Action::MarkRead));
        assert_eq!(replacement.invoked(previous_actions[4]), None);
        assert_eq!(replacement.invoked(replacement_actions[4]), Some(Action::MarkRead));

        let unavailable = NotificationActions::new(false, false, false);
        assert_eq!(unavailable.advertised().len(), 4);
        assert_eq!(unavailable.invoked(replacement_actions[4]), None);
        let reaction = NotificationActions::new(true, true, true);
        assert_eq!(reaction.advertised(), ["default", "Open"]);
        assert_eq!(reaction.invoked(previous_actions[2]), None);
        assert_eq!(reaction.invoked(previous_actions[4]), None);
        assert_eq!(reaction.invoked("default"), Some(Action::Open));
    }

    #[test]
    fn inline_button_requires_a_reply_signal_directed_to_the_current_connection() {
        let actions = NotificationActions::new(false, false, true);
        assert_eq!(actions.advertised(), ["default", "Open", "inline-reply", "Reply"]);
        assert_eq!(actions.invoked(INLINE_REPLY), None);
        let signal = |member, sender, destination, text| {
            let builder = Message::signal(PATH, SERVICE, member).unwrap().sender(sender).unwrap();
            let builder = if let Some(destination) = destination {
                builder.destination(destination).unwrap()
            } else {
                builder
            };
            builder.build(&(31_u32, text)).unwrap()
        };
        let submitted = signal("NotificationReplied", ":1.5", Some(":1.9"), "  literal 😀 ");
        assert_eq!(inline_submission(&submitted, ":1.5", Some(":1.9")), Some((31, "  literal 😀 ".into())));
        assert_eq!(inline_submission(&submitted, ":1.6", Some(":1.9")), None);
        assert_eq!(inline_submission(&submitted, ":1.5", Some(":1.10")), None);
        assert_eq!(inline_submission(&submitted, ":1.5", None), None);
        let broadcast = signal("NotificationReplied", ":1.5", None, "  literal 😀 ");
        assert_eq!(inline_submission(&broadcast, ":1.5", Some(":1.9")), None);
        let empty = signal("NotificationReplied", ":1.5", Some(":1.9"), "  \t");
        assert_eq!(inline_submission(&empty, ":1.5", Some(":1.9")), None);
        let clicked = signal("ActionInvoked", ":1.5", Some(":1.9"), "inline-reply");
        assert_eq!(inline_submission(&clicked, ":1.5", Some(":1.9")), None);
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
