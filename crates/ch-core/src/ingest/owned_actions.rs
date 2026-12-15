//! Canonical effects of one already-confirmed ordinary action, fenced by its original rows.
use super::{Applied, Change, Ingest, IngestError, Result, merge};
use crate::runtime::{AccountStorageBinding, AccountStorageObservation};
use ch_db::{ConversationRow, MessageRow, TopicRow, ts_to_millis};
use ch_protocol::{common::is_valid_id, dto::{Direction, Entity, MediaKind, Message}};
use rusqlite::Connection;
use std::collections::BTreeSet;
use tokio_util::sync::CancellationToken;

/// Original metadata captured in one genuine original-owner App snapshot.
#[derive(Clone)]
pub struct MessageActionTarget {
    /// Exact non-gone parent conversation incarnation and kind.
    pub chat: ConversationRow,
    /// Exact optional topic incarnation; closed topics remain actionable.
    pub topic: Option<TopicRow>,
    /// One to one hundred unique selected original message incarnations.
    pub messages: Vec<MessageRow>,
}

impl MessageActionTarget {
    /// A specific outgoing text message or a captionable media message.
    pub fn editable(row: &MessageRow, caption: bool) -> bool {
        row.direction == "out" && row.action.is_none() && row.poll.is_none()
            && row.location.is_none() && row.contact_card.is_none() && row.dice.is_none()
            && row.deleted_at.is_none() && !row.is_scheduled
            && if caption {
                row.media.as_ref().is_some_and(|media| matches!(
                    media.kind, MediaKind::Photo | MediaKind::Video | MediaKind::Gif
                    | MediaKind::Music | MediaKind::Document | MediaKind::Voice
                ))
            } else {
                row.text.is_some() && row.media.is_none()
            }
    }

    /// Cache path changes do not replace the message attachment.
    pub fn same_attachment(original: &MessageRow, current: &MessageRow) -> bool {
        original.grouped_id == current.grouped_id && merge::media_content_eq(&original.media, &current.media)
    }
}

/// The one confirmed native effect; the target itself supplies all selected IDs.
pub enum MessageActionEffect<'a> {
    /// Actual observed ordinary edit, never synthesized from the requested text.
    Edited(&'a Message),
    /// Hard-delete all selected originals, including retained remote tombstones.
    Deleted,
    /// Change only the one selected original message's confirmed pin flag.
    Pinned(bool),
}

fn refused() -> IngestError {
    ch_db::Error::Invalid("original message action target changed".into()).into()
}

#[derive(PartialEq)]
struct Affected {
    text: Option<String>, entities: Option<Vec<Entity>>, edited: bool, edited_at: Option<i64>,
}
impl Affected {
    fn from(row: &MessageRow) -> Self {
        Self {text:row.text.clone(), entities:row.entities.clone(), edited:row.edited, edited_at:row.edited_at}
    }
    fn confirmed(original: &MessageRow, observed: &Message) -> Self {
        Self {
            text:observed.text.clone().or_else(||original.text.clone()),
            entities:observed.entities.clone().or_else(||original.entities.clone()),
            edited:observed.edited.unwrap_or(original.edited),
            edited_at:observed.edited_at.map(ts_to_millis).or(original.edited_at),
        }
    }
}

fn eligible(row: &MessageRow, effect: &MessageActionEffect<'_>) -> bool {
    !matches!(row.delivery.as_deref(),Some("sending"|"failed"))
        && match effect {
            MessageActionEffect::Edited(_) => MessageActionTarget::editable(row, row.media.is_some()),
            MessageActionEffect::Pinned(_) => row.deleted_at.is_none(),
            MessageActionEffect::Deleted => true,
        }
}

pub(super) fn same_message(original: &MessageRow, current: &MessageRow) -> bool {
    original.id==current.id && original.created_at==current.created_at
        && original.conversation_id==current.conversation_id && original.message_id==current.message_id
        && original.topic_id==current.topic_id && original.direction==current.direction
        && original.sent_at==current.sent_at
        && original.sender_id.as_ref().is_none_or(|sender|current.sender_id.as_ref()==Some(sender))
}

