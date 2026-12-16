//! Original, live media sources from owned message ingest.
use std::{
    collections::BTreeSet,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use ch_db::{Db, HistoryGeneration, MessageRow};
use ch_protocol::{
    dto::{Media, MediaKind},
    methods::{MediaDownloadParams, MediaWhat},
};
use rusqlite::{Connection, Transaction, TransactionBehavior};
use serde_json::Value;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use super::{AccountStorageObservation, Core, LogicalOwnerObservation};
use crate::{
    history::ChatKey,
    host::HostError,
    ingest::{Applied, Change, Ingest},
};

const MAX_TARGETS: usize = 32;
const MAX_PENDING: Duration = Duration::from_secs(8);
type TopicIdentity = (i64, i64);

#[derive(Clone, Debug)]
pub(crate) struct MediaDownloadSource {
    pub(crate) storage: Arc<AccountStorageObservation>,
    pub(crate) connected: CancellationToken,
    pub(crate) ghost: CancellationToken,
    pub(crate) accepted_at: Instant,
    pub(crate) http_size: bool,
}

#[derive(Clone, Debug, PartialEq)]
enum MediaIdentity {
    Single(Box<Media>),
    Album(Value),
}

impl MediaIdentity {
    fn for_row(row: &MessageRow, plugin: &str, http_size: bool) -> Option<Self> {
        if row.deleted_at.is_some()
            || row.is_scheduled
            || row.action.is_some()
            || matches!(row.delivery.as_deref(), Some("sending" | "failed"))
        {
            return None;
        }
        if let Some(media) = &row.media {
            if !matches!(
                media.kind,
                MediaKind::Photo
                    | MediaKind::Video
                    | MediaKind::Gif
                    | MediaKind::VideoNote
                    | MediaKind::Document
                    | MediaKind::Voice
                    | MediaKind::Music
            ) || !(media.bytes.is_some_and(|bytes| bytes > 0)
                || http_size
                    && media.bytes.is_none()
                    && matches!(
                        media.kind,
                        MediaKind::Photo
                            | MediaKind::Video
                            | MediaKind::VideoNote
                            | MediaKind::Voice
                    ))
                || media.path.is_some()
            {
                return None;
            }
            let mut media = media.clone();
            media.thumb_path = None;
            return Some(Self::Single(Box::new(media)));
        }
        let attachments = row.ext.as_ref()?.get("max")?.get("attachments")?;
        (plugin == "max"
            && attachments
                .as_array()
                .is_some_and(|a| (2..=10).contains(&a.len()))
            && serde_json::to_vec(attachments).ok()?.len() <= 16_384)
            .then(|| Self::Album(attachments.clone()))
    }

    fn bytes(&self, attachment: Option<&str>) -> Option<Option<u64>> {
        match self {
            Self::Single(media) if attachment.is_none() => Some(media.bytes),
            Self::Album(members) => {
                let id = attachment?;
                let member = members
                    .as_array()?
                    .iter()
                    .find(|member| member["id"].as_str() == Some(id))?;
                let media = &member["media"];
                if !matches!(media["kind"].as_str(), Some("photo" | "video")) {
                    return None;
                }
                match &media["bytes"] {
                    Value::Null => Some(None),
                    length => Some(Some(length.as_u64()?)),
                }
            }
            _ => None,
        }
    }
}

/// A pending hint with the original storage, chat, topic, message and media identities.
/// Only Core can produce it, after observing an owned live message commit.
#[derive(Clone, Debug)]
pub struct AutoDownloadTarget {
    source: MediaDownloadSource,
    owner: LogicalOwnerObservation,
    thread: ChatKey,
    history: HistoryGeneration,
    chat_kind: String,
    is_forum: Option<bool>,
    topic: Option<TopicIdentity>,
    message_id: String,
    row: i64,
    created_at: i64,
    sent_at: i64,
    edited_at: Option<i64>,
    media: MediaIdentity,
    attempted: Arc<Mutex<BTreeSet<Option<String>>>>,
}

impl AutoDownloadTarget {
    /// Original sparse route.
    pub fn thread(&self) -> &ChatKey {
        &self.thread
    }
    /// Cached conversation kind.
    pub fn chat_kind(&self) -> &str {
        &self.chat_kind
    }
    /// Original remote message ID.
    pub fn message_id(&self) -> &str {
        &self.message_id
    }
    /// Cached row identity for coalescing ephemeral work.
    pub fn row_key(&self) -> i64 {
        self.row
    }
    /// The original storage generation, for a bounded cache read.
    pub fn storage(&self) -> &AccountStorageObservation {
        &self.source.storage
    }
    /// Time of acceptance on the original connection.
    pub fn accepted_at(&self) -> Instant {
        self.source.accepted_at
    }
    /// Exact observed object size, or the user's limit for the original MAX
    /// source whose pinned native downloader must prove its HTTPS object size.
    pub fn download_bound(&self, attachment: Option<&str>, limit: u64) -> Option<u64> {
        match self.media.bytes(attachment)? {
            Some(bytes) if (1..=limit).contains(&bytes) => Some(bytes),
            None if self.source.http_size && limit != 0 => Some(limit),
            _ => None,
        }
    }
    /// Whether a transfer needs a definite byte count from the HTTP receipt.
    pub fn requires_http_size(&self, attachment: Option<&str>) -> bool {
        self.source.http_size && self.media.bytes(attachment) == Some(None)
    }
    /// End of the original admission window, independent of transfer lifetime.
    pub fn admission_deadline(&self) -> Instant {
        self.source.accepted_at + MAX_PENDING
    }
    /// Whether this hint can still start work.
    pub fn pending(&self) -> bool {
        Instant::now() < self.admission_deadline() && self.live()
    }
    /// Wait for automatic work to lose the original connected/storage or ghost scope.
    pub async fn revoked(&self) {
        let storage = self.source.storage.revocation();
        tokio::select! {
            _ = self.source.connected.cancelled() => {},
            _ = self.source.ghost.cancelled() => {},
            _ = storage.cancelled() => {},
        }
    }
    /// Negative gate for the original connected account and storage interval.
    pub fn same_run(&self) -> bool {
        !self.source.connected.is_cancelled()
            && !self.owner.is_revoked()
            && !self.source.storage.is_revoked()
    }
    fn live(&self) -> bool {
        self.same_run() && !self.source.ghost.is_cancelled()
    }
    /// Recheck the original source before dispatch and cache adoption.
    pub fn current_in(&self, conn: &Connection) -> bool {
        self.live() && self.matches(conn).unwrap_or(false) && self.live()
    }
    fn matches(&self, conn: &Connection) -> ch_db::Result<bool> {
        let Some(chat) =
            ch_db::get_conversation(conn, &self.thread.account_id, &self.thread.chat_id)?
        else {
            return Ok(false);
        };
        if !current_owner(conn, &self.source.storage)?
            || chat.is_gone
            || chat.kind != self.chat_kind
            || chat.is_forum != self.is_forum
            || chat.id != self.history.conversation_id
            || ch_db::history_generation(conn, chat.id)? != self.history
            || topic_identity(conn, &self.thread, chat.id)? != Some(self.topic)
        {
            return Ok(false);
        }
        Ok(
            ch_db::get_message_by_id(conn, self.row)?.is_some_and(|row| {
                row.created_at == self.created_at
                    && row.sent_at == self.sent_at
                    && row.edited_at == self.edited_at
                    && row.message_id == self.message_id
                    && row.conversation_id == chat.id
                    && row.topic_id == self.thread.topic_id
                    && MediaIdentity::for_row(&row, self.owner.plugin_id(), self.source.http_size)
                        .as_ref()
                        == Some(&self.media)
            }),
        )
    }
}

fn current_owner(conn: &Connection, storage: &AccountStorageObservation) -> ch_db::Result<bool> {
    Ok(
        ch_db::get_account(conn, &storage.owner().account_id)?.is_some_and(|row| {
            row.plugin_id == storage.owner().plugin_id
                && row.created_at == storage.owner().created_at
                && row.enabled
                && row.state == "connected"
                && !row.reconnecting
        }),
    )
}

fn topic_identity(
    conn: &Connection,
    thread: &ChatKey,
    chat: i64,
) -> ch_db::Result<Option<Option<TopicIdentity>>> {
    let Some(topic) = thread.topic_id.as_deref() else {
        return Ok(Some(None));
    };
    Ok(ch_db::get_topic(conn, chat, topic)?
        .filter(|topic| !topic.is_gone && !topic.hidden)
        .map(|topic| Some((topic.id, topic.created_at))))
}

fn remote_id(id: &str) -> Option<i64> {
    let number = id.parse::<i64>().ok()?;
    (number.to_string() == id).then_some(number)
}

pub(super) fn committed_targets(
    conn: &Connection,
    owner: &LogicalOwnerObservation,
    source: MediaDownloadSource,
    applied: &Applied,
) -> ch_db::Result<Vec<AutoDownloadTarget>> {
    if applied.event != "messages.upsert"
        || !ch_protocol::common::is_valid_id(owner.account_id())
        || !current_owner(conn, &source.storage)?
        || owner.is_revoked()
        || source.connected.is_cancelled()
        || source.ghost.is_cancelled()
        || source.storage.is_revoked()
        || source.accepted_at.elapsed() > MAX_PENDING
    {
        return Ok(vec![]);
    }
    let telegram = owner.plugin_id() == "telegram";
    let created = applied
        .changes
        .iter()
        .filter_map(|change| match change {
            Change::MessagesUpserted {
                chat_id, created, ..
            } if remote_id(chat_id).is_some_and(|id| !telegram || (id != 0 && id != i64::MIN)) => {
                Some((chat_id, created))
            }
            _ => None,
        })
        .flat_map(|(chat, ids)| ids.iter().map(move |id| (chat, id)))
        .take(MAX_TARGETS);
    let mut targets = Vec::new();
    for (chat_id, message_id) in created {
        if !remote_id(message_id).is_some_and(|id| {
            if telegram {
                (1..=i64::from(i32::MAX)).contains(&id)
            } else {
                id != 0
            }
        }) {
            continue;
        }
        let Some(chat) =
            ch_db::get_conversation(conn, owner.account_id(), chat_id)?.filter(|chat| {
                !chat.is_gone && matches!(chat.kind.as_str(), "dm" | "group" | "channel")
            })
        else {
            continue;
        };
        let Some(row) = ch_db::get_message(conn, chat.id, message_id)? else {
            continue;
        };
        let Some(media) = MediaIdentity::for_row(&row, owner.plugin_id(), source.http_size) else {
            continue;
        };
        if row
            .topic_id
            .as_deref()
            .is_some_and(|id| ch_db::canonical_history_id(id).is_none())
        {
            continue;
        }
        let thread = ChatKey {
            account_id: owner.account_id().into(),
            chat_id: chat_id.clone(),
            topic_id: row.topic_id,
        };
        let Some(topic) = topic_identity(conn, &thread, chat.id)? else {
            continue;
        };
        targets.push(AutoDownloadTarget {
            source: source.clone(),
            owner: owner.clone(),
            history: ch_db::history_generation(conn, chat.id)?,
            thread,
            topic,
            chat_kind: chat.kind,
            is_forum: chat.is_forum,
            media,
            attempted: Arc::default(),
            message_id: message_id.clone(),
            row: row.id,
            created_at: row.created_at,
            sent_at: row.sent_at,
            edited_at: row.edited_at,
        });
    }
    Ok(targets)
}

type Eligible = dyn Fn(&Db) -> bool + Send + Sync;

/// Original App transfer controls. The Host drops the settlement sender only
/// after it refuses publication, sees an original terminal reply, or drains
/// the original process. A public timeout alone leaves the sender owned.
pub struct AutoDownloadDispatch {
    /// Cancellation for the automatic transfer.
    pub cancel: CancellationToken,
    /// Request correlation for bounded progress.
    pub request_id: Arc<std::sync::OnceLock<i64>>,
    /// Dropped at actual native settlement.
    pub settlement: oneshot::Sender<()>,
    /// Actual App transfer permits retained as long as Host owns the request.
    pub transfer_permits: Arc<dyn Send + Sync>,
    /// Maximum transfer bytes verified against the original cached size.
    pub max_bytes: u64,
}

pub(crate) struct AutoDownloadFrame {
    target: Arc<AutoDownloadTarget>,
    ingest: Arc<Mutex<Ingest>>,
    cancel: CancellationToken,
    eligible: Box<Eligible>,
    failed: CancellationToken,
    _settlement: oneshot::Sender<()>,
    _work: Arc<dyn Send + Sync>,
}

impl AutoDownloadFrame {
    pub(crate) fn matches(&self, event: &ch_protocol::events::MediaReadyEvent) -> bool {
        event.account_id == self.target.thread.account_id
            && event.chat_id == self.target.thread.chat_id
            && event.message_id == self.target.message_id
    }
    pub(crate) fn with_current<T>(&self, publish: impl FnOnce() -> T) -> Option<T> {
        if self.cancel.is_cancelled() || self.failed.is_cancelled() || !self.target.pending() {
            return None;
        }
        let ingest = self.ingest.try_lock().ok()?;
        let db = ingest.db();
        // SQLite writer order also covers Accounts and Preferences on separate
        // connections. Never wait here with the Host registry/ghost guards held.
        let _publication = try_write_reservation(db.conn()).ok()?;
        (self.target.current_in(db.conn())
            && (self.eligible)(db)
            && !self.cancel.is_cancelled()
            && !self.failed.is_cancelled()
            && self.target.pending())
        .then(publish)
    }
}

fn try_write_reservation(conn: &Connection) -> rusqlite::Result<Transaction<'_>> {
    let timeout = conn.pragma_query_value(None, "busy_timeout", |row| row.get::<_, u32>(0))?;
    conn.busy_timeout(Duration::ZERO)?;
    let reservation = Transaction::new_unchecked(conn, TransactionBehavior::Immediate);
    conn.busy_timeout(Duration::from_millis(u64::from(timeout)))?;
    reservation
}

