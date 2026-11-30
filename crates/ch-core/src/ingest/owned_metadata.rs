//! Only the observed poll or reaction metadata of an original owned message.
use super::{Applied, Change, Ingest, IngestError, MessageActionTarget, Result};
use super::owned_actions::{authority, same_message};
use crate::runtime::{AccountStorageBinding, AccountStorageObservation};
use ch_db::{MessageRow, ReactionRow, reaction_key_text};
use ch_protocol::{common::is_valid_id, dto::{Poll, Reaction, ReactionKey}};
use rusqlite::Connection;
use std::collections::BTreeMap;
use tokio_util::sync::CancellationToken;

const REACTIONS:usize=128;

/// One genuinely captured original row and its optional same-snapshot reactions.
#[derive(Clone)]
pub struct MessageMetadataTarget {
    /// Exactly one original message, parent and optional topic incarnation.
    pub message:MessageActionTarget,
    /// `None` for polls; `Some` of at most128 actual rows for reaction effects.
    pub reactions:Option<Vec<ReactionRow>>,
}
/// The full actual observation of only the metadata being changed.
pub enum MessageMetadataEffect<'a> {
    /// A genuinely reported full poll, with no requested vote/solution synthesis.
    Poll(&'a Poll),
    /// A genuinely reported complete reaction set, including paid read metadata.
    Reactions(&'a [Reaction]),
}
/// Committed notifications and the actual guarded post-effect canonical snapshot.
pub struct MessageMetadataApplied {
    /// Publish only after the writer transaction successfully commits.
    pub applied:Applied,
    /// Actual current row, preserving all unrelated metadata and content.
    pub message:MessageRow,
    /// `Some` of actual stored reaction rows only for a reaction effect.
    pub reactions:Option<Vec<ReactionRow>>,
}
fn refused()->IngestError {ch_db::Error::Invalid("original message metadata target changed".into()).into()}
fn key_valid(key:&ReactionKey)->bool {
    match key {
        ReactionKey::Emoji {emoji}=>!emoji.is_empty() && emoji.len()<=128,
        ReactionKey::CustomEmoji {custom_emoji_id}=>is_valid_id(custom_emoji_id),
        ReactionKey::Paid {paid:true}=>true,
        _=>false,
    }
}
// Counts deliberately preserve the existing SQL representation. A negative cache
// count does not prove a native unsigned value and must not be converted to one.
type Set=BTreeMap<String,(ReactionKey,i64,bool,Option<i64>)>;
fn stored(rows:&[ReactionRow],id:i64)->Result<Set> {
    if rows.len()>REACTIONS {return Err(refused());}
    let mut set=Set::new();
    for row in rows {
        if row.message_id!=id || !key_valid(&row.key_json) || row.key!=reaction_key_text(&row.key_json)
            || set.insert(row.key.clone(),(row.key_json.clone(),row.count,row.mine,row.my_count)).is_some() {return Err(refused());}
    }
    Ok(set)
}
fn observed(rows:&[Reaction])->Result<Set> {
    if rows.len()>REACTIONS {return Err(refused());}
    let mut set=Set::new();
    for row in rows {
        if !key_valid(&row.key) || set.insert(reaction_key_text(&row.key),(row.key.clone(),row.count as i64,row.mine,row.my_count.map(|v|v as i64))).is_some() {return Err(refused());}
    }
    Ok(set)
}
fn current(conn:&Connection,target:&MessageMetadataTarget)->Result<MessageRow> {
    let original=&target.message.messages[0];
    let row=ch_db::get_message(conn,target.message.chat.id,&original.message_id)?.ok_or_else(refused)?;
    if !same_message(original,&row) || row.deleted_at.is_some() || row.is_scheduled
        || matches!(row.delivery.as_deref(),Some("sending"|"failed")) {return Err(refused());}
    Ok(row)
}
fn bounded(conn:&Connection,id:i64)->Result<Vec<ReactionRow>> {
    let rows=ch_db::list_reactions_bounded(conn,id,REACTIONS as u32+1)?;
    if rows.len()>REACTIONS {return Err(refused());}Ok(rows)
}
fn validate(target:&MessageMetadataTarget,effect:&MessageMetadataEffect<'_>)->Result<()> {
    let t=&target.message;
    if t.messages.len()!=1 || t.chat.is_gone || !is_valid_id(&t.chat.chat_id)
        || t.topic.as_ref().is_some_and(|topic|topic.is_gone || !is_valid_id(&topic.topic_id)) {return Err(refused());}
    let row=&t.messages[0];
    if !is_valid_id(&row.message_id) || row.message_id.starts_with("local:") || row.conversation_id!=t.chat.id
        || row.topic_id.as_deref()!=t.topic.as_ref().map(|topic|topic.topic_id.as_str())
        || !matches!(row.direction.as_str(),"in"|"out") || row.deleted_at.is_some() || row.is_scheduled
        || matches!(row.delivery.as_deref(),Some("sending"|"failed")) {return Err(refused());}
    match effect {
        MessageMetadataEffect::Poll(_) if target.reactions.is_none() && row.poll.is_some()=>Ok(()),
        MessageMetadataEffect::Reactions(values)=> {
            stored(target.reactions.as_ref().ok_or_else(refused)?,row.id)?;observed(values)?;Ok(())
        },
        _=>Err(refused()),
    }
}
fn affected(conn:&Connection,target:&MessageMetadataTarget,effect:&MessageMetadataEffect<'_>,post:bool)->Result<(MessageRow,Option<Vec<ReactionRow>>)> {
    let row=current(conn,target)?;
    match effect {
        MessageMetadataEffect::Poll(poll)=> {
            let original=&target.message.messages[0].poll;
            for known in [original.as_ref().and_then(|p|p.id.as_ref()),row.poll.as_ref().and_then(|p|p.id.as_ref())].into_iter().flatten() {
                if poll.id.as_ref()!=Some(known) {return Err(refused());}
            }
            if row.poll.as_ref()!=Some(*poll) && (post || &row.poll!=original) {return Err(refused());}
            Ok((row,None))
        },
        MessageMetadataEffect::Reactions(values)=> {
            let rows=bounded(conn,row.id)?;let actual=stored(&rows,row.id)?;let confirmed=observed(values)?;
            if actual!=confirmed && (post || actual!=stored(target.reactions.as_ref().ok_or_else(refused)?,row.id)?) {return Err(refused());}
            Ok((row,Some(rows)))
        },
    }
}
impl Ingest {
    /// Commit only actual observed poll/reaction metadata in one original writer.
    /// The caller owns the genuine binding and actual worker guards throughout.
    /// `check` fences the original run/capabilities/storage before effects and
    /// immediately before commit; any refusal rolls back the entire transaction.
    pub fn apply_message_metadata_owned(&self,owner:&AccountStorageObservation,binding:&AccountStorageBinding,
        stop:&CancellationToken,target:&MessageMetadataTarget,effect:MessageMetadataEffect<'_>,
        check:impl Fn(&Connection)->Result<()>)->Result<MessageMetadataApplied> {
        validate(target,&effect)?;let tx=self.db.transaction()?;
        let mut applied=Applied::new(&owner.owner().account_id,"local.message_metadata");
        authority(&tx,owner,binding,stop,&target.message)?;check(&tx)?;
        authority(&tx,owner,binding,stop,&target.message)?;
        let (mut row,_)=affected(&tx,target,&effect,false)?;
        match &effect {
            MessageMetadataEffect::Poll(poll)=>if row.poll.as_ref()!=Some(*poll) {
                row.poll=Some((*poll).clone());row.updated_at=ch_db::now_millis();
                ch_db::update_message(&tx,&row)?;
                self.bump_preview(&tx,row.conversation_id,&row)?;
                applied.push(Change::MessagesUpserted {chat_id:target.message.chat.chat_id.clone(),created:vec![],updated:vec![row.message_id.clone()]});
            },
            MessageMetadataEffect::Reactions(values)=>if ch_db::set_reactions(&tx,row.id,values)? {
                applied.push(Change::ReactionsChanged {chat_id:target.message.chat.chat_id.clone(),message_id:row.message_id.clone()});
            },
        }
        authority(&tx,owner,binding,stop,&target.message)?;affected(&tx,target,&effect,true)?;check(&tx)?;
        authority(&tx,owner,binding,stop,&target.message)?;
        let (message,reactions)=affected(&tx,target,&effect,true)?;
        tx.commit()?;Ok(MessageMetadataApplied {applied,message,reactions})
    }
}

#[cfg(test)]
#[path="owned_metadata_tests.rs"]
mod tests;
