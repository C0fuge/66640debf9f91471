//! Navigation and acknowledgement of one original platform unread-attention batch.
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

use ch_db::{HistoryGeneration, MessageRow};
use ch_protocol::{
    Flag,
    dto::{Direction, Message},
    methods::{
        ChatTopicLimitParams, ChatTopicParams, MessageIdsResult, MessagesGetParams,
        OptionalMessageResult,
    },
};
use rusqlite::Connection;
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use super::{AccountStorageObservation, AttentionKind, Core, MarkReadError as Error};
use crate::{
    history::{ChatKey, History, HistoryError, Page},
    host::{HostError, NativeProducer},
    ingest::Ingest,
};

const LIMIT: usize = 200;

impl AttentionKind {
    fn cap(self) -> &'static str {
        match self {
            Self::Mention => "mentions.unread",
            Self::Reaction => "reactions.unread",
        }
    }
    fn list(self) -> &'static str {
        match self {
            Self::Mention => "mentions.list_unread",
            Self::Reaction => "reactions.list_unread",
        }
    }
    fn read(self) -> &'static str {
        match self {
            Self::Mention => "mentions.read",
            Self::Reaction => "reactions.read",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Frontier {
    conversation: HistoryGeneration,
    topic: Option<(i64, i64, bool)>,
    count: i64,
    updated_at: i64,
    last_message_at: Option<i64>,
    forum: bool,
}

#[derive(Clone)]
struct Scope {
    owner: AccountStorageObservation,
    thread: ChatKey,
    kind: AttentionKind,
    connected: CancellationToken,
    producer: NativeProducer,
}

impl Scope {
    fn live(&self) -> bool {
        !self.owner.is_revoked() && !self.connected.is_cancelled() && self.producer.live()
    }

    fn snapshot(&self, conn: &Connection) -> ch_db::Result<Option<Frontier>> {
        if !self.live()
            || self.owner.check(conn).is_err()
            || !ch_db::get_account(conn, &self.thread.account_id)?
                .is_some_and(|row| row.enabled && row.me_user_id == self.owner.owner().me_user_id)
        {
            return Ok(None);
        }
        let Some(chat) =
            ch_db::get_conversation(conn, &self.thread.account_id, &self.thread.chat_id)?
                .filter(|chat| !chat.is_gone)
        else {
            return Ok(None);
        };
        if self.kind == AttentionKind::Mention && chat.kind != "group" {
            return Ok(None);
        }
        let conversation = ch_db::history_generation(conn, chat.id)?;
        let forum = chat.is_forum == Some(true);
        let (topic, count, updated_at, last_message_at) = if let Some(id) =
            self.thread.topic_id.as_deref()
        {
            let Some(topic) = ch_db::get_topic(conn, chat.id, id)?.filter(|topic| !topic.is_gone)
            else {
                return Ok(None);
            };
            let count = match self.kind {
                AttentionKind::Mention => topic.unread_mentions,
                AttentionKind::Reaction => topic.unread_reactions,
            };
            (
                Some((topic.id, topic.created_at, topic.is_general)),
                count,
                topic.updated_at,
                topic.last_message_at,
            )
        } else {
            let count = match self.kind {
                AttentionKind::Mention => chat.unread_mentions,
                AttentionKind::Reaction => chat.unread_reactions,
            };
            (None, count, chat.updated_at, chat.last_message_at)
        };
        Ok(Some(Frontier {
            conversation,
            topic,
            count,
            updated_at,
            last_message_at,
            forum,
        }))
    }

    async fn observe(&self, core: &Core) -> Result<Frontier, Error> {
        let scope = self.clone();
        core.ingest()
            .with_ingest(move |ingest| {
                let read = ingest.db().conn().unchecked_transaction()?;
                scope.snapshot(&read)
            })
            .await
            .map_err(|_| Error::Unavailable)?
            .map_err(|_| Error::Unavailable)?
            .ok_or(Error::Conflict)
    }

    async fn call(
        &self,
        core: &Core,
        method: &str,
        params: impl serde::Serialize,
    ) -> Result<Value, Error> {
        if !self.live() {
            return Err(Error::Conflict);
        }
        let params = serde_json::to_value(params).map_err(|_| Error::Unavailable)?;
        let value = core
            .host()
            .call_raw(
                self.producer.plugin(),
                method,
                params,
                Some(self.connected.clone()),
            )
            .await
            .map_err(host_read_error)?;
        self.live().then_some(value).ok_or(Error::Conflict)
    }

    async fn list(
        &self,
        core: &Core,
        frontier: &Frontier,
        stop: CancellationToken,
    ) -> Result<Vec<String>, Error> {
        let frame = AttentionFrame::new(core, self.clone(), frontier.clone(), stop, None)?;
        let result = core.host().call_unread_attention(frame.clone()).await;
        if !frame.seal() {
            return Err(result
                .err()
                .map(host_read_error)
                .unwrap_or(Error::Unavailable));
        }
        let value = result.map_err(host_read_error)?;
        if !self.live() {
            return Err(Error::Conflict);
        }
        let reply: MessageIdsResult = serde_json::from_value(value).map_err(|_| Error::Conflict)?;
        let ids = reply.message_ids;
        let mut previous = 0;
        if ids.len() > LIMIT
            || !ids.iter().all(|id| {
                let Some(number) = ch_db::canonical_history_id(id) else {
                    return false;
                };
                if number <= previous {
                    return false;
                }
                previous = number;
                true
            })
        {
            return Err(Error::Conflict);
        }
        Ok(ids)
    }
}

fn host_read_error(error: HostError) -> Error {
    match error {
        HostError::Rpc(error)
            if matches!(
                error.code(),
                ch_protocol::ErrorCode::NotSupported | ch_protocol::ErrorCode::MethodNotFound
            ) =>
        {
            Error::Unsupported
        }
        _ => Error::Unavailable,
    }
}

/// A bounded, original unread list. The App attaches displayed targets to this observation.
pub struct UnreadAttention {
    source: Scope,
    frontier: Frontier,
    ids: Vec<String>,
    complete: bool,
}

impl UnreadAttention {
    /// Original strictly oldest-first native message IDs.
    pub fn ids(&self) -> &[String] {
        &self.ids
    }
    /// The bounded response also equals the current original local badge count.
    pub fn complete(&self) -> bool {
        self.complete
    }
    /// Whether the original account connection can still be used.
    pub fn live(&self) -> bool {
        self.source.live()
    }

    fn scoped(&self, current: &Frontier) -> bool {
        current.conversation == self.frontier.conversation
            && current.topic == self.frontier.topic
            && current.forum == self.frontier.forum
    }

    fn valid_row(&self, row: &MessageRow, id: &str) -> bool {
        row.message_id == id
            && row.conversation_id == self.frontier.conversation.conversation_id
            && !row.is_deleted()
            && !row.is_scheduled
            && !matches!(row.delivery.as_deref(), Some("sending" | "failed"))
            && self
                .source
                .thread
                .topic_id
                .as_ref()
                .is_none_or(|topic| row.topic_id.as_ref() == Some(topic))
            && (self.source.kind != AttentionKind::Mention || row.direction == "in")
    }
}

/// Detect an original matching count observation even when its value is unchanged.
pub(crate) struct AttentionCountWatch {
    thread: ChatKey,
    kind: AttentionKind,
    dirty: AtomicBool,
}

impl AttentionCountWatch {
    pub(crate) fn observe(
        &self,
        account: &str,
        chat: &str,
        topic: Option<&str>,
        mentions: bool,
        reactions: bool,
    ) {
        if self.thread.account_id == account
            && self.thread.chat_id == chat
            && self.thread.topic_id.as_deref() == topic
            && match self.kind {
                AttentionKind::Mention => mentions,
                AttentionKind::Reaction => reactions,
            }
        {
            self.dirty.store(true, Ordering::Release);
        }
    }

    fn dirty(&self) -> bool {
        self.dirty.load(Ordering::Acquire)
    }
}

/// The actual open-list or read-all request retains the original connector and writer.
pub(crate) struct AttentionFrame {
    source: Scope,
    frontier: Frontier,
    ingest: Arc<Mutex<Ingest>>,
    sealed: Mutex<bool>,
    stop: CancellationToken,
    published: AtomicBool,
    read_watch: Option<Arc<AttentionCountWatch>>,
    _work: Arc<dyn Send + Sync>,
}

impl AttentionFrame {
    fn new(
        core: &Core,
        source: Scope,
        frontier: Frontier,
        stop: CancellationToken,
        read_watch: Option<Arc<AttentionCountWatch>>,
    ) -> Result<Arc<Self>, Error> {
        let work = source
            .owner
            .retain_original_work(Arc::new(()))
            .map_err(|_| Error::Conflict)?;
        Ok(Arc::new(Self {
            source,
            frontier,
            ingest: core.ingest().shared_ingest(),
            sealed: Mutex::new(false),
            stop,
            published: AtomicBool::new(false),
            read_watch,
            _work: work,
        }))
    }

    pub(crate) fn account(&self) -> &str {
        &self.source.thread.account_id
    }
    pub(crate) fn plugin(&self) -> &str {
        self.source.producer.plugin()
    }
    pub(crate) fn producer(&self) -> &NativeProducer {
        &self.source.producer
    }
    pub(crate) fn is_mark(&self) -> bool {
        self.read_watch.is_some()
    }

    pub(crate) fn method(&self) -> &'static str {
        if self.is_mark() {
            self.source.kind.read()
        } else {
            self.source.kind.list()
        }
    }

    pub(crate) fn params(&self) -> serde_json::Result<Value> {
        let thread = &self.source.thread;
        if self.is_mark() {
            serde_json::to_value(ChatTopicParams {
                account_id: thread.account_id.clone(),
                chat_id: thread.chat_id.clone(),
                topic_id: thread.topic_id.clone(),
            })
        } else {
            serde_json::to_value(ChatTopicLimitParams {
                account_id: thread.account_id.clone(),
                chat_id: thread.chat_id.clone(),
                topic_id: thread.topic_id.clone(),
                limit: LIMIT as u32,
            })
        }
    }

    fn dirty(&self) -> bool {
        self.read_watch.as_ref().is_some_and(|watch| watch.dirty())
    }

    pub(crate) fn with_current<T>(&self, publish: impl FnOnce() -> T) -> Option<T> {
        let sealed = self
            .sealed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if *sealed || self.stop.is_cancelled() {
            return None;
        }
        let ingest = self.ingest.try_lock().ok()?;
        let tx = ingest.db().conn().unchecked_transaction().ok()?;
        let current = self.source.snapshot(&tx).ok().flatten()?;
        let matches = if self.is_mark() {
            !self.dirty() && current == self.frontier
        } else {
            current.conversation == self.frontier.conversation
                && current.topic == self.frontier.topic
                && current.forum == self.frontier.forum
        };
        matches.then(publish)
    }

    pub(crate) fn note_publication(&self) {
        self.published.store(true, Ordering::Release);
    }
    fn seal(&self) -> bool {
        *self
            .sealed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = true;
        self.published.load(Ordering::Acquire)
    }

    fn clear(&self, conn: &Connection) -> ch_db::Result<bool> {
        let tx = conn.unchecked_transaction()?;
        if self.stop.is_cancelled()
            || self.dirty()
            || self.source.snapshot(&tx)?.as_ref() != Some(&self.frontier)
        {
            return Ok(false);
        }
        let column = match self.source.kind {
            AttentionKind::Mention => "unread_mentions",
            AttentionKind::Reaction => "unread_reactions",
        };
        let (table, id) = match self.frontier.topic {
            Some((id, _, _)) => ("topic", id),
            None => ("conversation", self.frontier.conversation.conversation_id),
        };
        let cleared = tx.execute(&format!("UPDATE {table} SET {column}=0 WHERE id=?1"), [id])? == 1;
        if !cleared || self.stop.is_cancelled() || !self.source.live() {
            return Ok(false);
        }
        tx.commit()?;
        Ok(true)
    }
}

