//! An explicit read acknowledgement for one originally displayed cached frontier.
use std::sync::{
    Arc, Mutex, OnceLock,
    atomic::{AtomicU8, Ordering},
};

use ch_db::{HistoryGeneration, MessageRow};
use ch_protocol::{
    capabilities::{Capabilities, Flag},
    events::ReadInboxEvent,
    methods::ReadSendReceiptParams,
};
use rusqlite::Connection;
use tokio_util::sync::CancellationToken;

use super::{AccountStorageObservation, Core, NotificationActionEpoch, NotificationActionGuard};
use crate::{history::ChatKey, ingest::Ingest};

/// Failure of the original explicit read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkReadError {
    /// The displayed owner or unread frontier changed.
    Conflict,
    /// The account cannot issue the requested kind of receipt.
    Unsupported,
    /// The original account is offline or the writer is unavailable.
    Unavailable,
    /// Native work could have occurred, but no exact acknowledgement arrived.
    OutcomeUnknown,
}

/// A candidate matching the same validity rules used by the cached UI.
pub fn incoming_receipt_anchor(message: &MessageRow) -> bool {
    message.direction == "in"
        && !message.is_deleted()
        && !message.is_scheduled
        && !message.message_id.starts_with("local:")
        && !matches!(message.delivery.as_deref(), Some("sending" | "failed"))
}

/// Captured only before dispatch; the same snapshot authorizes publication and local commit.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Frontier {
    count: i64,
    watermark: Option<String>,
    last_message_at: Option<i64>,
    marked_unread: Option<bool>,
    parent_forum: Option<bool>,
    topic_scope: Option<super::incoming_read::TopicReadScope>,
}

#[derive(Clone)]
struct Original {
    owner: AccountStorageObservation,
    me_user_id: Option<String>,
    thread: ChatKey,
    generation: HistoryGeneration,
    row_id: i64,
    row_birth: i64,
    row_time: i64,
    message_id: String,
    require_ordinary: bool,
}

impl Original {
    fn snapshot(&self, conn: &Connection) -> Result<Option<Frontier>, ch_db::Error> {
        self.snapshot_and_observe(conn, |_, _, _| ())
            .map(|snapshot| snapshot.map(|(frontier, ())| frontier))
    }

