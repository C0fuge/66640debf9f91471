//! First-write guard for reviewed forward and direct-comment requests.
use std::collections::BTreeSet;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

use ch_db::Db;
use ch_protocol::{
    Timestamp,
    common::is_valid_id,
    dto::{Delivery, Direction, Entity, EntityType, Message},
    methods::{
        MessageResult, MessagesForwardParams, MessagesGetParams, MessagesSendParams,
        OptionalMessageResult, RepliesListParams, RepliesListResult,
    },
};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use super::Core;
use crate::{clear_history::SendLease, host::HostError, ingest::Ingest};

type Check = dyn Fn(&Db) -> bool + Send + Sync;

pub(crate) struct ForwardPublication {
    ingest: Arc<Mutex<Ingest>>,
    current: Box<Check>,
    sealed: Mutex<bool>,
    published: AtomicBool,
    purpose: Purpose,
}

enum Purpose {
    Forward {
        chat: String,
        message: String,
    },
    CommentReview,
    Comment {
        discussion: String,
        // The actual ordinary record retains this publication through writer
        // flush and native settlement or drain, independently of the waiter.
        _discussion_lease: SendLease,
        root: String,
        text: String,
        entities: Option<Vec<Entity>>,
    },
    ServicePin {
        chat: String,
        topic: Option<String>,
        message: String,
        not_after: Timestamp,
    },
}

impl ForwardPublication {
    pub(crate) fn with_current<T>(&self, write: impl FnOnce() -> T) -> Option<T> {
        let sealed = self
            .sealed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if *sealed {
            return None;
        }
        let ingest = self.ingest.try_lock().ok()?;
        let db = ingest.db();
        let _snapshot = db.conn().unchecked_transaction().ok()?;
        (self.current)(db).then(write)
    }

    pub(crate) fn accepts(&self, message: &Message) -> bool {
        let Purpose::Forward {
            chat,
            message: source,
        } = &self.purpose
        else {
            return false;
        };
        message.direction == Direction::Out
            && message.topic_id.is_none()
            && is_valid_id(&message.id)
            && !message.id.starts_with("local:")
            && message.is_scheduled != Some(true)
            && (&message.chat_id != chat || &message.id != source)
    }

    pub(crate) fn requires_raw_reply(&self) -> bool {
        !matches!(&self.purpose, Purpose::Forward { .. })
    }

    pub(crate) fn is_service_pin(&self) -> bool {
        matches!(&self.purpose, Purpose::ServicePin { .. })
    }

    pub(crate) fn confirms_raw_reply(&self, raw: &[u8]) -> bool {
        if self.is_service_pin() && raw.len() > 128 * 1024 {
            return false;
        }
        // Called only after original raw duplicate-sensitive validation.
        let Ok(value) = serde_json::from_slice::<Value>(raw) else {
            return false;
        };
        let Some(fields) = value.as_object() else {
            return false;
        };
        match &self.purpose {
            Purpose::Forward { .. } => false,
            Purpose::ServicePin {
                chat,
                topic,
                message,
                not_after,
            } => {
                if !fields.is_empty() && (fields.len() != 1 || !fields.contains_key("message")) {
                    return false;
                }
                if fields
                    .get("message")
                    .and_then(Value::as_object)
                    .is_some_and(|fields| {
                        fields.contains_key("message_id") || fields.contains_key("account_id")
                    })
                {
                    return false;
                }
                serde_json::from_value::<OptionalMessageResult>(value).is_ok_and(|result| {
                    result.message.is_none_or(|item| {
                        &item.chat_id == chat
                            && &item.topic_id == topic
                            && &item.id == message
                            && item.sent_at <= *not_after
                            && item.is_scheduled != Some(true)
                            && item.action.is_none()
                            && matches!(item.direction, Direction::In | Direction::Out)
                            && !matches!(item.delivery, Some(Delivery::Sending | Delivery::Failed))
                    })
                })
            }
            Purpose::CommentReview => {
                fields.keys().all(|field| {
                    matches!(
                        field.as_str(),
                        "messages" | "thread_chat_id" | "thread_root_message_id" | "next_cursor"
                    )
                }) && std::str::from_utf8(raw).is_ok_and(|raw| {
                    ch_protocol::comments::validate_replies_list_result(raw).is_ok()
                }) && serde_json::from_value::<RepliesListResult>(value).is_ok()
            }
            Purpose::Comment {
                discussion,
                root,
                text,
                entities,
                ..
            } => {
                if fields.len() != 1 {
                    return false;
                }
                serde_json::from_value::<MessageResult>(value).is_ok_and(|result| {
                    let msg = result.message;
                    msg.direction == Direction::Out
                        && &msg.chat_id == discussion
                        && msg.topic_id.is_none()
                        && ch_db::canonical_history_id(&msg.id).is_some()
                        && &msg.id != root
                        && msg.text.as_deref() == Some(text.as_str())
                        && msg.is_scheduled != Some(true)
                        && msg.media.is_none()
                        && msg.action.is_none()
                        && msg.forward_from.is_none()
                        && msg.grouped_id.is_none()
                        && msg.poll.is_none()
                        && msg.location.is_none()
                        && msg.contact_card.is_none()
                        && msg.dice.is_none()
                        && msg.silent != Some(true)
                        && msg.effect_id.is_none()
                        && msg.buttons.is_none()
                        && msg.via_bot_id.is_none()
                        && msg.ttl_seconds.is_none()
                        && msg.edited != Some(true)
                        && msg.edited_at.is_none()
                        && !matches!(msg.delivery, Some(Delivery::Sending | Delivery::Failed))
                        && msg.reply_to.is_some_and(|reply| {
                            &reply.message_id == root
                                && reply.chat_id.as_ref() == Some(discussion)
                                && reply.quote_text.is_none()
                                && reply.quote_offset.is_none()
                                && reply.quote_entities.is_none()
                        })
                        && comment_entities_match(
                            text,
                            entities.as_deref().unwrap_or_default(),
                            msg.entities.as_deref().unwrap_or_default(),
                        )
                })
            }
        }
    }

