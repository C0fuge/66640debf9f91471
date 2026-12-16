//! Privacy-preserving desktop delivery. Only the Core's owned live-event seam
//! can issue a candidate. Renderer requests cannot manufacture one.
use crate::{
    App, DirectoryLifetime,
    chat_notifications::valid_sound_file,
    preferences::{NotificationPreferences, notification_preferences},
    relationship::{Rule, in_quiet_span, notification_rule},
    projection::blocking,
    wire::{Result, Thread},
};
use ch_core::{ingest::Change, outbox::{OutboxChange, OutboxItem, OutboxKind, OutboxState}};
use ch_core::runtime::{
    Core, CoreChange, DesktopIncoming, IncomingReadTarget, NotificationActionEpoch, ReadObservation,
};
use ch_db::{
    Db,
    rusqlite::{Connection, OptionalExtension},
    types::{ConversationRow, MessageRow},
};
use ch_protocol::{common::is_valid_id, dto::EntityType};
use serde::Serialize;
use std::{
    fmt,
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::broadcast::{self, error::RecvError};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NotificationThread {
    pub account_id: String,
    pub chat_id: String,
    pub topic_id: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum NotificationOpen {
    Thread(NotificationThread),
    Compose {
        thread: NotificationThread,
        compose: bool,
    },
}

pub(super) struct PendingNotificationOpen {
    candidate: DesktopNotification,
    compose: bool,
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
    closed: bool,
    epoch: u64,
    changed_at: Option<Instant>,
    actions: NotificationActionEpoch,
}
impl NotificationSuppression {
    pub fn set_suppressed(&self, value: bool) {
        self.change(|state| std::mem::replace(&mut state.locked, value) != value);
    }
    pub(crate) fn set_ghost(&self, value: bool) {
        self.change(|state| std::mem::replace(&mut state.ghost, value) != value);
    }
    pub(crate) fn close(&self) {
        self.change(|state| !std::mem::replace(&mut state.closed, true));
    }
    fn change(&self, update: impl FnOnce(&mut Suppression) -> bool) {
        let Ok(mut state) = self.0.lock() else {
            return;
        };
        if update(&mut state) {
            state.actions.revoke();
            state.actions = NotificationActionEpoch::default();
            state.epoch = state.epoch.wrapping_add(1);
            state.changed_at = Some(Instant::now());
        }
    }
    fn active_epoch(&self, observed_at: Instant) -> Option<u64> {
        let state = self.0.lock().ok()?;
        (!state.closed
            && !state.locked
            && !state.ghost
            && state.changed_at.is_none_or(|changed| observed_at > changed))
        .then_some(state.epoch)
    }
    fn action_epoch(&self, epoch: u64, accepted_at: Instant) -> Option<NotificationActionEpoch> {
        let state = self.0.lock().ok()?;
        (state.epoch == epoch && !state.closed && !state.locked && !state.ghost
            && state.changed_at.is_none_or(|changed| accepted_at > changed))
            .then(|| state.actions.clone())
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

/// One native Mark as read action bound to the committed popup frontier.
pub struct NotificationRead {
    candidate: DesktopNotification,
    observed: ReadObservation,
}

/// One reply context bound to the committed popup message and its originating run.
pub struct NotificationReply {
    candidate: DesktopNotification,
    target: IncomingReadTarget,
    epoch: NotificationActionEpoch,
}
impl NotificationReply {
    pub fn valid_text(text: &str) -> bool {
        text.len() <= 16 * 1024 && !text.trim().is_empty()
    }
}

impl DesktopNotification {
    fn incoming_target(&self) -> Option<&IncomingReadTarget> {
        if self.reaction {
            return None;
        }
        let key = self.thread.app_thread().chat_key();
        self.source.read_targets().iter().find(|target| {
            target.thread() == &key && target.message_id() == self.message_id
        })
    }
}

impl NotificationThread {
    fn app_thread(&self) -> Thread {
        Thread {
            account_id: self.account_id.clone(),
            chat_id: self.chat_id.clone(),
            topic_id: self.topic_id.clone(),
        }
    }
}

/// The popup and audio decision from the same current policy snapshot.
#[derive(Clone, PartialEq, Eq)]
pub enum NotificationDelivery {
    Suppress,
    Silent,
    Sound,
    CustomSound(String),
}

impl fmt::Debug for NotificationDelivery {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Suppress => "Suppress",
            Self::Silent => "Silent",
            Self::Sound => "Sound",
            Self::CustomSound(_) => "CustomSound",
        })
    }
}

impl NotificationDelivery {
    fn from_rule(rule: Rule, candidate_sound: bool, valid_path: Option<String>) -> Self {
        match rule {
            Rule::Suppress => Self::Suppress,
            Rule::Notify if candidate_sound => valid_path.map_or(Self::Sound, Self::CustomSound),
            Rule::Notify | Rule::Silent => Self::Silent,
        }
    }
}

fn resolve_sound(
    candidate_sound: bool,
    mut read_policy: impl FnMut() -> (Rule, Option<String>),
    validate_file: impl FnOnce(&Path) -> bool,
) -> NotificationDelivery {
    let (rule, path) = read_policy();
    let (Rule::Notify, true, Some(path)) = (rule, candidate_sound, path) else {
        return NotificationDelivery::from_rule(rule, candidate_sound, None);
    };
    // A user-selected file can be on a slow filesystem. Take a new policy
    // snapshot after validation and use the audio only if the stored path agrees.
    let valid = validate_file(Path::new(&path));
    let (rule, latest_path) = read_policy();
    let valid_path = valid.then_some(path).filter(|path| latest_path.as_ref() == Some(path));
    NotificationDelivery::from_rule(rule, candidate_sound, valid_path)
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
    fn action_epoch(&self, n: &DesktopNotification, target: &IncomingReadTarget) -> Option<NotificationActionEpoch> {
        self.current(n).then_some(())?;
        self.suppression.action_epoch(n.epoch, target.accepted_at())
    }
    async fn delivery(&self, n: DesktopNotification, include_sound_file: bool) -> NotificationDelivery {
        let gate = self.clone();
        tokio::task::spawn_blocking(move || {
            if !gate.current(&n) {
                return NotificationDelivery::Suppress;
            }
            let delivery = resolve_sound(
                n.sound,
                || {
                    let db = gate.db.lock().unwrap_or_else(|e| e.into_inner());
                    current_delivery(db.conn(), &n, include_sound_file && n.sound)
                        .unwrap_or((Rule::Suppress, None))
                },
                |path| valid_sound_file(path).is_some(),
            );
            if gate.current(&n) {
                delivery
            } else {
                NotificationDelivery::Suppress
            }
        })
        .await
        .unwrap_or(NotificationDelivery::Suppress)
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
                        let Some(epoch) = gate.suppression.active_epoch(source.observed_at())
                        else {
                            return vec![];
                        };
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
) -> Result<Vec<DesktopNotification>> {
    let read = conn.unchecked_transaction().map_err(ch_db::Error::from)?;
    let conn = &read;
    let a = source.applied();
    let reaction = a.event == "reaction.changed";
    if !matches!(a.event.as_str(), "messages.upsert" | "reaction.changed") {
        return Ok(vec![]);
    }
    let prefs = notification_preferences(conn)?;
    if !enabled_for(&prefs, &a.account_id, reaction)
        || !current_account(conn, &a.account_id, source.plugin_id())?
    {
        return Ok(vec![]);
    }
    let now = Clock::local(conn)?;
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
        for id in ids.into_iter().take(256) {
            let Some(message) = ch_db::get_message(conn, conversation.id, &id)? else {
                continue;
            };
            let mut n = DesktopNotification {
                thread: NotificationThread {
                    account_id: a.account_id.clone(),
                    chat_id: chat.clone(),
                    topic_id: message.topic_id.clone(),
                },
                sound: false,
                reaction,
                source: source.clone(),
                message_id: id,
                epoch,
            };
            let rule = eligible_message(conn, &n, &conversation, &message, &prefs, &now)?;
            if rule != Rule::Suppress {
                n.sound = rule == Rule::Notify;
                result.push(n);
            }
            if result.len() == 256 {
                return Ok(result);
            }
        }
    }
    Ok(result)
}

struct Clock {
    millis: i64,
    minute: String,
}
impl Clock {
    fn local(conn: &Connection) -> Result<Self> {
        let millis = ch_db::now_millis();
        let minute = conn
            .query_row(
                "SELECT strftime('%H:%M', ?1 / 1000.0, 'unixepoch', 'localtime')",
                [millis],
                |row| row.get(0),
            )
            .map_err(ch_db::Error::from)?;
        Ok(Self { millis, minute })
    }
}

fn current_delivery(
    conn: &Connection,
    n: &DesktopNotification,
    include_sound_file: bool,
) -> Result<(Rule, Option<String>)> {
    let read = conn.unchecked_transaction().map_err(ch_db::Error::from)?;
    let prefs = notification_preferences(&read)?;
    if !enabled_for(&prefs, &n.thread.account_id, n.reaction)
        || !current_account(&read, &n.thread.account_id, n.source.plugin_id())?
    {
        return Ok((Rule::Suppress, None));
    }
    let Some(chat) = ch_db::get_conversation(&read, &n.thread.account_id, &n.thread.chat_id)?
    else {
        return Ok((Rule::Suppress, None));
    };
    let Some(message) = ch_db::get_message(&read, chat.id, &n.message_id)? else {
        return Ok((Rule::Suppress, None));
    };
    let rule = eligible_message(&read, n, &chat, &message, &prefs, &Clock::local(&read)?)?;
    let path = if include_sound_file && rule == Rule::Notify { chat.notify_sound } else { None };
    Ok((rule, path))
}

fn enabled_for(prefs: &NotificationPreferences, account: &str, reaction: bool) -> bool {
    prefs.enabled
        && (!reaction || prefs.reactions)
        && !prefs.excluded_accounts.iter().any(|id| id == account)
}

fn current_account(conn: &Connection, account: &str, plugin: &str) -> Result<bool> {
    Ok(ch_db::get_account(conn, account)?.is_some_and(|account| {
        account.enabled
            && account.state == "connected"
            && !account.reconnecting
            && account.plugin_id == plugin
            && matches!(account.plugin_id.as_str(), "telegram" | "max")
    }))
}

fn eligible_message(
    conn: &Connection,
    n: &DesktopNotification,
    chat: &ConversationRow,
    message: &MessageRow,
    prefs: &NotificationPreferences,
    now: &Clock,
) -> Result<Rule> {
    if chat.is_gone
        || message.topic_id != n.thread.topic_id
        || message.deleted_at.is_some()
        || message.is_scheduled
        || message.direction != if n.reaction { "out" } else { "in" }
    {
        return Ok(Rule::Suppress);
    }
    // Refuse a missing or removed topic; the current Topic DTO has no mute field.
    if let Some(topic) = &n.thread.topic_id {
        let Some(row) = ch_db::get_topic(conn, chat.id, topic)? else {
            return Ok(Rule::Suppress);
        };
        if row.is_gone || row.hidden {
            return Ok(Rule::Suppress);
        }
    }
    delivery_rule(conn, chat, message, n.reaction, prefs, now)
}

fn delivery_rule(
    conn: &Connection,
    chat: &ConversationRow,
    message: &MessageRow,
    reaction: bool,
    prefs: &NotificationPreferences,
    now: &Clock,
) -> Result<Rule> {
    use crate::chat_notifications::Mode;
    let mode = Mode::from_stored(chat.notify_override.as_deref());
    if mode == Mode::Never {
        return Ok(Rule::Suppress);
    }
    let always = mode == Mode::Always;
    if !always && !prefs.allows_kind(&chat.kind) {
        return Ok(Rule::Suppress);
    }
    let mention_exception = !always
        && !reaction
        && prefs.mention_muted == Some(true)
        && mentions_self(conn, chat, message)?;
    let muted = crate::chat_notifications::mute_in_effect(chat.muted, chat.mute_until, now.millis);
    if muted && !always && !mention_exception {
        return Ok(Rule::Suppress);
    }
    let category = notification_rule(conn, chat, &now.minute, mention_exception)?;
    if category != Rule::Notify {
        return Ok(category);
    }
    let quiet = prefs
        .quiet_hours
        .as_ref()
        .is_some_and(|span| span.enabled && in_quiet_span(&span.start, &span.end, &now.minute));
    Ok(if quiet || !prefs.sound || message.silent == Some(true) {
        Rule::Silent
    } else {
        Rule::Notify
    })
}

fn mentions_self(conn: &Connection, chat: &ConversationRow, message: &MessageRow) -> Result<bool> {
    if message.direction != "in" {
        return Ok(false);
    }
    // The platform's own negative as well as positive observation is authoritative.
    if let Some(mentioned) = message.mentioned {
        return Ok(mentioned);
    }
    if let Some(reply) = &message.reply_to
        && reply.chat_id.as_deref().is_none_or(|id| id == chat.chat_id)
        && is_valid_id(&reply.message_id)
        && !reply.message_id.starts_with("local:")
        && ch_db::get_message(conn, chat.id, &reply.message_id)?.is_some_and(|original| {
            original.direction == "out"
                && original.topic_id == message.topic_id
                && !original.is_scheduled
                && original.deleted_at.is_none()
                && !matches!(original.delivery.as_deref(), Some("sending" | "failed"))
        })
    {
        return Ok(true);
    }
    let (Some(text), Some(entities)) = (&message.text, &message.entities) else {
        return Ok(false);
    };
    if !entities
        .iter()
        .any(|entity| matches!(entity.kind, EntityType::Mention | EntityType::MentionName))
    {
        return Ok(false);
    }
    let Some((user, username)) = own_identity(conn, &chat.account_id)? else {
        return Ok(false);
    };
    if !is_valid_id(&user) {
        return Ok(false);
    }
    let username = username
        .as_deref()
        .map(|name| name.trim_start_matches('@'))
        .filter(|name| {
            !name.is_empty()
                && name.len() <= 64
                && name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        });
    let text: Vec<u16> = text.encode_utf16().collect();
    Ok(entities.iter().any(|entity| {
        let Ok(start) = usize::try_from(entity.offset) else {
            return false;
        };
        let Ok(length) = usize::try_from(entity.length) else {
            return false;
        };
        let Some(units) = start
            .checked_add(length)
            .and_then(|end| text.get(start..end))
        else {
            return false;
        };
        if units.is_empty() {
            return false;
        }
        match entity.kind {
            EntityType::MentionName => {
                entity.user_id.as_ref() == Some(&user) && String::from_utf16(units).is_ok()
            }
            EntityType::Mention => username.is_some_and(|name| {
                units.len() == name.len() + 1
                    && String::from_utf16(units).is_ok_and(|text| {
                        text.strip_prefix('@')
                            .is_some_and(|part| part.eq_ignore_ascii_case(name))
                    })
            }),
            _ => false,
        }
    }))
}

fn own_identity(conn: &Connection, account: &str) -> Result<Option<(String, Option<String>)>> {
    let known = conn
        .query_row(
            "SELECT a.me_user_id, h.username FROM account a
         LEFT JOIN platform_handle h
           ON h.account_id=a.account_id AND h.user_id=a.me_user_id AND h.is_deleted IS NOT 1
         WHERE a.account_id=?1 AND a.me_user_id IS NOT NULL",
            [account],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(ch_db::Error::from)?;
    if known.is_some() {
        return Ok(known);
    }
    // Older accounts may expose only Saved Messages. Multiple different self
    // chats are ambiguous, so never guess from a title or a contact name.
    let mut statement = conn.prepare_cached(
        "SELECT DISTINCT own.peer_user_id, handle.username
         FROM conversation own JOIN platform_handle handle
           ON handle.account_id=own.account_id AND handle.user_id=own.peer_user_id AND handle.is_deleted IS NOT 1
         WHERE own.account_id=?1 AND own.kind='dm' AND own.is_self_chat=1 AND own.is_gone=0 LIMIT 2",
    ).map_err(ch_db::Error::from)?;
    let identities = statement
        .query_map([account], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
        })
        .map_err(ch_db::Error::from)?
        .collect::<ch_db::rusqlite::Result<Vec<_>>>()
        .map_err(ch_db::Error::from)?;
    Ok(match identities.as_slice() {
        [original] => Some(original.clone()),
        _ => None,
    })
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
        self.notification_gate().delivery(n.clone(), false).await != NotificationDelivery::Suppress
    }
    pub async fn notification_delivery(&self, n: &DesktopNotification) -> NotificationDelivery {
        self.notification_gate().delivery(n.clone(), true).await
    }
    pub async fn observe_notification_read(&self, n: &DesktopNotification) -> Option<NotificationRead> {
        let gate = self.notification_gate();
        if !gate.current(n) {
            return None;
        }
        let target = n.incoming_target()?;
        let epoch = gate.action_epoch(n, target)?;
        let observed = self.core.observe_notification_read(
            target.clone(),
            epoch,
        ).await.ok()?;
        Some(NotificationRead { candidate: n.clone(), observed })
    }
    pub async fn mark_notification_read(&self, read: NotificationRead) {
        if self.notification_allowed(&read.candidate).await {
            let _ = self.mark_original_read(read.candidate.thread.app_thread(), read.observed).await;
        }
    }
    pub async fn observe_notification_reply(&self, n: &DesktopNotification) -> Option<NotificationReply> {
        let target = n.incoming_target()?.clone();
        let original = target.clone();
        let postable = self.read(move |db| {
            let conn = db.conn();
            if !original.current_in(conn) {
                return Ok(false);
            }
            let thread = original.thread();
            let Some(chat) = ch_db::get_conversation(conn, &thread.account_id, &thread.chat_id)? else {
                return Ok(false);
            };
            if chat.can_post == Some(false) {
                return Ok(false);
            }
            match &thread.topic_id {
                None => Ok(true),
                Some(id) => Ok(ch_db::get_topic(conn, chat.id, id)?
                    .is_some_and(|topic| !topic.is_gone && !topic.hidden && !topic.closed)),
            }
        }).await.ok()?;
        if !postable { return None; }
        let epoch = self.notification_gate().action_epoch(n, &target)?;
        Some(NotificationReply { candidate: n.clone(), target, epoch })
    }
    pub async fn reply_to_notification(&self, reply: NotificationReply, text: String) {
        if !NotificationReply::valid_text(&text)
            || !self.notification_allowed(&reply.candidate).await
        {
            return;
        }
        let candidate = reply.candidate;
        let thread = candidate.thread.app_thread();
        let mut changes = self.outbox.subscribe();
        let Ok(item) = self.enqueue_notification_text(thread.clone(), text, reply.target, reply.epoch).await else { return; };
        let Some(client_id) = item["id"].as_str() else { return; };
        let confirmed = self.wait_notification_confirmation(&mut changes, client_id, &thread).await;
        // A confirmed send may update the chat's display timestamp. Capture the
        // same committed inbox anchor again; a newer inbound frontier vetoes it.
        if confirmed && let Some(read) = self.observe_notification_read(&candidate).await {
            self.mark_notification_read(read).await;
        }
    }

    pub(super) async fn wait_notification_confirmation(
        &self,
        changes: &mut broadcast::Receiver<OutboxChange>,
        client_id: &str,
        thread: &Thread,
    ) -> bool {
        tokio::time::timeout(Duration::from_secs(60), async {
            loop {
                let change = tokio::select! {
                    _ = self.stop.cancelled() => return false,
                    change = changes.recv() => change,
                };
                let item = match change {
                    Ok(OutboxChange::Item(item)) => item,
                    Ok(_) => continue,
                    Err(RecvError::Lagged(_)) => {
                        let outbox = self.outbox.clone();
                        let id = client_id.to_owned();
                        let Ok(Some(item)) = blocking(move || Ok(outbox.get_by_client_id(&id)?)).await
                        else { return false; };
                        item
                    }
                    Err(RecvError::Closed) => return false,
                };
                if let Some(confirmed) = notification_confirmation(&item, client_id, thread) {
                    return confirmed;
                }
            }
        }).await.unwrap_or(false)
    }
    pub async fn queue_notification_open(&self, n: &DesktopNotification, compose: bool) -> bool {
        if (compose && n.reaction) || !self.notification_allowed(n).await {
            return false;
        }
        *self
            .notification_open
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(PendingNotificationOpen {
            candidate: n.clone(),
            compose,
        });
        true
    }
    pub async fn take_notification_open(&self) -> Option<NotificationOpen> {
        let pending = self
            .notification_open
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()?;
        if !self.notification_allowed(&pending.candidate).await {
            return None;
        }
        let thread = pending.candidate.thread;
        Some(if pending.compose {
            NotificationOpen::Compose {
                thread,
                compose: true,
            }
        } else {
            NotificationOpen::Thread(thread)
        })
    }
}

