//! Forward one History selection to one or more originally reviewed conversations.
use super::*;
use crate::replies::Selection;
use crate::wire::ForwardSource;
use ch_core::host::HostError;
use ch_db::rusqlite::Connection;
use ch_protocol::{
    capabilities::Flag,
    dto::{Direction, Message},
    methods::{MessagesForwardParams, MessagesForwardResult},
};
use contacts_controls::bot_reads::HistorySource;
use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

const MAX_RECIPIENTS: usize = 100;
const MAX_CONTEXTS: usize = 64;
const CONTEXTS_PER_ACCOUNT: usize = 4;
const LIFETIME: Duration = Duration::from_secs(180);

#[derive(Clone)]
struct Original {
    owner: AccountStorageObservation,
    connected: CancellationToken,
    caps: Arc<Capabilities>,
}

impl Original {
    fn can_drop_author(&self) -> bool {
        cfg!(target_os = "linux")
            && matches!(self.caps.get("forward.drop_author"), Some(Flag::Bool(true)))
    }

    fn current(&self, service: &Service) -> Result<()> {
        if service.core.storage_failed() {
            return Err(Failure::StorageUnavailable);
        }
        if self.owner.is_revoked() || self.connected.is_cancelled() || service.stop.is_cancelled() {
            return Err(Failure::Unavailable);
        }
        let plugin = &self.owner.owner().plugin_id;
        let caps = service
            .core
            .host()
            .plugin_state(plugin)
            .and_then(|state| state.capabilities().cloned())
            .ok_or(Failure::Unavailable)?;
        if !Arc::ptr_eq(&self.caps, &caps) {
            return Err(Failure::Conflict);
        }
        if !caps.has("forward") {
            return Err(Failure::Unsupported);
        }
        Ok(())
    }
}

#[derive(PartialEq, Eq)]
struct Recipient {
    row_id: i64,
    created_at: i64,
    kind: String,
    title: String,
    peer: Option<String>,
}

impl Recipient {
    fn from_row(row: ConversationRow) -> Option<(String, Self)> {
        if row.is_gone
            || row.is_forum == Some(true)
            || row.can_post == Some(false)
            || row.is_restricted == Some(true)
            || !is_valid_id(&row.chat_id)
            || row.chat_id.starts_with("local:")
            || !(matches!(row.kind.as_str(), "dm" | "group")
                || row.kind == "channel" && row.can_post == Some(true))
        {
            return None;
        }
        let title = row
            .title
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| row.chat_id.clone());
        if title.len() > 1024 {
            return None;
        }
        Some((
            row.chat_id,
            Self {
                row_id: row.id,
                created_at: row.created_at,
                kind: row.kind,
                title,
                peer: row.peer_user_id,
            },
        ))
    }

    fn check(&self, conn: &Connection, account: &str, chat: &str) -> Result<()> {
        let current = ch_db::get_conversation(conn, account, chat)?
            .and_then(Self::from_row)
            .ok_or(Failure::Missing)?;
        if &current.1 == self {
            Ok(())
        } else {
            Err(Failure::Conflict)
        }
    }
}

struct Review {
    original: Original,
    thread: Thread,
    sources: Vec<ReviewedSource>,
    recipients: BTreeMap<String, ReviewedRecipient>,
    expires: Instant,
}

struct ReviewedSource {
    message: Selection,
    source: HistorySource,
    generation: ch_db::HistoryGeneration,
}

impl ReviewedSource {
    fn capture(db: &Db, input: ForwardSource, exact_topic: bool) -> Result<Self> {
        let ForwardSource { thread, selection } = input;
        let target = Target::capture(db, &thread)?;
        let source = HistorySource::capture(db, &thread, &selection)?;
        eligible(
            db.conn(),
            target.chat.id,
            &selection,
            exact_topic.then_some(&thread),
        )?;
        Ok(Self {
            message: selection,
            source,
            generation: target.generation,
        })
    }
}