    fn snapshot_and_observe<T>(
        &self,
        conn: &Connection,
        observe: impl FnOnce(&ch_db::ConversationRow, &MessageRow, &Frontier) -> T,
    ) -> Result<Option<(Frontier, T)>, ch_db::Error> {
        if self.owner.check(conn).is_err() {
            return Ok(None);
        }
        let Some(chat) =
            ch_db::get_conversation(conn, &self.thread.account_id, &self.thread.chat_id)?
                .filter(|chat| !chat.is_gone && chat.id == self.generation.conversation_id)
        else {
            return Ok(None);
        };
        if ch_db::history_generation(conn, chat.id)? != self.generation {
            return Ok(None);
        }
        if !ch_db::get_account(conn, &self.thread.account_id)?
            .is_some_and(|row| row.enabled && row.me_user_id == self.me_user_id)
        {
            return Ok(None);
        }
        let Some(message) = ch_db::get_message(conn, chat.id, &self.message_id)?.filter(|row| {
            row.id == self.row_id
                && row.created_at == self.row_birth
                && row.sent_at == self.row_time
                && row.topic_id == self.thread.topic_id
                && incoming_receipt_anchor(row)
                && (!self.require_ordinary || row.action.is_none())
        }) else {
            return Ok(None);
        };
        let topic = self.thread.topic_id.as_deref();
        if topic.is_none() && chat.is_forum == Some(true) {
            return Ok(None);
        }
        let frontier = if let Some(topic_id) = topic {
            let Some(topic) = ch_db::get_topic(conn, chat.id, topic_id)?.filter(|row| !row.is_gone)
            else {
                return Ok(None);
            };
            Frontier {
                count: topic.unread_count,
                watermark: topic.read_inbox_max_id,
                last_message_at: topic.last_message_at,
                marked_unread: None,
                parent_forum: chat.is_forum,
                topic_scope: Some((topic.id, topic.created_at, topic.hidden)),
            }
        } else {
            Frontier {
                count: chat.unread_count,
                watermark: chat.read_inbox_max_id.clone(),
                last_message_at: chat.last_message_at,
                marked_unread: chat.marked_unread,
                parent_forum: chat.is_forum,
                topic_scope: None,
            }
        };

        // A message arriving behind the selected row must veto before both
        // publication and local commit. Telegram receipts compare numeric IDs;
        // the current MAX read mark compares sender timestamps.
        let telegram = self.owner.owner().plugin_id == "telegram";
        let newer = crate::ingest::cached_inbox_after(conn, &message, topic, telegram)?;
        let gap_after_anchor: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM history_gap AS gap WHERE gap.conversation_id=?1
                AND (?2 IS NULL OR gap.topic_id=?2)
                AND NOT EXISTS(SELECT 1 FROM message AS bound
                    WHERE bound.conversation_id=gap.conversation_id
                      AND bound.message_id=gap.before_message_id
                      AND COALESCE(bound.topic_id,'')=gap.topic_id
                      AND (bound.sent_at,bound.id)<=(?3,?4)))",
            rusqlite::params![chat.id, topic, message.sent_at, message.id],
            |row| row.get(0),
        )?;
        let missing_tail =
            crate::ingest::missing_cached_tail(conn, chat.id, topic, frontier.last_message_at)?;
        if newer || missing_tail || gap_after_anchor || self.owner.is_revoked() {
            return Ok(None);
        }
        if let Some(watermark) = frontier.watermark.as_deref() {
            let advances_backwards = if telegram {
                watermark
                    .parse::<i64>()
                    .ok()
                    .zip(self.message_id.parse::<i64>().ok())
                    .is_some_and(|(current, proposed)| current > proposed)
            } else {
                ch_db::get_message(conn, chat.id, watermark)?
                    .is_some_and(|row| row.sent_at > message.sent_at)
            };
            if advances_backwards {
                return Ok(None);
            }
        }
        let observed = observe(&chat, &message, &frontier);
        Ok(Some((frontier, observed)))
    }
}

/// An exact original thread, cached anchor and account run observed by History.
pub struct ReadObservation {
    original: Original,
    frontier: Frontier,
    run: CancellationToken,
    caps: Arc<Capabilities>,
    scope: super::incoming_read::ReadScopeStamps,
    notification_epoch: Option<NotificationActionEpoch>,
}

impl ReadObservation {
    /// Equality marker of the original displayed scope and cached anchor.
    pub fn scope_revision(&self) -> &str {
        &self.scope.revision
    }

    /// Original chat and topic identity independent of the current anchor.
    pub fn scope_identity(&self) -> &str {
        &self.scope.identity
    }

    fn current(&self) -> bool {
        !self.run.is_cancelled()
            && !self.original.owner.is_revoked()
            && self.notification_epoch.as_ref().is_none_or(NotificationActionEpoch::current)
    }

