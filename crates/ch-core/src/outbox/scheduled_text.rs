//! Durable native text admissions dispatched only in the captured interval.
use super::{Inner, NOTIFICATION_TEXT_MARKER, Outbox, OutboxItem, OutboxRow, Result, TextAdmissionTarget, outbox_state};
use crate::{
    host::{HostError, NativeProducer},
    ingest::Ingest,
    runtime::{AccountStorageObservation, IncomingReadTarget, NotificationActionEpoch, NotificationActionGuard},
};
use ch_protocol::{
    ErrorCode, ErrorObject, Flag,
    common::{Timestamp, is_valid_id},
    dto::{Delivery, Direction, Message},
    methods::MessagesSendParams,
};
use serde_json::Value;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use tokio_util::sync::CancellationToken;

pub(super) const CAPACITY: usize = 64;

/// Original connected transport for a single scheduling admission.
#[derive(Clone)]
pub struct TextSchedule {
    producer: NativeProducer,
    connected: CancellationToken,
    owner: AccountStorageObservation,
    date: Timestamp,
}

impl TextSchedule {
    pub(crate) fn live(&self) -> bool {
        !self.connected.is_cancelled()
            && !self.owner.is_revoked()
            && self.producer.live()
            && super::valid_text_schedule(self.date, ch_db::now_millis())
    }

    pub(super) fn matches(
        &self,
        params: &MessagesSendParams,
        target: &TextAdmissionTarget,
    ) -> bool {
        self.live()
            && self.owner.owner() == &target.owner
            && params.schedule_at == Some(self.date)
            && params.silent.is_none()
    }
}

impl Outbox {
    /// Capture the exact native account interval before its checked scheduling admission.
    pub async fn capture_text_schedule(
        &self,
        owner: AccountStorageObservation,
        date: Timestamp,
    ) -> std::result::Result<TextSchedule, HostError> {
        let context = self.inner.managed.as_ref().ok_or(HostError::ShuttingDown)?;
        if !context.accounts.owns_storage_observation(&owner)
            || owner.is_revoked()
            || !super::valid_text_schedule(date, ch_db::now_millis())
        {
            return Err(HostError::code(
                ErrorCode::InvalidParams,
                "invalid scheduled text admission",
            ));
        }
        let account = owner.owner();
        if !context
            .host
            .plugin_state(&account.plugin_id)
            .and_then(|state| state.capabilities().cloned())
            .is_some_and(|caps| matches!(caps.get("send.schedule"), Some(Flag::Bool(true))))
        {
            return Err(HostError::rpc(ErrorObject::not_supported("send.schedule")));
        }
        let connected = context
            .host
            .connected_account_token(&account.plugin_id, &account.account_id)
            .ok_or(HostError::ShuttingDown)?;
        let producer = context
            .host
            .source_producer(&account.plugin_id, &account.account_id)
            .await?;
        if !producer.supports_text_schedule()
            || producer.account() != account.account_id
            || producer.plugin() != account.plugin_id
        {
            return Err(HostError::rpc(ErrorObject::not_supported("send.schedule")));
        }
        let original = TextSchedule {
            producer,
            connected,
            owner,
            date,
        };
        if !original.live() {
            return Err(HostError::ShuttingDown);
        }
        Ok(original)
    }

    /// Capture the producer while the live notification still holds its own connected interval.
    pub async fn capture_notification_text(
        &self,
        target: IncomingReadTarget,
        epoch: NotificationActionEpoch,
    ) -> std::result::Result<NotificationText, HostError> {
        let context = self.inner.managed.as_ref().ok_or(HostError::ShuttingDown)?;
        let epoch = epoch.bind_storage(context.sources.proofs().notification_failure_epoch());
        let (owner, _, run, _) = target.notification_scope();
        if !epoch.current() || run.is_cancelled() || !context.accounts.owns_storage_observation(owner) {
            return Err(HostError::ShuttingDown);
        }
        let account = owner.owner();
        let producer = context.host.source_producer(&account.plugin_id, &account.account_id).await?;
        let reply = NotificationText { target, producer, epoch };
        reply.live().then_some(reply).ok_or(HostError::ShuttingDown)
    }
}