#[derive(Clone)]
struct ReviewedRecipient {
    fingerprint: Arc<Recipient>,
    generation: ch_db::HistoryGeneration,
}

#[derive(Clone)]
struct ForwardTarget {
    chat_id: String,
    recipient: ReviewedRecipient,
}

#[cfg(target_os = "linux")]
#[path = "message_forward_batch.rs"]
mod batch;
#[cfg(all(test, target_os = "linux"))]
#[path = "message_forward_tests.rs"]
mod tests;

#[derive(Default)]
pub(super) struct Reviews(BTreeMap<String, Review>);

impl Reviews {
    pub(super) fn clear(&mut self) {
        self.0.clear();
    }

    fn prune(&mut self) {
        let now = Instant::now();
        self.0.retain(|_, review| {
            review.expires > now
                && !review.original.owner.is_revoked()
                && !review.original.connected.is_cancelled()
        });
    }

    fn issue(&mut self, review: Review) -> Result<String> {
        self.prune();
        // Independent clients and repeated dialog effects can resolve in a
        // different order. A newer read need not revoke another usable review.
        let same_account = self
            .0
            .iter()
            .filter(|(_, current)| current.thread.account_id == review.thread.account_id);
        if same_account.clone().count() >= CONTEXTS_PER_ACCOUNT
            && let Some(oldest) = same_account
                .min_by_key(|(_, current)| current.expires)
                .map(|(key, _)| key.clone())
        {
            self.0.remove(&oldest);
        }
        if self.0.len() >= MAX_CONTEXTS {
            return Err(Failure::Conflict);
        }
        let mut bytes = [0u8; 16];
        getrandom::fill(&mut bytes).map_err(|_| Failure::Internal)?;
        let token = bytes
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        if self.0.contains_key(&token) {
            return Err(Failure::Conflict);
        }
        self.0.insert(token.clone(), review);
        Ok(token)
    }
}

#[cfg(target_os = "linux")]
pub(super) struct Batch {
    thread: Thread,
    context: String,
    destinations: Vec<String>,
    drop_author: bool,
    message_count: Option<u8>,
    caller: CancellationToken,
}

pub(super) enum Job {
    Review {
        owner: Box<AccountStorageObservation>,
        first: ForwardSource,
        additional_sources: Vec<ForwardSource>,
        query: String,
    },
    Send {
        thread: Thread,
        context: String,
        destination: String,
    },
    #[cfg(target_os = "linux")]
    Batch(Batch),
}

fn eligible(
    conn: &Connection,
    conversation: i64,
    selection: &Selection,
    exact_thread: Option<&Thread>,
) -> Result<()> {
    let row =
        ch_db::get_message(conn, conversation, &selection.message_id)?.ok_or(Failure::Missing)?;
    if exact_thread.is_some_and(|thread| row.topic_id != thread.topic_id) {
        return Err(Failure::Conflict);
    }
    if row.action.is_some() || row.ttl_seconds.is_some_and(|seconds| seconds > 0) {
        return Err(Failure::Unsupported);
    }
    Ok(())
}

fn recipients(db: &Db, account: &str, query: &str) -> Result<Vec<(String, Recipient)>> {
    let term = query.trim().to_lowercase();
    Ok(ch_db::list_conversations(db.conn(), account, None)?
        .into_iter()
        .filter_map(Recipient::from_row)
        .filter(|(id, row)| {
            term.is_empty()
                || row.title.to_lowercase().contains(&term)
                || id.to_lowercase().contains(&term)
        })
        .take(MAX_RECIPIENTS + 1)
        .collect())
}

