//! Single-use direct comments from the exact initial channel replies observation.
use super::*;
use ch_protocol::{
    Flag,
    dto::{Entity, EntityType},
    methods::{CommentReview, MessageResult, MessagesSendParams},
};
use tokio::sync::OwnedMutexGuard;

#[derive(Clone)]
pub(super) struct Scope {
    original: Original,
    source: HistorySource,
    connected: CancellationToken,
    cached_discussion: Option<String>,
    expires: Instant,
}

#[derive(Clone)]
pub(super) struct Proof {
    pub(super) original: Original,
    pub(super) expires: Instant,
    scope: Scope,
    target: CommentReview,
}

pub(in crate::pinned) struct Job {
    proof: Proof,
    caller: CancellationToken,
    text: String,
    entities: Option<Vec<Entity>>,
    _guard: OwnedMutexGuard<()>,
}

fn chat_id(value: &str) -> bool {
    ch_protocol::clear_history::canonical_chat_id(value)
        && value.parse::<i64>().is_ok_and(|n| n < -1_000_000_000_000)
}

fn post_link(db: &Db, source: &HistorySource) -> Result<Option<String>> {
    source.check(db)?;
    if ch_db::history_generation(db.conn(), source.identity.conversation)? != source.generation {
        return Err(Failure::Conflict);
    }
    let post = ch_db::get_message_by_id(db.conn(), source.identity.row)?
        .filter(|row| row.action.is_none() && row.topic_id.is_none())
        .ok_or(Failure::Conflict)?;
    Ok(post.replies_chat_id)
}

impl Scope {
    fn check(&self, db: &Db, service: &Service) -> Result<()> {
        self.original.current(&service.core, &service.stop)?;
        let owner = self.original.owner.owner();
        if !ch_db::get_account(db.conn(), &owner.account_id)?.is_some_and(|row| {
            row.enabled
                && row.plugin_id == owner.plugin_id
                && row.created_at == owner.created_at
                && row.me_user_id == owner.me_user_id
        }) {
            return Err(Failure::Conflict);
        }
        if self.connected.is_cancelled()
            || self.expires <= Instant::now()
            || post_link(db, &self.source)? != self.cached_discussion
        {
            return Err(Failure::Conflict);
        }
        Ok(())
    }

    pub(super) fn review(
        self,
        db: &Db,
        service: &Service,
        thread_chat_id: String,
        root: Option<String>,
    ) -> Option<Proof> {
        self.check(db, service).ok()?;
        let root_message_id = root.filter(|id| ch_db::canonical_history_id(id).is_some())?;
        if !chat_id(&thread_chat_id)
            || thread_chat_id == self.source.thread.chat_id
            || self
                .cached_discussion
                .as_ref()
                .is_some_and(|id| id != &thread_chat_id)
        {
            return None;
        }
        Some(Proof {
            original: self.original.clone(),
            expires: self.expires,
            scope: self,
            target: CommentReview {
                thread_chat_id,
                root_message_id,
            },
        })
    }
}

impl Service {
    pub(super) async fn comment_source(
        self: &Arc<Self>,
        original: &Original,
        source: &HistorySource,
        life: Arc<Life>,
    ) -> Result<Option<Scope>> {
        let owner = original.owner.owner();
        if owner.plugin_id != "telegram"
            || source.identity.parent.2 != "channel"
            || source.thread.topic_id.is_some()
            || !chat_id(&source.thread.chat_id)
            || ch_db::canonical_history_id(&source.selection.message_id).is_none()
            || !matches!(original.caps.get("comments.send"), Some(Flag::Bool(true)))
        {
            return Ok(None);
        }
        let Some(connected) = self
            .core
            .host()
            .connected_account_token(&owner.plugin_id, &owner.account_id)
        else {
            return Ok(None);
        };
        let binding = self
            .core
            .accounts()
            .storage_binding_for_observation(&original.owner)
            .await?;
        let original_source = source.clone();
        let link = self
            .read("comment_read_capture", life, binding, move |db| {
                post_link(db, &original_source)
            })
            .await;
        let Ok(cached_discussion) = link else {
            return Ok(None);
        };
        if cached_discussion.as_deref().is_some_and(|id| !chat_id(id)) {
            return Ok(None);
        }
        Ok(Some(Scope {
            original: original.clone(),
            source: source.clone(),
            connected,
            cached_discussion,
            expires: Instant::now() + TTL,
        }))
    }

    pub(super) async fn comment_list(
        self: &Arc<Self>,
        scope: &Scope,
        params: RepliesListParams,
    ) -> Result<RepliesListResult> {
        let known = scope.clone();
        let service = self.clone();
        let value = self
            .core
            .review_channel_comments(
                &scope.original.owner.owner().plugin_id,
                params,
                scope.connected.child_token(),
                move |db| known.check(db, &service).is_ok(),
            )
            .await
            .map_err(|error| Failure::from(&error))?;
        scope.original.current(&self.core, &self.stop)?;
        serde_json::from_value(value).map_err(|_| Failure::Internal)
    }