    fn enter(&self) -> Option<Option<NotificationActionGuard<'_>>> {
        match &self.notification_epoch {
            Some(epoch) => Some(Some(epoch.enter()?)),
            None => Some(None),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Disposition {
    GhostLocal,
    NativePublished,
}

const NO_ECHO: u8 = 0;
const PENDING_ZERO_ECHO: u8 = 1;
const ZERO_ECHO: u8 = 2;
const NONZERO_OR_AMBIGUOUS_ECHO: u8 = 3;

pub(crate) struct ReadFrame {
    observed: ReadObservation,
    ingest: Arc<Mutex<Ingest>>,
    _work: Arc<dyn Send + Sync>,
    disposition: OnceLock<Disposition>,
    inbox_echo: AtomicU8,
}

impl ReadFrame {
    pub(crate) fn account(&self) -> &str {
        &self.observed.original.thread.account_id
    }

    pub(crate) fn plugin(&self) -> &str {
        &self.observed.original.owner.owner().plugin_id
    }

    pub(crate) fn params(&self) -> ReadSendReceiptParams {
        ReadSendReceiptParams {
            account_id: self.account().to_owned(),
            chat_id: self.observed.original.thread.chat_id.clone(),
            topic_id: self.observed.original.thread.topic_id.clone(),
            max_message_id: self.observed.original.message_id.clone(),
        }
    }

    pub(crate) fn matches_run(&self, caps: &Arc<Capabilities>) -> bool {
        self.observed.current() && Arc::ptr_eq(&self.observed.caps, caps)
    }

    pub(crate) fn with_frontier<T>(&self, publish: impl FnOnce() -> T) -> Option<T> {
        // Never block a running plugin writer on work it might itself be gating.
        let ingest = self.ingest.try_lock().ok()?;
        let conn = ingest.db().conn();
        let snapshot = conn.unchecked_transaction().ok()?;
        if self
                .observed
                .original
                .snapshot(&snapshot)
                .ok()
                .flatten()
                .as_ref()
                != Some(&self.observed.frontier)
        {
            return None;
        }
        let _publication = self.observed.enter()?;
        self.observed.current().then(publish)
    }

    pub(crate) fn note_publication(&self) {
        let _ = self.disposition.set(Disposition::NativePublished);
    }

    pub(crate) fn note_ghost_local(&self) -> bool {
        self.observed.notification_epoch.is_none()
            && self.disposition.set(Disposition::GhostLocal).is_ok()
    }

    pub(crate) fn matches_inbox_echo(&self, event: &ReadInboxEvent) -> bool {
        let original = &self.observed.original;
        self.plugin() == "max"
            && event.account_id == self.account()
            && event.chat_id == original.thread.chat_id
            && event.topic_id == original.thread.topic_id
            && event.max_message_id == original.message_id
    }

    pub(crate) fn can_stage_inbox_echo(&self) -> bool {
        self.disposition.get() == Some(&Disposition::NativePublished)
            && !self.observed.run.is_cancelled()
            && !self.observed.original.owner.is_revoked()
    }

    pub(crate) fn register_inbox_echo(&self, unread: Option<u64>) -> bool {
        // A genuine MAX handler issues at most one exact callback. Capture
        // conflicting evidence on arrival, even if its delivery later fails.
        if unread == Some(0)
            && self
                .inbox_echo
                .compare_exchange(
                    NO_ECHO,
                    PENDING_ZERO_ECHO,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                )
                .is_ok()
        {
            return true;
        }
        self.inbox_echo
            .store(NONZERO_OR_AMBIGUOUS_ECHO, Ordering::Release);
        false
    }

    pub(crate) fn stage_inbox_zero(&self) {
        let _ = self.inbox_echo.compare_exchange(
            PENDING_ZERO_ECHO,
            ZERO_ECHO,
            Ordering::AcqRel,
            Ordering::Acquire,
        );
    }

    fn settlement_error(&self) -> MarkReadError {
        match self.disposition.get() {
            Some(Disposition::NativePublished) => MarkReadError::OutcomeUnknown,
            _ => MarkReadError::Unavailable,
        }
    }

    pub(crate) fn accept_result(&self, empty_ack: bool) -> Result<(), MarkReadError> {
        match (self.disposition.get(), empty_ack) {
            (Some(Disposition::NativePublished), true)
                if self.plugin() == "max"
                    && self.inbox_echo.load(Ordering::Acquire) != ZERO_ECHO =>
            {
                Err(MarkReadError::Conflict)
            }
            (Some(_), true) => Ok(()),
            (Some(Disposition::NativePublished), false) => Err(MarkReadError::OutcomeUnknown),
            _ => Err(MarkReadError::Conflict),
        }
    }

    fn check_commit(&self, conn: &Connection) -> Option<Option<NotificationActionGuard<'_>>> {
        let current = self.observed.original.snapshot(conn).ok().flatten()?;
        if current.parent_forum != self.observed.frontier.parent_forum
            || current.topic_scope != self.observed.frontier.topic_scope
        {
            return None;
        }
        let valid = if self.disposition.get() == Some(&Disposition::NativePublished) && self.plugin() == "max" {
            self.inbox_echo.load(Ordering::Acquire) == ZERO_ECHO
                && current == self.observed.frontier
        } else {
            current == self.observed.frontier
            // Some connectors send their genuine matching read.inbox update
            // before replying. Only accept that exact, fully read frontier.
            || (current.last_message_at == self.observed.frontier.last_message_at
                && current.watermark.as_deref() == Some(&self.observed.original.message_id)
                && current.count == 0
                && current.marked_unread != Some(true))
        };
        if !valid { return None; }
        let commit = self.observed.enter()?;
        self.observed.current().then_some(commit)
    }
}

impl Core {
    /// Capture the displayed anchor, unread frontier and current native account identity.
    pub async fn observe_conversation_read(
        &self,
        owner: AccountStorageObservation,
        thread: ChatKey,
        generation: HistoryGeneration,
        row: &MessageRow,
    ) -> Result<ReadObservation, MarkReadError> {
        if thread.account_id != owner.owner().account_id
            || generation.conversation_id != row.conversation_id
            || thread.topic_id != row.topic_id
            || !incoming_receipt_anchor(row)
        {
            return Err(MarkReadError::Conflict);
        }
        let plugin = &owner.owner().plugin_id;
        if thread.topic_id.is_some() && plugin != "telegram" {
            return Err(MarkReadError::Unsupported);
        }
        let caps = self
            .host()
            .plugin_state(plugin)
            .and_then(|state| state.capabilities().cloned())
            .ok_or(MarkReadError::Unavailable)?;
        if caps.0.get("read_receipts") != Some(&Flag::Bool(true)) {
            return Err(MarkReadError::Unsupported);
        }
        let run = self
            .host()
            .connected_account_token(plugin, &thread.account_id)
            .ok_or(MarkReadError::Unavailable)?;
        let original = Original {
            me_user_id: owner.owner().me_user_id.clone(),
            owner,
            thread,
            generation,
            row_id: row.id,
            row_birth: row.created_at,
            row_time: row.sent_at,
            message_id: row.message_id.clone(),
            require_ordinary: false,
        };
        let capture = original.clone();
        let (frontier, scope) = self
            .ingest()
            .with_ingest(move |ingest| {
                let read = ingest.db().conn().unchecked_transaction()?;
                capture.snapshot_and_observe(&read, |chat, row, frontier| {
                    super::incoming_read::scope_stamps(
                        capture.owner.owner(),
                        chat,
                        &capture.generation,
                        frontier.topic_scope,
                        row,
                    )
                })
            })
            .await
            .map_err(|_| MarkReadError::Unavailable)?
            .map_err(|_| MarkReadError::Unavailable)?
            .ok_or(MarkReadError::Conflict)?;
        if run.is_cancelled() || original.owner.is_revoked() {
            return Err(MarkReadError::Conflict);
        }
        Ok(ReadObservation {
            original,
            frontier,
            run,
            caps,
            scope,
            notification_epoch: None,
        })
    }