impl Core {
    /// Dispatch exactly one download against a current owned live media source.
    /// The caller can veto at publication using additional local policy.
    pub async fn download_observed_media(
        &self,
        target: Arc<AutoDownloadTarget>,
        attachment_id: Option<String>,
        dispatch: AutoDownloadDispatch,
        eligible: impl Fn(&Db) -> bool + Send + Sync + 'static,
    ) -> Result<Value, HostError> {
        if self.storage_failed()
            || !target.pending()
            || !(1..=2 * 1024 * 1024 * 1024).contains(&dispatch.max_bytes)
            || target.download_bound(attachment_id.as_deref(), dispatch.max_bytes)
                != Some(dispatch.max_bytes)
            || !target
                .attempted
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .insert(attachment_id.clone())
        {
            return Err(HostError::ShuttingDown);
        }
        let work = target
            .source
            .storage
            .retain_original_work(dispatch.transfer_permits)
            .map_err(|_| HostError::ShuttingDown)?;
        let params = MediaDownloadParams {
            account_id: target.thread.account_id.clone(),
            chat_id: target.thread.chat_id.clone(),
            message_id: target.message_id.clone(),
            attachment_id,
            what: MediaWhat::Full,
            priority: Some(-1),
            max_bytes: Some(dispatch.max_bytes),
        };
        let plugin = target.owner.plugin_id().to_owned();
        let frame = AutoDownloadFrame {
            target,
            ingest: self.ingest().shared_ingest(),
            cancel: dispatch.cancel.clone(),
            eligible: Box::new(eligible),
            failed: self.managed_proofs().failure_signal(),
            _settlement: dispatch.settlement,
            _work: work,
        };
        self.host()
            .call_auto_download(
                &plugin,
                params,
                dispatch.cancel,
                dispatch.request_id,
                Arc::new(frame),
            )
            .await
    }

    /// Adopt a verified file while its original live media source still matches.
    /// The callback checks App policy and writes the cache index in this same
    /// transaction. The last argument observes the currently bundled writer
    /// under the existing Host guard. An absent result rolls back any writes.
    pub async fn commit_observed_media<T: Send + 'static>(
        &self,
        target: Arc<AutoDownloadTarget>,
        cancel: CancellationToken,
        adopt: impl Fn(&Ingest, &Transaction<'_>, bool) -> Option<T> + Send + 'static,
    ) -> Result<Option<T>, super::RuntimeError> {
        let host = self.host().clone();
        let failed = self.managed_proofs().failure_signal();
        self.ingest()
            .with_ingest(move |ingest| {
                host.with_auto_download_commit(target.owner.plugin_id(), |bundled| {
                    let tx = try_write_reservation(ingest.db().conn()).ok()?;
                    if cancel.is_cancelled() || failed.is_cancelled() || !target.current_in(&tx) {
                        return None;
                    }
                    let result = adopt(ingest, &tx, bundled)?;
                    if cancel.is_cancelled() || failed.is_cancelled() || !target.live() {
                        return None;
                    }
                    tx.commit().ok()?;
                    Some(result)
                })
            })
            .await
    }
}
