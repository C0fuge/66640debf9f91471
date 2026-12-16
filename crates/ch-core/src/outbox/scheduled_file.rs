//! The original connected account, destination and date for a managed file schedule.
use super::{
    Inner, Outbox, OutboxRequest, OutboxRow,
    managed_admission::Target,
    managed_dispatch::{Attempt, matching_attempt},
    outbox_state,
};
use crate::{
    host::{HostError, NativeProducer},
    ingest::Ingest,
    managed_sources::SourceInput,
    managed_stage::manifest::{Manifest, Scope, StagedReply},
    runtime::AccountStorageObservation,
};
use ch_protocol::{ErrorCode, ErrorObject, common::Timestamp};
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;

pub(super) const CAPACITY: usize = 64;

/// One exact native interval and destination. This alone grants no file access.
pub struct FileSchedule {
    owner: AccountStorageObservation,
    connected: CancellationToken,
    producer: NativeProducer,
    target: Target,
    scope: Scope,
    date: Timestamp,
    reply: Option<StagedReply>,
}

impl Outbox {
    /// Capture the original connected Telegram destination before verifying or claiming a stage.
    pub async fn capture_file_schedule(
        &self,
        owner: AccountStorageObservation,
        chat: String,
        topic: Option<String>,
        date: Timestamp,
        reply: Option<StagedReply>,
    ) -> std::result::Result<Arc<FileSchedule>, HostError> {
        let context = self.inner.managed.as_ref().ok_or(HostError::ShuttingDown)?;
        let account = owner.owner();
        let unsupported = || HostError::rpc(ErrorObject::not_supported("send.schedule_file"));
        if account.plugin_id != "telegram" {
            return Err(unsupported());
        }
        if !context.accounts.owns_storage_observation(&owner)
            || owner.is_revoked()
            || !super::valid_text_schedule(date, ch_db::now_millis())
        {
            return Err(HostError::code(
                ErrorCode::InvalidParams,
                "invalid scheduled file admission",
            ));
        }
        let connected = context
            .host
            .connected_account_token(&account.plugin_id, &account.account_id)
            .ok_or(HostError::ShuttingDown)?;
        if !context
            .host
            .supports_file_schedule(&account.plugin_id, &account.account_id)
        {
            return Err(unsupported());
        }
        let producer = context
            .host
            .source_producer(&account.plugin_id, &account.account_id)
            .await?;
        if producer.account() != account.account_id
            || producer.plugin() != account.plugin_id
            || !producer.supports_file_schedule()
        {
            return Err(unsupported());
        }
        let scope = Scope {
            account: account.account_id.clone(),
            plugin: account.plugin_id.clone(),
            account_created: account.created_at,
            chat,
            topic,
        };
        let target = {
            let ingest = self.inner.ingest();
            let snapshot = ingest
                .db()
                .conn()
                .unchecked_transaction()
                .map_err(|_| HostError::ShuttingDown)?;
            let conflict =
                || HostError::code(ErrorCode::Forbidden, "scheduled file destination changed");
            let target = Target::capture(&snapshot, account, &scope.chat, scope.topic.as_deref())
                .map_err(|_| conflict())?;
            if reply.as_ref().is_some_and(|reply| {
                !reply.scheduled() || !matches!(reply.matches(&snapshot, &scope), Ok(true))
            }) {
                return Err(conflict());
            }
            target
                .check(&snapshot, &owner, &scope.chat, scope.topic.as_deref())
                .map_err(|_| conflict())?;
            target
        };
        let schedule = Arc::new(FileSchedule {
            owner,
            connected,
            producer,
            target,
            scope,
            date,
            reply,
        });
        if !schedule.live() {
            return Err(HostError::ShuttingDown);
        }
        Ok(schedule)
    }

    /// Check the exact destination and reply before the App claims its staged bytes.
    pub fn file_schedule_current(&self, original: &FileSchedule) -> bool {
        let ingest = self.inner.ingest();
        ingest
            .db()
            .conn()
            .unchecked_transaction()
            .is_ok_and(|tx| original.check(&tx))
    }
}

impl FileSchedule {
    /// Whether this admission can still use the captured connection and future date.
    pub fn live(&self) -> bool {
        !self.connected.is_cancelled()
            && !self.owner.is_revoked()
            && self.producer.live()
            && super::valid_text_schedule(self.date, ch_db::now_millis())
    }