    /// Observe the exact committed popup target from its original native run.
    /// The caller's final gate is checked at first publication and local commit.
    pub async fn observe_notification_read(
        &self,
        target: super::IncomingReadTarget,
        epoch: NotificationActionEpoch,
    ) -> Result<ReadObservation, MarkReadError> {
        let (owner, generation, run, me_user_id) = target.notification_scope();
        let (owner, generation, run, me_user_id) =
            (owner.clone(), generation.clone(), run.clone(), me_user_id.map(str::to_owned));
        let plugin = &owner.owner().plugin_id;
        if target.thread().topic_id.is_some() && plugin != "telegram" {
            return Err(MarkReadError::Unsupported);
        }
        let caps = self.host().plugin_state(plugin)
            .and_then(|state| state.capabilities().cloned())
            .ok_or(MarkReadError::Unavailable)?;
        if caps.get("read_receipts") != Some(&Flag::Bool(true)) {
            return Err(MarkReadError::Unsupported);
        }
        let (original, frontier, scope) = self.ingest().with_ingest(move |ingest| {
            let read = ingest.db().conn().unchecked_transaction()?;
            if !target.notification_current(&read) {
                return Ok::<_, ch_db::Error>(None);
            }
            let Some(row) = ch_db::get_message_by_id(&read, target.row_key())? else {
                return Ok(None);
            };
            let original = Original {
                owner, me_user_id,
                thread: target.thread().clone(),
                generation,
                row_id: row.id,
                row_birth: row.created_at,
                row_time: row.sent_at,
                message_id: row.message_id,
                require_ordinary: true,
            };
            Ok(original.snapshot_and_observe(&read, |chat, row, frontier| {
                let owner = original.owner.owner();
                let mut identity = owner.clone();
                identity.me_user_id.clone_from(&original.me_user_id);
                super::incoming_read::scope_stamps(
                    &identity, chat, &original.generation, frontier.topic_scope, row,
                )
            })?.filter(|(_, scope)| scope.revision == target.scope_revision())
                .map(|(frontier, scope)| (original, frontier, scope)))
        }).await.map_err(|_| MarkReadError::Unavailable)?
            .map_err(|_| MarkReadError::Unavailable)?
            .ok_or(MarkReadError::Conflict)?;
        let observed = ReadObservation {
            original, frontier, run, caps, scope,
            notification_epoch: Some(epoch.bind_storage(self.managed_proofs().notification_failure_epoch())),
        };
        observed.current().then_some(observed).ok_or(MarkReadError::Conflict)
    }