    pub(crate) fn note_publication(&self) {
        self.published.store(true, Ordering::Release);
    }

    fn new(ingest: Arc<Mutex<Ingest>>, current: Box<Check>, purpose: Purpose) -> Arc<Self> {
        Arc::new(Self {
            ingest,
            current,
            sealed: Mutex::new(false),
            published: AtomicBool::new(false),
            purpose,
        })
    }

    #[cfg(test)]
    pub(crate) fn service_pin_for_host_test(
        core: &Core,
        chat: &str,
        message: &str,
        not_after: Timestamp,
    ) -> Arc<Self> {
        Self::new(
            core.ingest().shared_ingest(),
            Box::new(|_| true),
            Purpose::ServicePin {
                chat: chat.into(),
                topic: None,
                message: message.into(),
                not_after,
            },
        )
    }
}

fn comment_entities_match(text: &str, required: &[Entity], returned: &[Entity]) -> bool {
    if returned.len() > 1024 || required.len() > returned.len() {
        return false;
    }
    let mut boundaries = vec![0u64];
    let mut units = 0;
    for ch in text.chars() {
        units += ch.len_utf16() as u64;
        boundaries.push(units);
    }
    let mut remaining = required.iter().collect::<Vec<_>>();
    let mut detected = BTreeSet::new();
    for span in returned {
        let Some(end) = span.offset.checked_add(span.length) else {
            return false;
        };
        if span.length == 0
            || boundaries.binary_search(&span.offset).is_err()
            || boundaries.binary_search(&end).is_err()
        {
            return false;
        }
        if let Some(index) = remaining.iter().position(|requested| *requested == span) {
            remaining.swap_remove(index);
        } else if required.contains(span)
            || !matches!(
                span.kind,
                EntityType::Url
                    | EntityType::Mention
                    | EntityType::Hashtag
                    | EntityType::Cashtag
                    | EntityType::BotCommand
                    | EntityType::Email
                    | EntityType::Phone
                    | EntityType::BankCard
            )
            || span.url.is_some()
            || span.user_id.is_some()
            || span.language.is_some()
            || span.custom_emoji_id.is_some()
            || span.collapsed.is_some()
            || !detected.insert((&span.kind, span.offset, span.length))
        {
            return false;
        }
    }
    remaining.is_empty()
}

impl Core {
    /// Read one exact original service-pin target using the raw correlated
    /// reply and the original source check at the first positive write.
    pub async fn read_reviewed_service_pin(
        &self,
        plugin: &str,
        params: MessagesGetParams,
        topic: Option<String>,
        not_after: Timestamp,
        cancel: CancellationToken,
        current: impl Fn(&Db) -> bool + Send + Sync + 'static,
    ) -> Result<Option<Message>, HostError> {
        if plugin != "telegram"
            || !ch_protocol::clear_history::canonical_chat_id(&params.chat_id)
            || ch_db::canonical_history_id(&params.message_id).is_none()
            || topic
                .as_deref()
                .is_some_and(|id| ch_db::canonical_history_id(id).is_none())
        {
            return Err(HostError::InvalidMethod(
                "messages.get".into(),
                "requires an exact original pin target",
            ));
        }
        let purpose = Purpose::ServicePin {
            chat: params.chat_id.clone(),
            topic,
            message: params.message_id.clone(),
            not_after,
        };
        let (response, published) = self
            .call_reviewed_frame(plugin, "messages.get", params, cancel, current, purpose)
            .await;
        let response = response?;
        if !published {
            return Err(HostError::ShuttingDown);
        }
        Ok(serde_json::from_value::<OptionalMessageResult>(response)?.message)
    }