    #[allow(clippy::too_many_arguments)] // Typed intent and its already-owned caller and action guards.
    pub(crate) async fn send_channel_comment(
        self: &Arc<Self>,
        thread: Thread,
        selection: crate::replies::Selection,
        context: String,
        text: String,
        entities: Vec<Span>,
        caller: CancellationToken,
        guard: OwnedMutexGuard<()>,
    ) -> Result<Value> {
        if !thread_valid(&thread)
            || thread.topic_id.is_some()
            || !selection.bounded()
            || context.len() != 32
            || !context
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            || text.trim().is_empty()
            || text.chars().count() > 4096
            || entities.len() > 256
        {
            return Err(Failure::Invalid);
        }
        let entities = entities.into_iter().map(Entity::from).collect::<Vec<_>>();
        crate::bridge::validate_spans(&text, &entities)?;
        if entities.iter().any(|entity| {
            !matches!(
                entity.kind,
                EntityType::Bold
                    | EntityType::Italic
                    | EntityType::Underline
                    | EntityType::Strike
                    | EntityType::Code
                    | EntityType::Spoiler
            ) || entity.url.is_some()
                || entity.user_id.is_some()
                || entity.language.is_some()
                || entity.custom_emoji_id.is_some()
                || entity.collapsed.is_some()
        }) {
            return Err(Failure::Invalid);
        }
        let owner = self
            .replies
            .replies
            .resolve(&thread.account_id, &selection)?;
        self.admit_with(|| {
            if caller.is_cancelled() {
                return Err(Failure::Unavailable);
            }
            let mut controls = lock(&self.bot_reads);
            controls.prune();
            let Some(Entry::Comment(proof)) = controls.entries.get(&context) else {
                return Err(Failure::Conflict);
            };
            if proof.original.owner != owner
                || proof.scope.source.thread != thread
                || proof.scope.source.selection != selection
            {
                return Err(Failure::Conflict);
            }
            proof.original.current(&self.core, &self.stop)?;
            if proof.scope.connected.is_cancelled()
                || (!entities.is_empty() && !proof.original.caps.has("send.entities"))
            {
                return Err(Failure::Unsupported);
            }
            let Some(Entry::Comment(proof)) = controls.entries.remove(&context) else {
                return Err(Failure::Conflict);
            };
            Ok(super::super::super::Job::ChannelComment(Box::new(Job {
                proof: *proof,
                caller,
                text,
                entities: (!entities.is_empty()).then_some(entities),
                _guard: guard,
            })))
        })
        .await
    }

    pub(in crate::pinned) async fn channel_comment_work(
        self: &Arc<Self>,
        job: Job,
        life: Arc<Life>,
    ) -> Result<Value> {
        let _life = life.clone();
        let Job {
            proof,
            caller,
            text,
            entities,
            _guard,
        } = job;
        let Scope {
            original, source, ..
        } = &proof.scope;
        let remote = Thread {
            account_id: source.thread.account_id.clone(),
            chat_id: proof.target.thread_chat_id.clone(),
            topic_id: None,
        };
        let params = MessagesSendParams {
            account_id: source.thread.account_id.clone(),
            chat_id: source.thread.chat_id.clone(),
            comment_to: Some(source.selection.message_id.clone()),
            comment_review: Some(proof.target.clone()),
            text,
            entities,
            ..Default::default()
        };
        let initial = proof.scope.clone();
        let service = self.clone();
        let known_caller = caller.clone();
        let (reply, exposed) = self
            .core
            .send_reviewed_channel_comment(
                &original.owner.owner().plugin_id,
                params,
                proof.scope.connected.child_token(),
                move |db| !known_caller.is_cancelled() && initial.check(db, &service).is_ok(),
            )
            .await;
        if !exposed {
            return Err(reply
                .err()
                .map(|error| Failure::from(&error))
                .unwrap_or(Failure::Unavailable));
        }
        let value = reply.map_err(|_| Failure::OutcomeUnknown)?;
        let result: MessageResult =
            serde_json::from_value(value).map_err(|_| Failure::OutcomeUnknown)?;
        validate_messages(std::slice::from_ref(&result.message))
            .map_err(|_| Failure::OutcomeUnknown)?;
        let mut item = previews(&remote, vec![result.message])
            .map_err(|_| Failure::OutcomeUnknown)?
            .pop()
            .ok_or(Failure::OutcomeUnknown)?;
        item.as_object_mut()
            .ok_or(Failure::OutcomeUnknown)?
            .remove("cachedContext");
        let value = bounded(
            json!({"source":source.thread,"sourceMessageId":source.selection.message_id,
            "threadChatId":remote.chat_id,"item":item}),
        )
        .map_err(|_| Failure::OutcomeUnknown)?;
        let binding = self
            .core
            .accounts()
            .storage_binding_for_observation(&original.owner)
            .await
            .map_err(|_| Failure::OutcomeUnknown)?;
        let service = self.clone();
        self.read("comment_receipt", life, binding, move |db| {
            proof.scope.check(db, &service)
        })
        .await
        .map_err(|_| Failure::OutcomeUnknown)?;
        Ok(value)
    }
}

#[cfg(test)]
#[path = "channel_comments_tests.rs"]
mod tests;