    pub(super) fn matches(
        &self,
        owner: &AccountStorageObservation,
        request: &OutboxRequest,
        manifest: &Manifest,
    ) -> bool {
        let expected = self.reply.as_ref().map(StagedReply::target);
        self.scope == manifest.scope
            && self.reply.as_ref() == manifest.reply()
            && matches!(request, OutboxRequest::SendFile(p) if &self.owner == owner
                && p.account_id == self.producer.account() && p.chat_id == self.scope.chat && p.topic_id == self.scope.topic
                && p.schedule_at == Some(self.date) && p.silent.is_none() && p.reply_to == expected)
    }

    pub(super) fn check(&self, conn: &rusqlite::Connection) -> bool {
        self.live()
            && self
                .target
                .check(
                    conn,
                    &self.owner,
                    &self.scope.chat,
                    self.scope.topic.as_deref(),
                )
                .is_ok()
            && self
                .reply
                .as_ref()
                .is_none_or(|reply| matches!(reply.matches(conn, &self.scope), Ok(true)))
    }

    pub(super) fn producer(&self) -> &NativeProducer {
        &self.producer
    }
}

/// The exact persisted managed attempt held through the first actual pipe write.
pub(crate) struct ScheduledFileFrame {
    ingest: Arc<Mutex<Ingest>>,
    schedule: Arc<FileSchedule>,
    attempt: Attempt,
    input: Arc<SourceInput>,
    sources_stop: CancellationToken,
    outbox_stop: CancellationToken,
    #[cfg(test)]
    checkpoint: Option<Arc<super::TextCheckpoint>>,
}

impl ScheduledFileFrame {
    pub(super) fn new(
        inner: &Inner,
        schedule: Arc<FileSchedule>,
        attempt: Attempt,
        input: Arc<SourceInput>,
        sources_stop: CancellationToken,
    ) -> Self {
        Self {
            ingest: inner.ingest.clone(),
            schedule,
            attempt,
            input,
            sources_stop,
            outbox_stop: inner.stopping.clone(),
            #[cfg(test)]
            checkpoint: super::scheduled_text::lock(&inner.managed_checkpoint).clone(),
        }
    }

    fn live(&self) -> bool {
        !self.sources_stop.is_cancelled()
            && !self.outbox_stop.is_cancelled()
            && self.schedule.live()
    }

    pub(crate) fn with_current<T>(&self, publish: impl FnOnce() -> T) -> Option<T> {
        #[cfg(test)]
        if let Some(checkpoint) = &self.checkpoint {
            checkpoint("scheduled-file-writer");
        }
        if !self.live() {
            return None;
        }
        let ingest = self.ingest.try_lock().ok()?;
        let tx = ingest.db().conn().unchecked_transaction().ok()?;
        let row = matching_attempt(&tx, &self.attempt).ok().flatten()?;
        let exposed: bool = tx
            .query_row(
                "SELECT state = 'exposed' FROM managed_dispatch WHERE id=?1",
                [self.attempt.id],
                |r| r.get(0),
            )
            .ok()?;
        if !exposed
            || row.state != outbox_state::SENDING
            || row.echo_message_id.is_some()
            || !self.schedule.check(&tx)
        {
            return None;
        }
        // The same selected SourceInput owns this lock through the physical poll.
        self.input
            .with_publication(|| self.live().then(publish))
            .ok()
            .flatten()
    }
}

/// Held through the actual native response or the submitted settlement job.
pub(super) struct SettlementActivity {
    row: i64,
    wake: Option<Arc<tokio::sync::Notify>>,
}

impl SettlementActivity {
    pub(super) fn register(
        inner: &Inner,
        row: &OutboxRow,
        wake: Option<Arc<tokio::sync::Notify>>,
    ) -> Arc<Self> {
        let owner = Arc::new(Self { row: row.id, wake });
        let mut active = super::scheduled_text::lock(&inner.scheduled_file_settlements);
        active.retain(|_, activity| activity.strong_count() > 0);
        active.insert(row.client_id.clone(), Arc::downgrade(&owner));
        owner
    }
}

impl Drop for SettlementActivity {
    fn drop(&mut self) {
        if let Some(wake) = &self.wake {
            wake.notify_one();
        }
    }
}

pub(super) fn settling(inner: &Inner, row: &OutboxRow) -> bool {
    super::scheduled_text::lock(&inner.scheduled_file_settlements)
        .get(&row.client_id)
        .and_then(std::sync::Weak::upgrade)
        .is_some_and(|activity| activity.row == row.id)
}