/// Exact native context for one submitted notification reply.
#[derive(Clone)]
pub struct NotificationText {
    target: IncomingReadTarget,
    producer: NativeProducer,
    epoch: NotificationActionEpoch,
}

impl NotificationText {
    fn live(&self) -> bool {
        let (owner, _, run, _) = self.target.notification_scope();
        !owner.is_revoked() && !run.is_cancelled() && self.producer.live() && self.epoch.current()
    }

    pub(super) fn enter(&self) -> Option<NotificationActionGuard<'_>> {
        self.epoch.enter()
    }

    pub(super) fn matches(&self, target: &TextAdmissionTarget, params: &MessagesSendParams) -> bool {
        let key = self.target.thread();
        self.live() && self.target.notification_owner().owner() == &target.owner
            && key.account_id == params.account_id && key.chat_id == params.chat_id
            && key.topic_id == params.topic_id
            && target.reply.is_none() && params.reply_to.is_none()
            && params.schedule_at.is_none() && params.silent.is_none() && params.entities.is_none()
    }
}

#[derive(Clone)]
enum Original {
    Schedule(TextSchedule),
    Notification(NotificationText),
}

/// A queued row's one-use actual first-write scope, also retained by the Host.
pub(crate) struct ScheduledTextFrame {
    ingest: Arc<Mutex<Ingest>>,
    original: Original,
    target: TextAdmissionTarget,
    params: MessagesSendParams,
    wire: Value,
    stored: Value,
    id: i64,
    sealed: Mutex<bool>,
    published: AtomicBool,
}

impl ScheduledTextFrame {
    pub(super) fn new(
        inner: &Inner,
        original: &TextSchedule,
        target: &TextAdmissionTarget,
        params: &MessagesSendParams,
        item: &OutboxItem,
    ) -> Result<Arc<Self>> {
        let mut params = params.clone();
        params.client_id = Some(item.client_id.clone());
        Self::for_wire(
            inner.ingest.clone(),
            Original::Schedule(original.clone()),
            target.clone(),
            params,
            item.id,
        )
    }

    pub(super) fn for_notification(
        inner: &Inner,
        original: &NotificationText,
        target: &TextAdmissionTarget,
        params: &MessagesSendParams,
        item: &OutboxItem,
    ) -> Result<Arc<Self>> {
        let mut params = params.clone();
        params.client_id = Some(item.client_id.clone());
        Self::for_wire(inner.ingest.clone(), Original::Notification(original.clone()), target.clone(), params, item.id)
    }

    fn for_wire(
        ingest: Arc<Mutex<Ingest>>,
        original: Original,
        target: TextAdmissionTarget,
        params: MessagesSendParams,
        id: i64,
    ) -> Result<Arc<Self>> {
        let wire = serde_json::to_value(&params)?;
        let mut stored = wire.clone();
        if matches!(original, Original::Notification(_)) {
            stored[NOTIFICATION_TEXT_MARKER] = Value::Bool(true);
        }
        Ok(Arc::new(Self {
            ingest,
            original,
            target,
            params,
            wire,
            stored,
            id,
            sealed: Mutex::new(false),
            published: AtomicBool::new(false),
        }))
    }

    #[cfg(test)]
    pub(crate) fn for_host_test(
        ingest: Arc<Mutex<Ingest>>,
        owner: AccountStorageObservation,
        producer: NativeProducer,
        connected: CancellationToken,
        conversation: ch_db::ConversationRow,
        row: OutboxRow,
    ) -> Arc<Self> {
        let params: MessagesSendParams = serde_json::from_value(row.params).unwrap();
        let target = TextAdmissionTarget {
            owner: owner.owner().clone(),
            conversation,
            topic: None,
            reply: None,
        };
        let original = TextSchedule {
            producer,
            connected,
            owner,
            date: params.schedule_at.unwrap(),
        };
        Self::for_wire(ingest, Original::Schedule(original), target, params, row.id).unwrap()
    }