impl Service {
    pub(crate) async fn review_message_forward(
        self: &Arc<Self>,
        thread: Thread,
        selection: Selection,
        query: String,
        additional_sources: Vec<ForwardSource>,
    ) -> Result<Value> {
        self.admit_sign_out_sibling(&thread.account_id);
        if !selection.bounded()
            || query.len() > 256
            || !is_valid_id(&thread.account_id)
            || !is_valid_id(&thread.chat_id)
            || thread
                .topic_id
                .as_deref()
                .is_some_and(|id| !is_valid_id(id))
        {
            return Err(Failure::Invalid);
        }
        if !cfg!(target_os = "linux") && !additional_sources.is_empty() {
            return Err(Failure::Unsupported);
        }
        let mut message_ids = BTreeSet::from([selection.message_id.as_str()]);
        if additional_sources.iter().any(|source| {
            source.thread.account_id != thread.account_id
                || source.thread.chat_id != thread.chat_id
                || source
                    .thread
                    .topic_id
                    .as_deref()
                    .is_some_and(|id| !is_valid_id(id))
                || !source.selection.bounded()
                || !message_ids.insert(source.selection.message_id.as_str())
        }) {
            return Err(Failure::Invalid);
        }
        let owner = self
            .replies
            .replies
            .resolve(&thread.account_id, &selection)?;
        self.admit(super::Job::Forward(Box::new(Job::Review {
            owner: Box::new(owner),
            first: ForwardSource { thread, selection },
            additional_sources,
            query,
        })))
        .await
    }

    pub(crate) async fn forward_message(
        self: &Arc<Self>,
        thread: Thread,
        context: String,
        destination: String,
    ) -> Result<Value> {
        self.admit_sign_out_sibling(&thread.account_id);
        if context.len() != 32
            || !context.bytes().all(|byte| byte.is_ascii_hexdigit())
            || !is_valid_id(&destination)
        {
            return Err(Failure::Invalid);
        }
        self.admit(super::Job::Forward(Box::new(Job::Send {
            thread,
            context,
            destination,
        })))
        .await
    }

    #[cfg(not(target_os = "linux"))]
    pub(crate) async fn forward_to_chats(
        &self,
        thread: Thread,
        _context: String,
        _destinations: Vec<String>,
        _drop_author: bool,
        _message_count: Option<u8>,
        _caller: CancellationToken,
    ) -> Result<Value> {
        self.admit_sign_out_sibling(&thread.account_id);
        Err(Failure::Unsupported)
    }

    pub(super) async fn forward_work(self: &Arc<Self>, job: Job, life: Arc<Life>) -> Result<Value> {
        match job {
            Job::Review {
                owner,
                first,
                additional_sources,
                query,
            } => {
                self.forward_review(*owner, first, additional_sources, query, life)
                    .await
            }
            Job::Send {
                thread,
                context,
                destination,
            } => {
                let entered = AtomicBool::new(false);
                match AssertUnwindSafe(self.forward_once(
                    thread,
                    context,
                    destination,
                    life,
                    &entered,
                ))
                .catch_unwind()
                .await
                {
                    Ok(result) => result,
                    Err(_) if entered.load(Ordering::SeqCst) => Err(Failure::OutcomeUnknown),
                    Err(_) => Err(Failure::Internal),
                }
            }
            #[cfg(target_os = "linux")]
            Job::Batch(batch) => {
                let entered = AtomicBool::new(false);
                match AssertUnwindSafe(self.forward_batch(batch, life, &entered))
                    .catch_unwind()
                    .await
                {
                    Ok(result) => result,
                    Err(_) if entered.load(Ordering::SeqCst) => Err(Failure::OutcomeUnknown),
                    Err(_) => Err(Failure::Internal),
                }
            }
        }
    }

