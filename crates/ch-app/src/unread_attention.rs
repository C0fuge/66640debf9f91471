//! Bounded UI review and exact displayed-target receipts for unread attention.
use super::{Job as ServiceJob, Life, Service};
use crate::wire::{Failure, Result, Thread};
use ch_core::{
    history::ChatKey,
    runtime::{AttentionKind, MarkReadError, UnreadAttention},
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::OwnedMutexGuard;

const MAX_REVIEWS: usize = 64;
const TTL: Duration = Duration::from_secs(300);

type Key = (ChatKey, AttentionKind);

struct Entry {
    id: String,
    review: Arc<UnreadAttention>,
    visited: HashSet<String>,
    expires: Instant,
}

#[derive(Default)]
pub(super) struct Reviews(HashMap<Key, Entry>);

impl Reviews {
    pub(super) fn invalidate_history(&mut self, account: &str, chat: &str) {
        self.0
            .retain(|(thread, _), _| thread.account_id != account || thread.chat_id != chat);
    }

    fn prune(&mut self) {
        let now = Instant::now();
        self.0
            .retain(|_, entry| entry.expires > now && entry.review.live());
    }
}

pub(crate) enum Action {
    List,
    Open {
        review_id: String,
        message_id: String,
        limit: u32,
    },
    Mark {
        review_id: String,
        message_ids: Vec<String>,
    },
}

pub(super) struct Job {
    key: Key,
    action: Action,
    _action: OwnedMutexGuard<()>,
}

fn error(e: MarkReadError) -> Failure {
    match e {
        MarkReadError::Conflict => Failure::Conflict,
        MarkReadError::Unsupported => Failure::Unsupported,
        MarkReadError::Unavailable => Failure::Unavailable,
        MarkReadError::OutcomeUnknown => Failure::OutcomeUnknown,
    }
}

fn valid_review_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn issue_review_id() -> Result<String> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).map_err(|_| Failure::Internal)?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn valid_id(id: &str) -> bool {
    ch_db::canonical_history_id(id).is_some()
}

impl Service {
    pub(crate) async fn unread_attention(
        self: &Arc<Self>,
        thread: Thread,
        kind: AttentionKind,
        action: Action,
        guard: OwnedMutexGuard<()>,
    ) -> Result<Value> {
        use ch_protocol::common::is_valid_id;
        if !is_valid_id(&thread.account_id)
            || !is_valid_id(&thread.chat_id)
            || thread.topic_id.as_deref().is_some_and(|id| !valid_id(id))
            || match &action {
                Action::Open {
                    review_id,
                    message_id,
                    limit,
                } => {
                    !valid_review_id(review_id)
                        || !valid_id(message_id)
                        || !(1..=100).contains(limit)
                }
                Action::Mark {
                    review_id,
                    message_ids,
                } => {
                    !valid_review_id(review_id)
                        || message_ids.is_empty()
                        || message_ids.len() > 200
                        || message_ids.iter().any(|id| !valid_id(id))
                        || message_ids.iter().collect::<HashSet<_>>().len() != message_ids.len()
                }
                Action::List => false,
            }
        {
            return Err(Failure::Invalid);
        }
        self.admit(ServiceJob::UnreadAttention(Box::new(Job {
            key: (thread.chat_key(), kind),
            action,
            _action: guard,
        })))
        .await
    }