impl Core {
    /// Capture the current native account, known history and scoped unread batch.
    pub async fn list_unread_attention(
        &self,
        thread: ChatKey,
        kind: AttentionKind,
    ) -> Result<UnreadAttention, Error> {
        let owner = self
            .accounts()
            .storage_observation_for(&thread.account_id)
            .await
            .map_err(|_| Error::Conflict)?;
        let plugin = &owner.owner().plugin_id;
        if plugin != "telegram" {
            return Err(Error::Unsupported);
        }
        if !self
            .host()
            .plugin_state(plugin)
            .and_then(|state| state.capabilities().cloned())
            .is_some_and(|caps| matches!(caps.get(kind.cap()), Some(Flag::Bool(true))))
        {
            return Err(Error::Unsupported);
        }
        let connected = self
            .host()
            .connected_account_token(plugin, &thread.account_id)
            .ok_or(Error::Unavailable)?;
        let producer = self
            .host()
            .source_producer(plugin, &thread.account_id)
            .await
            .map_err(host_read_error)?;
        if !producer.supports_attention(kind) {
            return Err(Error::Unsupported);
        }
        let source = Scope {
            owner,
            thread,
            kind,
            connected,
            producer,
        };
        let original = source.observe(self).await?;
        let ids = source
            .list(self, &original, CancellationToken::new())
            .await?;
        let frontier = source.observe(self).await?;
        if original.conversation != frontier.conversation
            || original.topic != frontier.topic
            || original.forum != frontier.forum
        {
            return Err(Error::Conflict);
        }
        let complete = original == frontier
            && ids.len() < LIMIT
            && frontier.count == ids.len() as i64
            && (!frontier.forum || frontier.topic.is_some());
        Ok(UnreadAttention {
            source,
            frontier,
            ids,
            complete,
        })
    }