    async fn forward_review(
        self: &Arc<Self>,
        owner: AccountStorageObservation,
        first: ForwardSource,
        additional_sources: Vec<ForwardSource>,
        query: String,
        life: Arc<Life>,
    ) -> Result<Value> {
        let thread = first.thread.clone();
        let plugin = &owner.owner().plugin_id;
        let host = self.core.host();
        let connected = host
            .connected_account_token(plugin, &thread.account_id)
            .ok_or(Failure::Unavailable)?;
        let caps = host
            .plugin_state(plugin)
            .and_then(|state| state.capabilities().cloned())
            .ok_or(Failure::Unavailable)?;
        let original = Original {
            owner,
            connected,
            caps,
        };
        original.current(self)?;
        let binding = self
            .core
            .accounts()
            .storage_binding_for_observation(&original.owner)
            .await?;
        let service = self.clone();
        self.read("forward_review", life, binding, move |db| {
            original.current(&service)?;
            let multi = !additional_sources.is_empty();
            let message = first.selection.message_id.clone();
            let sources = std::iter::once(first)
                .chain(additional_sources)
                .map(|input| {
                    if multi
                        && service.replies.replies.resolve(&thread.account_id, &input.selection)?
                            != original.owner
                    {
                        return Err(Failure::Conflict);
                    }
                    ReviewedSource::capture(db, input, multi)
                })
                .collect::<Result<Vec<_>>>()?;
            let message_ids = multi.then(|| {
                sources
                    .iter()
                    .map(|source| source.message.message_id.clone())
                    .collect::<Vec<_>>()
            });
            let mut rows = recipients(db, &thread.account_id, &query)?;
            let more = rows.len() > MAX_RECIPIENTS;
            rows.truncate(MAX_RECIPIENTS);
            let items = rows.iter().map(|(chat, row)| json!({"chatId":chat,"title":row.title,"kind":row.kind})).collect::<Vec<_>>();
            let recipients = rows.into_iter().map(|(chat, row)| {
                let generation = ch_db::history_generation(db.conn(), row.row_id)?;
                Ok::<_, Failure>((chat, ReviewedRecipient { fingerprint: Arc::new(row), generation }))
            }).collect::<Result<BTreeMap<_, _>>>()?;
            let account = thread.account_id.clone();
            original.current(&service)?;
            let can_drop_author = original.can_drop_author();
            let context = if recipients.is_empty() { None } else {
                Some(service.forward_reviews.lock().unwrap_or_else(|error| error.into_inner()).issue(Review {
                    original, thread, sources,
                    recipients, expires:Instant::now() + LIFETIME,
                })?)
            };
            let mut response = json!({"accountId":account,"messageId":message,"recipients":items,"context":context,"more":more});
            if can_drop_author {
                response["canDropAuthor"] = json!(true);
            }
            if let Some(message_ids) = message_ids {
                response["messageIds"] = json!(message_ids);
            }
            Ok(response)
        }).await
    }

    async fn forward_once(
        self: &Arc<Self>,
        thread: Thread,
        context: String,
        destination: String,
        life: Arc<Life>,
        entered: &AtomicBool,
    ) -> Result<Value> {
        let (review, recipient) = {
            let mut reviews = self
                .forward_reviews
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            reviews.prune();
            let review = reviews.0.get(&context).ok_or(Failure::Conflict)?;
            if review.thread != thread
                || review.sources.len() != 1
                || !review.recipients.contains_key(&destination)
            {
                return Err(Failure::Invalid);
            }
            let mut review = reviews.0.remove(&context).ok_or(Failure::Conflict)?;
            let recipient = review
                .recipients
                .remove(&destination)
                .ok_or(Failure::Conflict)?;
            (review, recipient.fingerprint)
        };
        let Review {
            original,
            mut sources,
            expires,
            ..
        } = review;
        let ReviewedSource {
            message,
            source,
            generation,
        } = sources.pop().ok_or(Failure::Conflict)?;
        original.current(self)?;
        let binding = self
            .core
            .accounts()
            .storage_binding_for_observation(&original.owner)
            .await?;
        let expected = original.clone();
        let target = recipient.clone();
        let chat = destination.clone();
        let selected = message.clone();
        let account = thread.account_id.clone();
        let service = self.clone();
        let destination_generation = self
            .read("forward_preflight", life.clone(), binding, move |db| {
                expected.current(&service)?;
                source.check(db)?;
                ch_db::check_history_generation(db.conn(), &generation)?;
                eligible(db.conn(), generation.conversation_id, &selected, None)?;
                target.check(db.conn(), &account, &chat)?;
                expected.current(&service)?;
                Ok(ch_db::history_generation(db.conn(), target.row_id)?)
            })
            .await?;
        original.current(self)?;
        if expires <= Instant::now()
            || self.replies.replies.resolve(&thread.account_id, &message)? != original.owner
        {
            return Err(Failure::Conflict);
        }
        let params = serde_json::to_value(MessagesForwardParams {
            account_id: thread.account_id.clone(),
            from_chat_id: thread.chat_id.clone(),
            to_chat_id: destination.clone(),
            message_ids: vec![message.message_id.clone()],
            ..Default::default()
        })
        .map_err(|_| Failure::Invalid)?;
        entered.store(true, Ordering::SeqCst);
        let raw = {
            let cancel = original.connected.child_token();
            let call = self.core.host().call_raw(
                &original.owner.owner().plugin_id,
                "messages.forward",
                params,
                Some(cancel.clone()),
            );
            tokio::pin!(call);
            tokio::select! { biased;
                _ = self.stop.cancelled() => { cancel.cancel(); call.as_mut().await },
                result = call.as_mut() => result,
            }
        }
        .map_err(classify)?;
        let target = ForwardTarget {
            chat_id: destination,
            recipient: ReviewedRecipient { fingerprint: recipient, generation: destination_generation },
        };
        let forwarded = acknowledged_forward(&thread, &message, &target, raw)?;
        self.finish_forward(original, target, life, forwarded).await?;
        Ok(Value::Null)
    }