    pub(super) async fn unread_attention_work(&self, job: Job, life: Arc<Life>) -> Result<Value> {
        let Job {
            key,
            action,
            _action,
        } = job;
        if self.stop.is_cancelled() {
            return Err(Failure::Unavailable);
        }
        let ready = || {
            let mut reviews = self
                .attention_reviews
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            reviews.prune();
            reviews
        };
        match action {
            Action::List => {
                {
                    let mut reviews = ready();
                    reviews.0.remove(&key);
                    if reviews.0.len() >= MAX_REVIEWS {
                        return Err(Failure::Conflict);
                    }
                }
                let review = self
                    .core
                    .list_unread_attention(key.0.clone(), key.1)
                    .await
                    .map_err(error)?;
                let id = issue_review_id()?;
                let result =
                    json!({"reviewId":id,"messageIds":review.ids(),"complete":review.complete()});
                let mut reviews = ready();
                if self.stop.is_cancelled() || !review.live() || reviews.0.len() >= MAX_REVIEWS {
                    return Err(Failure::Unavailable);
                }
                if !review.ids().is_empty() {
                    reviews.0.insert(
                        key,
                        Entry {
                            id,
                            review: Arc::new(review),
                            visited: HashSet::new(),
                            expires: Instant::now() + TTL,
                        },
                    );
                }
                Ok(result)
            }
            Action::Open {
                review_id,
                message_id,
                limit,
            } => {
                let review = ready()
                    .0
                    .get(&key)
                    .filter(|entry| entry.id == review_id)
                    .map(|entry| entry.review.clone())
                    .ok_or(Failure::Conflict)?;
                let page = self
                    .core
                    .open_unread_attention(&self.history, &review, &message_id, limit)
                    .await
                    .map_err(error)?;
                let owner = page.owner_observation().cloned().ok_or(Failure::Conflict)?;
                let generation = page
                    .history_generation()
                    .cloned()
                    .ok_or(Failure::Conflict)?;
                let row = page
                    .messages()
                    .find(|row| row.message_id == message_id)
                    .cloned()
                    .ok_or(Failure::Conflict)?;
                let binding = self
                    .core
                    .accounts()
                    .storage_binding_for_observation(&owner)
                    .await?;
                let lease = self.history.projection_lease(&owner).await?;
                let original = generation.clone();
                let mut value = self
                    .read(
                        "unread_attention_projection",
                        life.clone(),
                        binding,
                        move |db| {
                            lease.check_generation(db.conn(), &original)?;
                            if ch_db::get_message_by_id(db.conn(), row.id)?.as_ref() != Some(&row) {
                                return Err(Failure::Conflict);
                            }
                            crate::reactions::project_cached_history(db, page)
                        },
                    )
                    .await?;
                self.validate_history_projection(&owner, vec![generation], life)
                    .await?;
                let registered = self
                    .replies
                    .replies
                    .register(owner.clone())
                    .ok_or(Failure::Unavailable)?;
                value["ownerContext"] =
                    serde_json::to_value(registered).map_err(|_| Failure::Internal)?;
                let mut reviews = ready();
                let entry = reviews
                    .0
                    .get_mut(&key)
                    .filter(|entry| entry.id == review_id && Arc::ptr_eq(&entry.review, &review))
                    .ok_or(Failure::Conflict)?;
                if self.stop.is_cancelled() || !review.live() {
                    return Err(Failure::Unavailable);
                }
                entry.visited.insert(message_id);
                Ok(value)
            }
            Action::Mark {
                review_id,
                message_ids,
            } => {
                let original = {
                    let mut reviews = ready();
                    let entry = reviews
                        .0
                        .get(&key)
                        .filter(|entry| entry.id == review_id)
                        .ok_or(Failure::Conflict)?;
                    if !entry.review.complete()
                        || entry.review.ids() != message_ids.as_slice()
                        || !message_ids.iter().all(|id| entry.visited.contains(id))
                    {
                        return Err(Failure::Conflict);
                    }
                    reviews.0.remove(&key).ok_or(Failure::Conflict)?.review
                };
                let original = Arc::try_unwrap(original).map_err(|_| Failure::Conflict)?;
                let result = self
                    .core
                    .mark_unread_attention_read(original, self.stop.clone())
                    .await
                    .map_err(error);
                if result.is_ok()
                    || matches!(result, Err(Failure::OutcomeUnknown | Failure::Conflict))
                {
                    crate::events::notify(&self.changes, &key.0.account_id);
                }
                if result.is_ok() && key.0.topic_id.is_some() {
                    let _ = self.changes.send(crate::Invalidation::Topics {
                        account_id: key.0.account_id,
                        chat_id: key.0.chat_id,
                    });
                }
                result.map(|()| Value::Null)
            }
        }
    }
}

#[cfg(test)]
#[path = "unread_attention_tests.rs"]
mod tests;