pub(super) fn authority(conn: &Connection, owner: &AccountStorageObservation, binding: &AccountStorageBinding,
    stop: &CancellationToken, target: &MessageActionTarget) -> Result<()> {
    if stop.is_cancelled() || binding.is_revoked() || binding.observation()!=*owner {return Err(refused());}
    owner.check(conn).map_err(|error|match error {
        crate::runtime::RuntimeError::Db(error)=>IngestError::Db(error),
        _=>refused(),
    })?;
    let account=ch_db::get_account(conn,&owner.owner().account_id)?.ok_or_else(refused)?;
    if !account.enabled || target.chat.account_id!=account.account_id {return Err(refused());}
    let chat=ch_db::get_conversation(conn,&account.account_id,&target.chat.chat_id)?.ok_or_else(refused)?;
    if chat.is_gone || chat.id!=target.chat.id || chat.created_at!=target.chat.created_at || chat.kind!=target.chat.kind {return Err(refused());}
    if let Some(original)=&target.topic {
        let topic=ch_db::get_topic(conn,chat.id,&original.topic_id)?.ok_or_else(refused)?;
        if topic.is_gone || topic.id!=original.id || topic.created_at!=original.created_at
            || topic.conversation_id!=chat.id || original.conversation_id!=chat.id {return Err(refused());}
    }
    Ok(())
}

fn validate(target: &MessageActionTarget, effect: &MessageActionEffect<'_>) -> Result<()> {
    if target.chat.is_gone || !is_valid_id(&target.chat.chat_id)
        || target.topic.as_ref().is_some_and(|topic|topic.is_gone || !is_valid_id(&topic.topic_id))
        || target.messages.is_empty() || target.messages.len()>100
        || !matches!(effect,MessageActionEffect::Deleted) && target.messages.len()!=1 {return Err(refused());}
    let mut ids=BTreeSet::new();
    for row in &target.messages {
        if !is_valid_id(&row.message_id) || row.message_id.starts_with("local:") || !ids.insert(&row.message_id)
            || row.conversation_id!=target.chat.id || row.topic_id.as_deref()!=target.topic.as_ref().map(|topic|topic.topic_id.as_str())
            || !matches!(row.direction.as_str(),"in"|"out") || !eligible(row,effect) {return Err(refused());}
    }
    if let MessageActionEffect::Edited(observed)=effect {
        let row=&target.messages[0];
        if observed.id!=row.message_id || observed.chat_id!=target.chat.chat_id || observed.topic_id!=row.topic_id
            || observed.direction.as_str()!=row.direction || ts_to_millis(observed.sent_at)!=row.sent_at
            || row.sender_id.as_ref().zip(observed.sender_id.as_ref()).is_some_and(|(a,b)|a!=b)
            || !matches!(observed.direction,Direction::Out) {return Err(refused());}
        if let Some(media) = &row.media
            && (observed.media.as_ref().map(|m| &m.kind) != Some(&media.kind)
                || observed.grouped_id != row.grouped_id || observed.text.is_none()
                || observed.entities.is_none())
        {
            return Err(refused());
        }
    }
    Ok(())
}

fn rows(conn: &Connection, target: &MessageActionTarget, effect: &MessageActionEffect<'_>,
    post: bool) -> Result<()> {
    for original in &target.messages {
        let current=ch_db::get_message(conn,target.chat.id,&original.message_id)?;
        if matches!(effect,MessageActionEffect::Deleted) {
            if post {
                if current.is_some() {return Err(refused());}
            } else if current.as_ref().is_some_and(|row|!same_message(original,row) || !eligible(row,effect)) {return Err(refused());}
            continue;
        }
        let current=current.ok_or_else(refused)?;
        if !same_message(original,&current) || !eligible(&current,effect) {return Err(refused());}
        match effect {
            MessageActionEffect::Edited(observed)=> {
                if current.sender_id.as_ref().zip(observed.sender_id.as_ref()).is_some_and(|(a,b)|a!=b)
                    || !MessageActionTarget::same_attachment(original, &current)
                {
                    return Err(refused());
                }
                let actual=Affected::from(&current);let confirmed=Affected::confirmed(original,observed);
                if actual!=confirmed && (post || actual!=Affected::from(original)) {return Err(refused());}
                if merge::is_stale_edit(&current,observed) && actual!=confirmed {return Err(refused());}
            },
            MessageActionEffect::Pinned(pinned)=>if current.is_pinned!=Some(*pinned)
                && (post || current.is_pinned!=original.is_pinned) {return Err(refused());},
            MessageActionEffect::Deleted=>unreachable!(),
        }
    }
    Ok(())
}