    /// Open an original listed ID. If missing, insert only its exact sparse native observation.
    pub async fn open_unread_attention(
        &self,
        history: &History,
        review: &UnreadAttention,
        id: &str,
        limit: u32,
    ) -> Result<Page, Error> {
        let source = &review.source;
        if !review.ids.iter().any(|message| message == id)
            || !(1..=100).contains(&limit)
            || !review.scoped(&source.observe(self).await?)
        {
            return Err(Error::Conflict);
        }
        let open = || history.open_cached_message_owned(&source.thread, id, limit, &source.owner);
        let page = match open().await {
            Ok(page) => page,
            Err(HistoryError::UnknownMessage(_)) => {
                let value = source
                    .call(
                        self,
                        "messages.get",
                        MessagesGetParams {
                            account_id: source.thread.account_id.clone(),
                            chat_id: source.thread.chat_id.clone(),
                            message_id: id.to_owned(),
                        },
                    )
                    .await?;
                let result: OptionalMessageResult =
                    serde_json::from_value(value).map_err(|_| Error::Conflict)?;
                let mut message = result.message.ok_or(Error::Conflict)?;
                if message.id != id
                    || message.chat_id != source.thread.chat_id
                    || message.is_scheduled == Some(true)
                    || (source.kind == AttentionKind::Mention && message.direction != Direction::In)
                {
                    return Err(Error::Conflict);
                }
                if let Some(topic) = source.thread.topic_id.as_deref() {
                    if message.topic_id.is_none()
                        && topic == "1"
                        && review.frontier.topic.is_some_and(|(_, _, general)| general)
                    {
                        // Only the original exact scoped native list proves this
                        // missing Telegram General header belongs to the topic.
                        message.topic_id = Some(topic.into());
                    }
                    if message.topic_id.as_deref() != Some(topic) {
                        return Err(Error::Conflict);
                    }
                }
                self.cache_attention_target(review, message).await?;
                open().await.map_err(|_| Error::Conflict)?
            }
            Err(_) => return Err(Error::Conflict),
        };
        if page.history_generation() != Some(&review.frontier.conversation)
            || page.target.as_deref() != Some(id)
            || !page.messages().any(|row| review.valid_row(row, id))
            || !review.scoped(&source.observe(self).await?)
        {
            return Err(Error::Conflict);
        }
        Ok(page)
    }