    pub(crate) async fn original_read_frame(
        &self,
        observed: ReadObservation,
    ) -> Result<Arc<ReadFrame>, MarkReadError> {
        if !observed.current() {
            return Err(MarkReadError::Conflict);
        }
        let binding = self
            .accounts()
            .storage_binding_for_observation(&observed.original.owner)
            .await
            .map_err(|_| MarkReadError::Conflict)?;
        // A malformed/undrained native response retains this original count.
        // Release the short storage reader so removal can see the count and
        // refuse, instead of waiting for a process it has not yet stopped.
        let work = binding
            .observation()
            .retain_original_work(Arc::new(()))
            .map_err(|_| MarkReadError::Conflict)?;
        drop(binding);
        Ok(Arc::new(ReadFrame {
            observed,
            ingest: self.ingest().shared_ingest(),
            _work: work,
            disposition: OnceLock::new(),
            inbox_echo: AtomicU8::new(NO_ECHO),
        }))
    }

    /// Mark precisely the observed cached inbox frontier with the current ghost policy.
    pub async fn mark_conversation_read(
        &self,
        observed: ReadObservation,
    ) -> Result<(), MarkReadError> {
        let frame = self.original_read_frame(observed).await?;
        let result = self.host().call_read_receipt(frame.clone()).await;
        frame.accept_result(
            result.is_ok_and(|value| value.as_object().is_some_and(serde_json::Map::is_empty)),
        )?;
        let settlement_error = frame.settlement_error();
        let applied = self
            .ingest()
            .with_ingest(move |ingest| {
                let original = &frame.observed.original;
                ingest.apply_original_read(
                    &original.thread.account_id,
                    &original.thread.chat_id,
                    original.thread.topic_id.as_deref(),
                    &original.message_id,
                    |conn| frame.check_commit(conn),
                )
            })
            .await
            .map_err(|_| settlement_error)?
            .map_err(|_| settlement_error)?
            .ok_or(MarkReadError::Conflict)?;
        self.bus().publish_local("readReceipt", applied);
        Ok(())
    }
}