    /// Send through the ordinary guarded writer, conditionally on the exact
    /// cached inputs still being current when the first bytes are written.
    /// The second return value records whether those bytes were exposed.
    pub async fn forward_reviewed_message(
        &self,
        plugin: &str,
        params: MessagesForwardParams,
        cancel: CancellationToken,
        current: impl Fn(&Db) -> bool + Send + Sync + 'static,
    ) -> (Result<Value, HostError>, bool) {
        let [message] = params.message_ids.as_slice() else {
            return (
                Err(HostError::InvalidMethod(
                    "messages.forward".into(),
                    "requires one reviewed message",
                )),
                false,
            );
        };
        let purpose = Purpose::Forward {
            chat: params.from_chat_id.clone(),
            message: message.clone(),
        };
        self.call_reviewed_frame(plugin, "messages.forward", params, cancel, current, purpose)
            .await
    }

    /// Check the exact original first comments list before it can mint a write review.
    pub async fn review_channel_comments(
        &self,
        plugin: &str,
        params: RepliesListParams,
        cancel: CancellationToken,
        current: impl Fn(&Db) -> bool + Send + Sync + 'static,
    ) -> Result<Value, HostError> {
        self.call_reviewed_frame(
            plugin,
            "replies.list",
            params,
            cancel,
            current,
            Purpose::CommentReview,
        )
        .await
        .0
    }

    /// Send only the reviewed channel post and exact linked discussion/root.
    /// The boolean indicates whether the original request reached byte zero.
    pub async fn send_reviewed_channel_comment(
        &self,
        plugin: &str,
        params: MessagesSendParams,
        cancel: CancellationToken,
        current: impl Fn(&Db) -> bool + Send + Sync + 'static,
    ) -> (Result<Value, HostError>, bool) {
        let Some(review) = params.comment_review.as_ref().filter(|review| {
            plugin == "telegram"
                && ch_protocol::clear_history::canonical_chat_id(&params.chat_id)
                && ch_protocol::clear_history::canonical_chat_id(&review.thread_chat_id)
                && review.thread_chat_id != params.chat_id
                && ch_db::canonical_history_id(&review.root_message_id).is_some()
                && params
                    .comment_to
                    .as_deref()
                    .and_then(ch_db::canonical_history_id)
                    .is_some()
                && params.reply_to.is_none()
                && params.topic_id.is_none()
                && params.silent.is_none()
                && params.schedule_at.is_none()
                && params.client_id.is_none()
                && params.no_webpage.is_none()
                && params.effect_id.is_none()
        }) else {
            return (
                Err(HostError::InvalidMethod(
                    "messages.send".into(),
                    "requires one reviewed channel comment",
                )),
                false,
            );
        };
        let discussion_lease = match self
            .host()
            .reviewed_comment_target_lease(&params.account_id, &review.thread_chat_id)
        {
            Ok(lease) => lease,
            Err(error) => return (Err(error), false),
        };
        let purpose = Purpose::Comment {
            discussion: review.thread_chat_id.clone(),
            _discussion_lease: discussion_lease,
            root: review.root_message_id.clone(),
            text: params.text.clone(),
            entities: params.entities.clone(),
        };
        self.call_reviewed_frame(plugin, "messages.send", params, cancel, current, purpose)
            .await
    }

    async fn call_reviewed_frame(
        &self,
        plugin: &str,
        method: &'static str,
        params: impl serde::Serialize,
        cancel: CancellationToken,
        current: impl Fn(&Db) -> bool + Send + Sync + 'static,
        purpose: Purpose,
    ) -> (Result<Value, HostError>, bool) {
        let publication =
            ForwardPublication::new(self.ingest().shared_ingest(), Box::new(current), purpose);
        let result = self
            .host()
            .call_reviewed_frame(plugin, method, params, cancel, publication.clone())
            .await;
        // A terminal result racing a positive write must report exposure, while
        // a timed-out frame still in the queue can never write afterward.
        let mut sealed = publication
            .sealed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *sealed = true;
        (result, publication.published.load(Ordering::Acquire))
    }
}