fn notification_confirmation(item: &OutboxItem, client_id: &str, thread: &Thread) -> Option<bool> {
    if item.client_id != client_id || item.kind != OutboxKind::SendText || !item.retry_blocked
        || item.schedule_at.is_some() || item.account_id != thread.account_id
        || item.chat_id != thread.chat_id || item.topic_id != thread.topic_id
    {
        return None;
    }
    match item.state {
        OutboxState::Sent => Some(matches!(item.result_message_ids.as_deref(), Some([id])
            if is_valid_id(id) && !id.starts_with("local:"))),
        OutboxState::Failed | OutboxState::Cancelled => Some(false),
        OutboxState::Queued | OutboxState::Sending => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preferences::NotificationQuietHours;
    use ch_db::types::HandleRow;
    use ch_protocol::dto::ReplyRef;
    use serde_json::json;

    fn clock(minute: &str, millis: i64) -> Clock {
        Clock {
            millis,
            minute: minute.into(),
        }
    }

    #[test]
    fn suppression_revokes_before_and_after_unlock() {
        let gate = NotificationSuppression::default();
        let old = Instant::now();
        assert_eq!(gate.active_epoch(old), Some(0));
        gate.set_suppressed(true);
        let queued = Instant::now();
        assert_eq!(gate.active_epoch(queued), None);
        gate.set_ghost(true);
        gate.set_suppressed(false);
        assert_eq!(gate.active_epoch(Instant::now()), None);
        gate.set_ghost(false);
        assert_eq!(gate.active_epoch(old), None);
        assert_eq!(gate.active_epoch(queued), None);
        assert_eq!(
            gate.active_epoch(Instant::now() + std::time::Duration::from_secs(1)),
            Some(4)
        );
    }

    #[test]
    fn shutdown_suppression_cannot_be_reopened() {
        let gate = NotificationSuppression::default();
        let original = Instant::now();
        assert!(gate.action_epoch(0, original).is_some());
        gate.close();
        gate.set_suppressed(true);
        gate.set_suppressed(false);
        gate.set_ghost(true);
        gate.set_ghost(false);
        assert!(gate.active_epoch(Instant::now()).is_none());
        assert!(gate.action_epoch(0, original).is_none());
    }
    #[tokio::test]
    async fn stored_app_modes_drive_current_delivery_while_silent_and_quiet_still_apply() {
        use crate::chat_notifications::tests::{fixture, raw};
        let app = fixture().await;
        app.read(|db| {
            ch_db::insert_conversation(
                db.conn(),
                &ConversationRow {
                    account_id: "tg".into(),
                    chat_id: "10".into(),
                    kind: "group".into(),
                    muted: Some(true),
                    mute_until: Some(200),
                    ..Default::default()
                },
            )?;
            Ok(())
        })
        .await
        .unwrap();
        async fn verdict(app: &crate::App, silent: bool, minute: &'static str) -> Rule {
            app.read(move |db| {
                let chat = ch_db::get_conversation(db.conn(), "tg", "10")?.unwrap();
                let message = MessageRow {
                    direction: "in".into(),
                    silent: Some(silent),
                    ..Default::default()
                };
                let prefs = NotificationPreferences {
                    quiet_hours: Some(NotificationQuietHours {
                        enabled: true,
                        start: "22:00".into(),
                        end: "07:00".into(),
                    }),
                    ..Default::default()
                };
                delivery_rule(
                    db.conn(),
                    &chat,
                    &message,
                    false,
                    &prefs,
                    &clock(minute, 100),
                )
            })
            .await
            .unwrap()
        }
        let thread = serde_json::json!({"accountId":"tg","chatId":"10","topicId":null});
        let read = raw(
            &app,
            "getChatNotificationMode",
            serde_json::json!({"thread":thread}),
        )
        .await;
        assert_eq!(read["ok"], true);
        let revision = &read["value"]["revision"];
        assert_eq!(verdict(&app, false, "12:00").await, Rule::Suppress);
        for (old, new, expected) in [
            ("default", "always", Rule::Notify),
            ("always", "never", Rule::Suppress),
            ("never", "default", Rule::Suppress),
        ] {
            let reply = raw(
                &app,
                "setChatNotificationMode",
                serde_json::json!({"thread":thread,"expectedMode":old,"mode":new,"expectedRevision":revision}),
            )
            .await;
            assert_eq!(reply["value"]["mode"], new, "{reply}");
            assert_eq!(verdict(&app, false, "12:00").await, expected);
            if new == "always" {
                assert_eq!(verdict(&app, true, "12:00").await, Rule::Silent);
                assert_eq!(verdict(&app, false, "23:00").await, Rule::Silent);
            }
        }
        app.shutdown().await;
    }

    #[test]
    fn notification_precedence_preserves_explicit_never_and_silent_windows() {
        let db = Db::open_in_memory().unwrap();
        let mut chat = ConversationRow::default();
        let mut message = MessageRow {
            direction: "in".into(),
            mentioned: Some(true),
            ..Default::default()
        };
        let mut prefs = NotificationPreferences::default();
        let policy = |chat: &ConversationRow,
                      message: &MessageRow,
                      prefs: &NotificationPreferences,
                      reaction,
                      minute,
                      millis| {
            delivery_rule(
                db.conn(),
                chat,
                message,
                reaction,
                prefs,
                &clock(minute, millis),
            )
            .unwrap()
        };
        assert_eq!(
            policy(&chat, &message, &prefs, false, "12:00", 100),
            Rule::Notify
        );
        chat.muted = Some(true);
        assert_eq!(
            policy(&chat, &message, &prefs, false, "12:00", 100),
            Rule::Suppress
        );
        prefs.mention_muted = Some(true);
        assert_eq!(
            policy(&chat, &message, &prefs, false, "12:00", 100),
            Rule::Notify
        );
        assert_eq!(
            policy(&chat, &message, &prefs, true, "12:00", 100),
            Rule::Suppress
        );
        message.mentioned = Some(false);
        assert_eq!(
            policy(&chat, &message, &prefs, false, "12:00", 100),
            Rule::Suppress
        );
        chat.mute_until = Some(101);
        assert_eq!(
            policy(&chat, &message, &prefs, false, "12:00", 100),
            Rule::Suppress
        );
        assert_eq!(
            policy(&chat, &message, &prefs, false, "12:00", 101),
            Rule::Notify
        );
        message.mentioned = Some(true);
        chat.notify_override = Some("off".into());
        assert_eq!(
            policy(&chat, &message, &prefs, false, "12:00", 102),
            Rule::Suppress
        );
        chat.notify_override = Some("on".into());
        prefs.quiet_hours = Some(NotificationQuietHours {
            enabled: true,
            start: "22:00".into(),
            end: "08:00".into(),
        });
        for (minute, expected) in [
            ("21:59", Rule::Notify),
            ("22:00", Rule::Silent),
            ("00:00", Rule::Silent),
            ("07:59", Rule::Silent),
            ("08:00", Rule::Notify),
        ] {
            assert_eq!(
                policy(&chat, &message, &prefs, false, minute, 100),
                expected
            );
        }
        let hours = prefs.quiet_hours.as_mut().unwrap();
        hours.end = hours.start.clone();
        assert_eq!(
            policy(&chat, &message, &prefs, false, "22:00", 100),
            Rule::Notify
        );
        message.silent = Some(true);
        assert_eq!(
            policy(&chat, &message, &prefs, false, "12:00", 100),
            Rule::Silent
        );
        prefs.excluded_accounts.push("owner".into());
        assert!(!enabled_for(&prefs, "owner", false));
        prefs.enabled = false;
        assert!(!enabled_for(&prefs, "other", false));
    }

    #[test]
    fn disabled_chat_kinds_block_mentions_unless_the_chat_is_explicitly_enabled() {
        let db = Db::open_in_memory().unwrap();
        let mut chat = ConversationRow::default();
        let message = MessageRow {
            direction: "in".into(),
            mentioned: Some(true),
            ..Default::default()
        };
        let prefs = NotificationPreferences {
            mention_muted: Some(true),
            chat_kinds: Some(crate::preferences::NotificationChatKinds {
                private_chats: false,
                groups: false,
                channels: false,
            }),
            quiet_hours: Some(NotificationQuietHours {
                enabled: true,
                start: "22:00".into(),
                end: "08:00".into(),
            }),
            ..Default::default()
        };
        let rule = |chat: &ConversationRow, time| {
            delivery_rule(db.conn(), chat, &message, false, &prefs, &clock(time, 0)).unwrap()
        };
        for kind in ["dm", "group", "channel"] {
            chat.kind = kind.into();
            chat.notify_override = None;
            assert_eq!(rule(&chat, "12:00"), Rule::Suppress);
            chat.notify_override = Some("on".into());
            assert_eq!(rule(&chat, "12:00"), Rule::Notify);
            assert_eq!(rule(&chat, "23:00"), Rule::Silent);
        }
        chat.kind = "unknown".into();
        chat.notify_override = None;
        assert_eq!(rule(&chat, "12:00"), Rule::Notify);
        chat.notify_override = Some("off".into());
        assert_eq!(rule(&chat, "12:00"), Rule::Suppress);
    }

    #[test]
    fn final_delivery_gates_custom_sound_and_falls_back_when_the_file_disappears() {
        let db = Db::open_in_memory().unwrap();
        let directory = tempfile::tempdir().unwrap();
        let path = crate::chat_notifications::tests::custom_sound::fixture_sound(directory.path());
        let custom = path.to_str().unwrap().to_owned();
        let mut chat = ConversationRow {
            notify_sound: Some(custom.clone()),
            ..ConversationRow::default()
        };
        let mut prefs = NotificationPreferences {
            quiet_hours: Some(NotificationQuietHours {
                enabled: true,
                start: "22:00".into(),
                end: "08:00".into(),
            }),
            ..Default::default()
        };
        let decision = |chat: &ConversationRow, prefs: &NotificationPreferences, minute, candidate_sound, message_silent| {
            let message = MessageRow { silent: Some(message_silent), ..Default::default() };
            resolve_sound(
                candidate_sound,
                || {
                    let current = delivery_rule(
                        db.conn(), chat, &message, false, prefs, &clock(minute, 0),
                    ).unwrap();
                    (current, chat.notify_sound.clone())
                },
                |path| valid_sound_file(path).is_some(),
            )
        };
        let delivery = decision(&chat, &prefs, "21:59", true, false);
        assert!(delivery == NotificationDelivery::CustomSound(custom));
        assert_eq!(format!("{delivery:?}"), "CustomSound");
        assert_eq!(decision(&chat, &prefs, "22:00", true, false), NotificationDelivery::Silent);
        assert_eq!(decision(&chat, &prefs, "08:00", false, false), NotificationDelivery::Silent);
        assert_eq!(decision(&chat, &prefs, "08:00", true, true), NotificationDelivery::Silent);
        prefs.sound = false;
        assert_eq!(decision(&chat, &prefs, "08:00", true, false), NotificationDelivery::Silent);
        prefs.sound = true;
        std::fs::remove_file(path).unwrap();
        assert_eq!(decision(&chat, &prefs, "08:00", true, false), NotificationDelivery::Sound);
        chat.notify_override = Some("off".into());
        assert_eq!(decision(&chat, &prefs, "08:00", true, false), NotificationDelivery::Suppress);
    }

    #[test]
    fn mute_committed_during_sound_validation_wins_at_final_delivery() {
        use std::{sync::mpsc, thread, time::Duration};

        let db = Db::open_in_memory().unwrap();
        let conn = db.conn();
        conn.execute(
            "INSERT INTO plugin(plugin_id,name,first_seen_at,last_seen_at) VALUES('telegram','Synthetic',0,0)",
            [],
        ).unwrap();
        ch_db::create_account(conn, "owner", "telegram", None, &Default::default()).unwrap();
        let directory = tempfile::tempdir().unwrap();
        let path = crate::chat_notifications::tests::custom_sound::fixture_sound(directory.path());
        ch_db::insert_conversation(conn, &ConversationRow {
            account_id: "owner".into(),
            chat_id: "chat".into(),
            kind: "group".into(),
            notify_sound: Some(path.to_str().unwrap().into()),
            ..Default::default()
        }).unwrap();
        let db = Mutex::new(db);
        thread::scope(|scope| {
            let (started, read_started) = mpsc::channel();
            let (committed, read_committed) = mpsc::channel();
            let db = &db;
            scope.spawn(move || {
                read_started.recv_timeout(Duration::from_secs(5)).unwrap();
                // The validator owns neither the database lock nor a snapshot.
                let db = db.try_lock().expect("sound validation must release the database");
                db.conn().execute(
                    "UPDATE conversation SET muted=1 WHERE account_id='owner' AND chat_id='chat'",
                    [],
                ).unwrap();
                drop(db);
                committed.send(()).unwrap();
            });
            let final_delivery = resolve_sound(
                true,
                || {
                    let db = db.lock().unwrap();
                    let chat = ch_db::get_conversation(db.conn(), "owner", "chat").unwrap().unwrap();
                    let rule = delivery_rule(
                        db.conn(), &chat, &MessageRow::default(), false,
                        &NotificationPreferences::default(), &clock("12:00", 0),
                    ).unwrap();
                    (rule, chat.notify_sound)
                },
                |path| {
                    let valid = valid_sound_file(path).is_some();
                    started.send(()).unwrap();
                    read_committed.recv_timeout(Duration::from_secs(5)).unwrap();
                    assert!(valid);
                    valid
                },
            );
            assert_eq!(final_delivery, NotificationDelivery::Suppress);
        });
    }

    #[test]
    fn changing_the_configured_path_during_validation_uses_the_default_sound() {
        let source = tempfile::tempdir().unwrap();
        let path = crate::chat_notifications::tests::custom_sound::fixture_sound(source.path());
        let mut policy_reads = [
            (Rule::Notify, Some(path.to_str().unwrap().into())),
            (Rule::Notify, Some("/isolated/different-sound.mp3".into())),
        ].into_iter();
        assert_eq!(
            resolve_sound(true, || policy_reads.next().unwrap(), |path| valid_sound_file(path).is_some()),
            NotificationDelivery::Sound,
        );
    }

    #[test]
    fn exact_original_reply_and_mentions_use_only_the_incoming_account_identity() {
        let db = Db::open_in_memory().unwrap();
        let conn = db.conn();
        conn.execute("INSERT INTO plugin(plugin_id,name,first_seen_at,last_seen_at) VALUES('telegram','Synthetic',0,0)", []).unwrap();
        for (account, id) in [("owner", "17"), ("other", "18")] {
            ch_db::create_account(conn, account, "telegram", None, &Default::default()).unwrap();
            conn.execute(
                "UPDATE account SET me_user_id=?2 WHERE account_id=?1",
                [account, id],
            )
            .unwrap();
            ch_db::insert_handle(
                conn,
                &HandleRow {
                    account_id: account.into(),
                    user_id: id.into(),
                    username: Some(format!("Test{id}")),
                    ..Default::default()
                },
            )
            .unwrap();
        }
        let mut chat = ConversationRow {
            account_id: "owner".into(),
            chat_id: "chat".into(),
            kind: "group".into(),
            ..Default::default()
        };
        chat.id = ch_db::insert_conversation(conn, &chat).unwrap();
        ch_db::insert_message(
            conn,
            &MessageRow {
                conversation_id: chat.id,
                message_id: "1".into(),
                direction: "out".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let mut message = MessageRow {
            direction: "in".into(),
            reply_to: Some(ReplyRef {
                message_id: "1".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert!(mentions_self(conn, &chat, &message).unwrap());
        message.mentioned = Some(false);
        assert!(!mentions_self(conn, &chat, &message).unwrap());
        message.mentioned = None;
        message.topic_id = Some("foreign".into());
        assert!(!mentions_self(conn, &chat, &message).unwrap());
        message.topic_id = None;
        message.reply_to.as_mut().unwrap().chat_id = Some("foreign".into());
        assert!(!mentions_self(conn, &chat, &message).unwrap());
        message.reply_to = None;
        message.text = Some("😀 @TEST17".into());
        message.entities = Some(
            serde_json::from_value(json!([{"type":"mention","offset":3,"length":7}])).unwrap(),
        );
        assert!(mentions_self(conn, &chat, &message).unwrap());
        let foreign = ConversationRow {
            account_id: "other".into(),
            ..chat.clone()
        };
        assert!(!mentions_self(conn, &foreign, &message).unwrap());
        message.entities.as_mut().unwrap()[0].offset = 1;
        assert!(!mentions_self(conn, &chat, &message).unwrap());
        message.entities = Some(
            serde_json::from_value(
                json!([{"type":"mention_name","offset":3,"length":7,"user_id":"17"}]),
            )
            .unwrap(),
        );
        assert!(mentions_self(conn, &chat, &message).unwrap());
        message.direction = "out".into();
        assert!(!mentions_self(conn, &chat, &message).unwrap());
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

    #[test]
    fn notification_open_retains_the_original_thread_shape_and_wraps_only_reply() {
        let thread = NotificationThread {
            account_id: "owner".into(),
            chat_id: "chat".into(),
            topic_id: Some("topic".into()),
        };
        let expected = json!({"accountId": "owner", "chatId": "chat", "topicId": "topic"});
        assert_eq!(
            serde_json::to_value(NotificationOpen::Thread(thread.clone())).unwrap(),
            expected,
        );
        assert_eq!(
            serde_json::to_value(NotificationOpen::Compose {
                thread,
                compose: true,
            })
            .unwrap(),
            json!({"thread": expected, "compose": true}),
        );
    }
}