    async fn finish_forward(
        self: &Arc<Self>,
        original: Original,
        target: ForwardTarget,
        life: Arc<Life>,
        forwarded: Message,
    ) -> Result<()> {
        let ForwardTarget { chat_id: destination, recipient } = target;
        original
            .current(self)
            .map_err(|_| Failure::OutcomeUnknown)?;
        let binding = self
            .core
            .accounts()
            .storage_binding_for_observation(&original.owner)
            .await
            .map_err(|_| Failure::OutcomeUnknown)?;
        let account = original.owner.owner().account_id.clone();
        let target = destination.clone();
        let service = self.clone();
        self.core
            .ingest()
            .with_ingest(move |ingest| {
                let _life = life;
                let applied = ingest
                    .apply_confirmed_forward_owned(&original.owner, &binding, &forwarded, |conn| {
                        original
                            .current(&service)
                            .and_then(|()| recipient.fingerprint.check(conn, &account, &target))
                            .map_err(|_| {
                                ch_db::Error::Invalid("original forward destination changed".into())
                            })?;
                        ch_db::check_history_generation(conn, &recipient.generation)?;
                        Ok(())
                    })
                    .map_err(|_| Failure::OutcomeUnknown)?;
                service.core.bus().publish_local("forward-message", applied);
                Ok::<_, Failure>(())
            })
            .await
            .map_err(|_| Failure::OutcomeUnknown)??;
        Ok(())
    }
}

fn acknowledged_forward(
    thread: &Thread,
    message: &Selection,
    target: &ForwardTarget,
    raw: Value,
) -> Result<Message> {
    let result: MessagesForwardResult =
        serde_json::from_value(raw).map_err(|_| Failure::OutcomeUnknown)?;
    let [forwarded]: [Message; 1] = result
        .messages
        .try_into()
        .map_err(|_| Failure::OutcomeUnknown)?;
    if forwarded.chat_id != target.chat_id
        || forwarded.topic_id.is_some()
        || forwarded.direction != Direction::Out
        || !is_valid_id(&forwarded.id)
        || forwarded.id.starts_with("local:")
        || forwarded.is_scheduled == Some(true)
        || thread.chat_id == target.chat_id && message.message_id == forwarded.id
    {
        return Err(Failure::OutcomeUnknown);
    }
    Ok(forwarded)
}

fn classify(error: HostError) -> Failure {
    if ordinary_actions::definite(&error) {
        Failure::from(&error)
    } else {
        Failure::OutcomeUnknown
    }
}