    pub(crate) fn plugin(&self) -> &str {
        self.producer().plugin()
    }
    pub(crate) fn producer(&self) -> &NativeProducer {
        match &self.original {
            Original::Schedule(original) => &original.producer,
            Original::Notification(original) => &original.producer,
        }
    }
    pub(crate) fn wire(&self) -> &Value {
        &self.wire
    }
    pub(crate) fn live(&self) -> bool {
        match &self.original {
            Original::Schedule(original) => original.live(),
            Original::Notification(original) => original.live(),
        }
    }
    pub(super) fn stored(&self) -> &Value {
        &self.stored
    }
    pub(super) fn target_current(&self, conn: &rusqlite::Connection) -> bool {
        match &self.original {
            Original::Schedule(original) => original.owner.check(conn).is_ok(),
            Original::Notification(original) => original.target.notification_current(conn),
        }
    }
    pub(crate) fn published(&self) -> bool {
        self.published.load(Ordering::Acquire)
    }
    pub(crate) fn note_publication(&self) {
        self.published.store(true, Ordering::Release);
    }

    fn exact_row(&self, row: &OutboxRow) -> bool {
        row.id == self.id
            && row.account_id == self.params.account_id
            && row.chat_id == self.params.chat_id
            && row.topic_id == self.params.topic_id
            && (matches!(self.original, Original::Notification(_)) || row.echo_message_id.is_none())
            && self.params.client_id.as_deref() == Some(row.client_id.as_str())
            && row.method == "messages.send"
            && row.kind == "send_text"
            && row.params == self.stored
    }

    pub(super) fn eligible(&self, conn: &rusqlite::Connection, row: &OutboxRow) -> bool {
        self.live()
            && self.exact_row(row)
            && self.target_current(conn)
            && self.target.validate(conn, &self.params).is_ok()
    }

    pub(crate) fn with_current<T>(&self, publish: impl FnOnce() -> T) -> Option<T> {
        let sealed = lock(&self.sealed);
        if *sealed || !self.live() {
            return None;
        }
        let ingest = self.ingest.try_lock().ok()?;
        let tx = ingest.db().conn().unchecked_transaction().ok()?;
        let row = ch_db::get_outbox(&tx, self.id).ok().flatten()?;
        if row.state != outbox_state::SENDING || !self.eligible(&tx, &row) {
            return None;
        }
        let _publication = match &self.original {
            Original::Schedule(_) => None,
            Original::Notification(original) => Some(original.enter()?),
        };
        self.live().then(publish)
    }

    pub(crate) fn accepts(&self, message: &Message) -> bool {
        let valid_time = match &self.original {
            Original::Schedule(original) => message.is_scheduled == Some(true) && message.sent_at == original.date,
            Original::Notification(_) => message.is_scheduled != Some(true),
        };
        message.direction == Direction::Out
            && valid_time
            && message.chat_id == self.params.chat_id
            && message.topic_id == self.params.topic_id
            && is_valid_id(&message.id)
            && !message.id.starts_with("local:")
            && message.text.as_deref() == Some(self.params.text.as_str())
            && message.media.is_none()
            && message.forward_from.is_none()
            && message.grouped_id.is_none()
            && message.poll.is_none()
            && message.location.is_none()
            && message.contact_card.is_none()
            && message.dice.is_none()
            && message.action.is_none()
            && !matches!(message.delivery, Some(Delivery::Sending | Delivery::Failed))
            && match (&self.params.reply_to, &message.reply_to) {
                (None, None) => true,
                (Some(expected), Some(actual)) => {
                    expected.message_id == actual.message_id
                        && actual
                            .chat_id
                            .as_ref()
                            .is_none_or(|chat| chat == &self.params.chat_id)
                }
                _ => false,
            }
            && self.params.entities.as_ref().is_none_or(|required| {
                required.iter().all(|entity| {
                    message
                        .entities
                        .as_ref()
                        .is_some_and(|actual| actual.contains(entity))
                })
            })
    }

    pub(super) fn seal(&self) -> bool {
        *lock(&self.sealed) = true;
        self.published()
    }

    pub(super) fn accepts_owner(&self, conn: &rusqlite::Connection, row: &OutboxRow) -> bool {
        self.published()
            && match &self.original {
                Original::Schedule(original) => original.owner.check(conn).is_ok(),
                Original::Notification(original) => original.target.notification_owner().check(conn).is_ok(),
            }
            && self.exact_row(row)
            && row.state == outbox_state::SENDING
    }
}

pub(super) fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub(super) fn not_performed() -> ErrorObject {
    ErrorObject::new(
        ErrorCode::Unavailable,
        "The original scheduling request was not sent.",
    )
}
