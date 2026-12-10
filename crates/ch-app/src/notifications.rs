//! Privacy-preserving desktop delivery. Only the Core's owned live-event seam
//! can issue a candidate. Renderer requests cannot manufacture one.
use crate::{App, DirectoryLifetime, relationship::{Rule, notification_rule}};
use ch_core::ingest::Change;
use ch_core::runtime::{Core, CoreChange, DesktopIncoming};
use ch_db::{Db, rusqlite::Connection};
use serde::Serialize;
use std::{sync::{Arc, Mutex}, time::Instant};
use tokio::sync::broadcast::{self, error::RecvError};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NotificationThread {
    pub account_id: String,
    pub chat_id: String,
    pub topic_id: Option<String>,
}

/// Native Rust-only seam for app lock. Set true BEFORE exposing a locked UI,
/// including at startup. Unlock explicitly. Every suppression transition revokes
/// previously issued candidates and pending clicks, even across a quick unlock.
/// No renderer command may set this gate.
#[derive(Clone, Default)]
pub struct NotificationSuppression(Arc<Mutex<Suppression>>);
#[derive(Default)]
struct Suppression {
    locked: bool,
    ghost: bool,
    epoch: u64,
    changed_at: Option<Instant>,
}
impl NotificationSuppression {
    pub fn set_suppressed(&self, value: bool) {
        self.change(|state| std::mem::replace(&mut state.locked, value) != value);
    }
    pub(crate) fn set_ghost(&self, value: bool) {
        self.change(|state| std::mem::replace(&mut state.ghost, value) != value);
    }
    fn change(&self, update: impl FnOnce(&mut Suppression) -> bool) {
        let Ok(mut state) = self.0.lock() else { return; };
        if update(&mut state) {
            state.epoch = state.epoch.wrapping_add(1);
            state.changed_at = Some(Instant::now());
        }
    }
    fn active_epoch(&self, observed_at: Instant) -> Option<u64> {
        let state = self.0.lock().ok()?;
        (!state.locked && !state.ghost && state.changed_at.is_none_or(|changed| observed_at > changed))
            .then_some(state.epoch)
    }
}

#[derive(Clone, Debug)]
pub struct DesktopNotification {
    pub thread: NotificationThread,
    pub sound: bool,
    pub reaction: bool,
    source: DesktopIncoming,
    message_id: String,
    epoch: u64,
}

pub struct NotificationEvents {
    events: broadcast::Receiver<CoreChange>,
    gate: Gate,
}
#[derive(Clone)]
struct Gate {
    core: Arc<Core>,
    db: Arc<Mutex<Db>>,
    _directory: DirectoryLifetime,
    stop: tokio_util::sync::CancellationToken,
    suppression: NotificationSuppression,
}
impl Gate {
    fn current(&self, n: &DesktopNotification) -> bool {
        !self.stop.is_cancelled()
            && !self.core.storage_failed()
            && n.source.is_current()
            && self.suppression.active_epoch(n.source.observed_at()) == Some(n.epoch)
    }
    async fn allowed(&self, n: DesktopNotification) -> bool {
        let gate = self.clone();
        tokio::task::spawn_blocking(move || {
            if !gate.current(&n) {
                return false;
            }
            let db = gate.db.lock().unwrap_or_else(|e| e.into_inner());
            eligible(db.conn(), &n).unwrap_or(false) && gate.current(&n)
        })
        .await
        .unwrap_or(false)
    }
}
impl NotificationEvents {
    pub fn discard_pending(&mut self) {
        while let Ok(_) | Err(broadcast::error::TryRecvError::Lagged(_)) = self.events.try_recv() {}
    }
    /// A lagged stream discards missed alerts. It never reconstructs alerts from
    /// cache/history or replays events on reconnect.
    pub async fn recv(&mut self) -> Option<Vec<DesktopNotification>> {
        loop {
            let event = tokio::select! {
                _=self.gate.stop.cancelled()=>return None,
                event=self.events.recv()=>event,
            };
            match event {
                Ok(CoreChange::DesktopIncoming(source)) => {
                    let gate = self.gate.clone();
                    let items = tokio::task::spawn_blocking(move || {
                        if !source.is_current()
                            || gate.core.storage_failed()
                            || gate.stop.is_cancelled()
                        {
                            return vec![];
                        }
                        let Some(epoch) = gate.suppression.active_epoch(source.observed_at()) else {return vec![];};
                        let db = gate.db.lock().unwrap_or_else(|e| e.into_inner());
                        candidates(db.conn(), source, epoch).unwrap_or_default()
                    })
                    .await
                    .unwrap_or_default();
                    return Some(items);
                }
                Err(RecvError::Closed) => return None,
                Err(RecvError::Lagged(_)) | Ok(_) => {}
            }
        }
    }
}