impl Ingest {
    /// Adopt exactly one confirmed forwarded message for the original account and destination.
    pub fn apply_confirmed_forward_owned(
        &self,
        owner: &AccountStorageObservation,
        binding: &AccountStorageBinding,
        message: &Message,
        check_destination: impl Fn(&Connection) -> Result<()>,
    ) -> Result<Applied> {
        if !is_valid_id(&message.id) || message.id.starts_with("local:") || !is_valid_id(&message.chat_id)
            || message.direction != Direction::Out || message.topic_id.is_some() || message.is_scheduled == Some(true)
        {
            return Err(refused());
        }
        let identity = owner.owner();
        let tx = self.db.transaction()?;
        let check = || -> Result<()> {
            if binding.is_revoked() || binding.observation() != *owner {
                return Err(refused());
            }
            owner.check(&tx).map_err(|error| match error {
                crate::runtime::RuntimeError::Db(error) => IngestError::Db(error),
                _ => refused(),
            })?;
            if !ch_db::get_account(&tx, &identity.account_id)?.is_some_and(|row| row.enabled) {
                return Err(refused());
            }
            check_destination(&tx)
        };
        check()?;
        let chat = ch_db::get_conversation(&tx, &identity.account_id, &message.chat_id)?
            .filter(|chat| !chat.is_gone).ok_or_else(refused)?;
        if ch_db::history_message_suppressed(&tx, chat.id, &message.id, false)? {
            return Err(refused());
        }
        if ch_db::get_message(&tx, chat.id, &message.id)?.is_some_and(|row| row.is_deleted() || row.is_scheduled
            || row.topic_id.is_some() || row.direction != "out" || row.sent_at != ts_to_millis(message.sent_at))
        {
            return Err(refused());
        }
        let mut applied = Applied::new(&identity.account_id, "local.message_forward");
        self.upsert_messages(&tx, &identity.plugin_id, &identity.account_id,
            std::slice::from_ref(message), ch_db::now_millis(), &mut applied)?;
        check()?;
        tx.commit()?;
        Ok(applied)
    }

    /// Apply one confirmed ordinary action in one actual writer transaction.
    /// The caller retains this original binding and its job/directory/thread guards
    /// through completion. `check` fences original run/capabilities/storage before
    /// effects and immediately before commit; any refusal rolls back all effects.
    pub fn apply_message_action_owned(&self, owner: &AccountStorageObservation,
        binding: &AccountStorageBinding, stop: &CancellationToken, target: &MessageActionTarget,
        effect: MessageActionEffect<'_>, check: impl Fn(&Connection)->Result<()>) -> Result<Applied> {
        validate(target,&effect)?;
        if matches!(&effect, MessageActionEffect::Edited(_))
            && target.messages[0].media.is_some() && owner.owner().plugin_id != "telegram"
        {
            return Err(refused());
        }
        let tx=self.db.transaction()?;let now=ch_db::now_millis();
        let mut applied=Applied::new(&owner.owner().account_id,"local.message_action");
        authority(&tx,owner,binding,stop,target)?;check(&tx)?;
        authority(&tx,owner,binding,stop,target)?;rows(&tx,target,&effect,false)?;
        match &effect {
            MessageActionEffect::Edited(observed)=> {
                // Reuse canonical merge/version/preview behavior, with no unrelated
                // fields from the possibly older full native snapshot.
                let narrow=Message {id:observed.id.clone(),chat_id:observed.chat_id.clone(),
                    direction:observed.direction.clone(),sent_at:observed.sent_at,
                    topic_id:target.messages[0].topic_id.clone(),text:observed.text.clone(),
                    entities:observed.entities.clone(),edited:observed.edited,edited_at:observed.edited_at,
                    sender_id:None,sender_name:None,sender_title:None,media:None,reply_to:None,
                    forward_from:None,grouped_id:None,reactions:None,reactors:None,poll:None,
                    location:None,contact_card:None,dice:None,link_preview:None,buttons:None,
                    views:None,replies_count:None,replies_chat_id:None,effect_id:None,action:None,
                    mentioned:None,delivery:None,read_by:None,is_scheduled:None,is_pinned:None,
                    silent:None,ttl_seconds:None,via_bot_id:None,ext:None};
                self.upsert_messages(&tx,&owner.owner().plugin_id,&owner.owner().account_id,&[narrow],now,&mut applied)?;
            },
            MessageActionEffect::Deleted=> {
                let ids=target.messages.iter().map(|row|row.message_id.clone()).collect::<Vec<_>>();
                self.delete_messages(&tx,&owner.owner().account_id,Some(&target.chat.chat_id),&ids,"me",false,now,&mut applied)?;
            },
            MessageActionEffect::Pinned(pinned)=> {
                let row=ch_db::get_message(&tx,target.chat.id,&target.messages[0].message_id)?.ok_or_else(refused)?;
                if row.is_pinned!=Some(*pinned) {
                    ch_db::set_message_pinned(&tx,row.id,*pinned,now)?;
                    applied.push(Change::MessagesUpserted {chat_id:target.chat.chat_id.clone(),created:vec![],updated:vec![row.message_id]});
                }
            },
        }
        authority(&tx,owner,binding,stop,target)?;rows(&tx,target,&effect,true)?;check(&tx)?;
        authority(&tx,owner,binding,stop,target)?;rows(&tx,target,&effect,true)?;
        tx.commit()?;Ok(applied)
    }
}

#[cfg(test)]
#[path="owned_actions_tests.rs"]
mod tests;