    async fn cache_attention_target(
        &self,
        review: &UnreadAttention,
        message: Message,
    ) -> Result<(), Error> {
        let source = review.source.clone();
        let observed = review.frontier.clone();
        let binding = self
            .accounts()
            .storage_binding_for_observation(&source.owner)
            .await
            .map_err(|_| Error::Conflict)?;
        let applied = self
            .ingest()
            .with_ingest(move |ingest| {
                let _binding = binding;
                ingest.apply_original_attention_target(
                    &source.owner,
                    &source.thread,
                    &observed.conversation,
                    &message,
                    |conn| {
                        source.snapshot(conn).is_ok_and(|state| {
                            state.is_some_and(|current| {
                                current.conversation == observed.conversation
                                    && current.topic == observed.topic
                                    && current.forum == observed.forum
                            })
                        })
                    },
                )
            })
            .await
            .map_err(|_| Error::Unavailable)?
            .map_err(|_| Error::Conflict)?;
        self.bus().publish_local("unreadAttention", applied);
        Ok(())
    }

    /// Acknowledge one nonempty, fully visited original list. The App consumes it once.
    pub async fn mark_unread_attention_read(
        &self,
        review: UnreadAttention,
        stop: CancellationToken,
    ) -> Result<(), Error> {
        if stop.is_cancelled() {
            return Err(Error::Unavailable);
        }
        if !review.complete || review.ids.is_empty() {
            return Err(Error::Conflict);
        }
        if self.host().ghost_mode() {
            return Err(Error::Unsupported);
        }
        let watch = Arc::new(AttentionCountWatch {
            thread: review.source.thread.clone(),
            kind: review.source.kind,
            dirty: AtomicBool::new(false),
        });
        let owner = review.source.clone();
        let original_watch = watch.clone();
        let frontier = self
            .ingest()
            .with_ingest(move |ingest| {
                let tx = ingest.db().conn().unchecked_transaction()?;
                let frontier = owner.snapshot(&tx)?;
                Ok::<_, ch_db::Error>(
                    frontier.filter(|_| ingest.watch_attention_counts(&original_watch)),
                )
            })
            .await
            .map_err(|_| Error::Unavailable)?
            .map_err(|_| Error::Unavailable)?
            .ok_or(Error::Conflict)?;
        if !review.scoped(&frontier)
            || frontier.count != review.ids.len() as i64
            || review.source.list(self, &frontier, stop.clone()).await? != review.ids
            || watch.dirty()
            || review.source.observe(self).await? != frontier
            || stop.is_cancelled()
        {
            return Err(Error::Conflict);
        }
        let frame = AttentionFrame::new(self, review.source, frontier, stop, Some(watch))?;
        let result = self.host().call_unread_attention(frame.clone()).await;
        let exposed = frame.seal();
        if !exposed {
            return Err(result
                .err()
                .map(host_read_error)
                .unwrap_or(Error::Unavailable));
        }
        if !result.is_ok_and(|reply| reply.as_object().is_some_and(serde_json::Map::is_empty)) {
            return Err(Error::OutcomeUnknown);
        }
        let cleared = self
            .ingest()
            .with_ingest(move |ingest| frame.clear(ingest.db().conn()))
            .await
            .map_err(|_| Error::OutcomeUnknown)?
            .map_err(|_| Error::OutcomeUnknown)?;
        cleared.then_some(()).ok_or(Error::Conflict)
    }
}