fn candidates(
    conn: &Connection,
    source: DesktopIncoming,
    epoch: u64,
) -> crate::wire::Result<Vec<DesktopNotification>> {
    let a = source.applied();
    let reaction = a.event == "reaction.changed";
    if !matches!(a.event.as_str(), "messages.upsert" | "reaction.changed") {
        return Ok(vec![]);
    }
    let mut result = Vec::new();
    for change in &a.changes {
        let (chat, ids) = match change {
            Change::MessagesUpserted {
                chat_id, created, ..
            } if !reaction => (chat_id, created.clone()),
            Change::ReactionsChanged {
                chat_id,
                message_id,
            } if reaction => (chat_id, vec![message_id.clone()]),
            _ => continue,
        };
        let Some(conversation) = ch_db::get_conversation(conn, &a.account_id, chat)? else {
            continue;
        };
        let category_rule = notification_rule(conn, &conversation)?;
        if category_rule == Rule::Suppress {
            continue;
        }
        for id in ids.into_iter().take(256) {
            let Some(message) = ch_db::get_message(conn, conversation.id, &id)? else {
                continue;
            };
            let n = DesktopNotification {
                thread: NotificationThread {
                    account_id: a.account_id.clone(),
                    chat_id: chat.clone(),
                    topic_id: message.topic_id.clone(),
                },
                sound: category_rule == Rule::Notify
                    && crate::preferences::notification_preferences(conn)?.sound
                    && message.silent != Some(true),
                reaction,
                source: source.clone(),
                message_id: id,
                epoch,
            };
            if eligible(conn, &n)? {
                result.push(n);
            }
            if result.len() == 256 {
                return Ok(result);
            }
        }
    }
    Ok(result)
}
fn muted(chat: &ch_db::types::ConversationRow, now: i64) -> bool {
    match chat.notify_override.as_deref() {
        Some("off") => true,
        Some("on") => false,
        _ => {
            chat.mute_until.is_some_and(|until| until > now)
                || chat.muted == Some(true) && chat.mute_until.is_none()
        }
    }
}
fn eligible(conn: &Connection, n: &DesktopNotification) -> crate::wire::Result<bool> {
    let prefs = crate::preferences::notification_preferences(conn)?;
    if !prefs.enabled
        || n.reaction && !prefs.reactions
        || prefs.excluded_accounts.contains(&n.thread.account_id)
    {
        return Ok(false);
    }
    let Some(account) = ch_db::get_account(conn, &n.thread.account_id)? else {
        return Ok(false);
    };
    if !account.enabled
        || account.state != "connected"
        || account.reconnecting
        || account.plugin_id != n.source.plugin_id()
        || !matches!(account.plugin_id.as_str(), "telegram" | "max")
    {
        return Ok(false);
    }
    let Some(chat) = ch_db::get_conversation(conn, &n.thread.account_id, &n.thread.chat_id)? else {
        return Ok(false);
    };
    if chat.is_gone || muted(&chat, ch_db::now_millis())
        || notification_rule(conn, &chat)? == Rule::Suppress
    {
        return Ok(false);
    }
    let Some(message) = ch_db::get_message(conn, chat.id, &n.message_id)? else {
        return Ok(false);
    };
    if message.topic_id != n.thread.topic_id
        || message.deleted_at.is_some()
        || message.is_scheduled
        || message.direction != if n.reaction { "out" } else { "in" }
    {
        return Ok(false);
    }
    // Refuse a missing or removed topic; the current Topic DTO has no mute field.
    if let Some(topic) = &n.thread.topic_id {
        let Some(row) = ch_db::get_topic(conn, chat.id, topic)? else {
            return Ok(false);
        };
        if row.is_gone || row.hidden {
            return Ok(false);
        }
    }
    Ok(true)
}
impl App {
    fn notification_gate(&self) -> Gate {
        Gate {
            core: self.core.clone(),
            db: self.db.clone(),
            _directory: (self._lock.clone(), self._demo.clone()),
            stop: self.stop.clone(),
            suppression: self.notification_suppression.clone(),
        }
    }
    pub fn notification_suppression(&self) -> NotificationSuppression {
        self.notification_suppression.clone()
    }
    pub fn notification_events(&self) -> NotificationEvents {
        NotificationEvents {
            events: self.core.subscribe(),
            gate: self.notification_gate(),
        }
    }
    pub async fn notification_allowed(&self, n: &DesktopNotification) -> bool {
        self.notification_gate().allowed(n.clone()).await
    }
    pub async fn notification_sound(&self, n: &DesktopNotification) -> bool {
        let gate = self.notification_gate();
        let n = n.clone();
        tokio::task::spawn_blocking(move || {
            if !n.sound || !gate.current(&n) {
                return false;
            }
            let db = gate.db.lock().unwrap_or_else(|e| e.into_inner());
            crate::preferences::notification_preferences(db.conn()).is_ok_and(|prefs| prefs.sound)
                && ch_db::get_conversation(db.conn(), &n.thread.account_id, &n.thread.chat_id)
                    .is_ok_and(|chat| chat.is_some_and(|chat| {
                        notification_rule(db.conn(), &chat).is_ok_and(|rule| rule == Rule::Notify)
                    }))
                && gate.current(&n)
        })
        .await
        .unwrap_or(false)
    }
    pub async fn queue_notification_open(&self, n: &DesktopNotification) -> bool {
        if !self.notification_allowed(n).await {
            return false;
        }
        *self
            .notification_open
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(n.clone());
        true
    }
    pub async fn take_notification_open(&self) -> Option<NotificationThread> {
        let pending = self
            .notification_open
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()?;
        self.notification_allowed(&pending)
            .await
            .then_some(pending.thread)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn suppression_revokes_before_and_after_unlock() {
        let gate = NotificationSuppression::default();
        let old = Instant::now();
        assert_eq!(gate.active_epoch(old),Some(0));
        gate.set_suppressed(true);
        let queued = Instant::now();
        assert_eq!(gate.active_epoch(queued),None);
        gate.set_ghost(true);
        gate.set_suppressed(false);
        assert_eq!(gate.active_epoch(Instant::now()),None);
        gate.set_ghost(false);
        assert_eq!(gate.active_epoch(old),None);
        assert_eq!(gate.active_epoch(queued),None);
        assert_eq!(gate.active_epoch(Instant::now() + std::time::Duration::from_secs(1)),Some(4));
    }
    #[test]
    fn mute_policy_respects_local_override_and_expired_finite_mutes() {
        let mut chat = ch_db::types::ConversationRow::default();
        assert!(!muted(&chat, 100));
        chat.muted = Some(true);
        assert!(muted(&chat, 100));
        chat.mute_until = Some(101);
        assert!(muted(&chat, 100));
        assert!(!muted(&chat, 101));
        chat.notify_override = Some("off".into());
        assert!(muted(&chat, 102));
        chat.notify_override = Some("on".into());
        assert!(!muted(&chat, 100));
    }
    #[test]
    fn thread_grouping_never_aliases_accounts_chats_or_topics() {
        let a = NotificationThread {
            account_id: "a".into(),
            chat_id: "same".into(),
            topic_id: None,
        };
        let mut b = a.clone();
        b.account_id = "b".into();
        assert_ne!(a, b);
        b = a.clone();
        b.topic_id = Some("topic".into());
        assert_ne!(a, b);
        b = a.clone();
        b.chat_id = "other".into();
        assert_ne!(a, b);
    }
}
