//! Original-owned poll/reaction observations sharing the actual App worker pool.
use super::*;
use ch_core::ingest::{MessageActionTarget,MessageMetadataTarget,MessageMetadataEffect,MessageMetadataApplied};
use ch_db::{MessageRow,ReactionRow};
use ch_protocol::{dto::{Message,Poll,Reaction},methods::{MessagesGetParams,OptionalMessageResult,PollsCloseParams,PollsVoteParams}};
use serde::{Serialize,de::DeserializeOwned};
use std::sync::atomic::{AtomicBool,Ordering};
use tokio::sync::{OwnedMutexGuard,broadcast};

#[derive(Clone)]
pub(super) struct Original {
    pub(super) owner:AccountStorageObservation,pub(super) run:CancellationToken,pub(super) caps:Arc<Capabilities>,
    pub(super) required:Vec<(&'static str,Value)>,
}
impl Original {
    pub(super) fn live(&self,service:&Service)->Result<()> {
        if service.core.storage_failed() {return Err(Failure::StorageUnavailable);}
        if service.stop.is_cancelled() || self.owner.is_revoked() || self.run.is_cancelled() {return Err(Failure::Unavailable);}
        let caps=service.core.host().plugin_state(&self.owner.owner().plugin_id).and_then(|state|state.capabilities().cloned()).ok_or(Failure::Unavailable)?;
        if !Arc::ptr_eq(&caps,&self.caps) {return Err(Failure::Conflict);}
        for (method,params) in &self.required {self.require(method,params)?;}Ok(())
    }
    pub(super) fn require(&self,method:&str,params:&Value)->Result<()> {
        let info=ch_protocol::method(method).ok_or(Failure::Internal)?;
        if info.capability.is_some_and(|key|!self.caps.has(key)) || info.missing_capabilities(params,|key|self.caps.has(key)).next().is_some() {return Err(Failure::Unsupported);}Ok(())
    }
    pub(super) fn requiring(&mut self,method:&'static str,params:Value)->Result<()> {self.require(method,&params)?;self.required.push((method,params));Ok(())}
}
#[derive(Clone)]
pub(super) struct Captured {pub(super) original:Original,pub(super) thread:Thread,pub(super) id:String,pub(super) target:MessageMetadataTarget,
    // Core's metadata target does not carry history lineage. Retain the same
    // generation read with its original parent/message under the actual binding.
    generation:ch_db::HistoryGeneration,
}
impl Captured {
    pub(super) fn row(&self)->&MessageRow {&self.target.message.messages[0]}
    pub(super) fn match_message(&self,message:&mut Message)->Result<()> {
        let row=self.row();
        if message.id!=self.id || message.chat_id!=self.thread.chat_id
            || message.topic_id.as_ref().is_some_and(|id|Some(id)!=self.thread.topic_id.as_ref())
            || message.direction.as_str()!=row.direction || ch_db::ts_to_millis(message.sent_at)!=row.sent_at
            || row.sender_id.as_ref().zip(message.sender_id.as_ref()).is_some_and(|(a,b)|a!=b) {return Err(Failure::Internal);}
        message.topic_id.clone_from(&self.thread.topic_id);Ok(())
    }
}
fn eligible(row:&MessageRow)->Result<()> {
    if row.deleted_at.is_some() || row.is_scheduled || row.action.is_some() || row.message_id.starts_with("local:")
        || matches!(row.delivery.as_deref(),Some("sending"|"failed")) {return Err(Failure::Conflict);}Ok(())
}
fn reactions(db:&Db,row:i64)->Result<Vec<ReactionRow>> {
    let values=ch_db::list_reactions_bounded(db.conn(),row,129)?;
    if values.len()>128 {return Err(Failure::Unsupported);}canonical(&values)?;Ok(values)
}
/// Storage comparison ignores display position/order, preserving exact signed SQL
/// counts and nullable my_count. Never use the clamping cache-to-DTO conversion.
type Canonical=BTreeSet<(String,String,i64,bool,Option<i64>)>;
pub(super) fn canonical(rows:&[ReactionRow])->Result<Canonical> {
    if rows.len()>128 {return Err(Failure::Unsupported);}
    let mut keys=BTreeSet::new();let mut set=BTreeSet::new();
    for row in rows {
        super::reaction_actions::Key::from_protocol(&row.key_json)?;
        if row.key!=ch_db::reaction_key_text(&row.key_json) || !keys.insert(row.key.clone()) {return Err(Failure::Internal);}
        set.insert((row.key.clone(),serde_json::to_string(&row.key_json).map_err(|_|Failure::Internal)?,row.count,row.mine,row.my_count));
    }Ok(set)
}
pub(super) fn checked(db:&Db,captured:&Captured)->Result<(MessageRow,Option<Vec<ReactionRow>>)> {
    let expected=&captured.target.message;
    Target {chat:expected.chat.clone(),topic:expected.topic.clone(),generation:captured.generation.clone()}.check(db,&captured.thread)?;
    let row=ch_db::get_message(db.conn(),expected.chat.id,&captured.id)?.ok_or(Failure::Missing)?;
    let old=captured.row();
    if row.id!=old.id {return Err(Failure::Missing);}eligible(&row)?;
    if row.created_at!=old.created_at || row.message_id!=old.message_id || row.conversation_id!=old.conversation_id
        || row.topic_id!=old.topic_id || row.sent_at!=old.sent_at || row.direction!=old.direction
        || old.sender_id.as_ref().is_some_and(|sender|row.sender_id.as_ref()!=Some(sender)) {return Err(Failure::Conflict);}
    let baseline=if captured.target.reactions.is_some() {Some(reactions(db,row.id)?)} else {None};Ok((row,baseline))
}
pub(super) enum Observed {Poll(Box<Poll>),Reactions(Vec<Reaction>)}
impl Service {
    pub(super) async fn metadata_capture(self:&Arc<Self>,thread:Thread,id:String,reaction:bool,life:Arc<Life>,guard:Arc<OwnedMutexGuard<()>>)->Result<Captured> {
        let owner=self.core.accounts().storage_observation_for(&thread.account_id).await?;
        let plugin=owner.owner().plugin_id.clone();
        let run=self.core.host().running_account_token(&plugin,&thread.account_id).ok_or(Failure::Unavailable)?;
        let caps=self.core.host().plugin_state(&plugin).and_then(|state|state.capabilities().cloned()).ok_or(Failure::Unavailable)?;
        let get=serde_json::to_value(MessagesGetParams {account_id:thread.account_id.clone(),chat_id:thread.chat_id.clone(),message_id:id.clone()}).map_err(|_|Failure::Invalid)?;
        let original=Original {owner,run,caps,required:vec![("messages.get",get)]};original.live(self)?;
        let binding=self.core.accounts().storage_binding_for_observation(&original.owner).await?;
        let captured=original.clone();let service=self.clone();
        let value=self.read("metadata_capture",life,binding,move|db| {
            let _guard=guard;captured.live(&service)?;
            let scope=Target::capture(db,&thread)?;
            let row=ch_db::get_message(db.conn(),scope.chat.id,&id)?.ok_or(Failure::Missing)?;
            if row.topic_id!=thread.topic_id {return Err(Failure::Missing);}eligible(&row)?;
            let baseline=if reaction {Some(reactions(db,row.id)?)} else {None};captured.live(&service)?;
            Ok(Captured {original:captured,thread,id,generation:scope.generation,target:MessageMetadataTarget {message:MessageActionTarget {chat:scope.chat,topic:scope.topic,messages:vec![row]},reactions:baseline}})
        }).await?;
        #[cfg(test)] self.at("metadata_captured");
        value.original.live(self)?;Ok(value)
    }
    pub(super) async fn metadata_check(self:&Arc<Self>,captured:&Captured,life:Arc<Life>,guard:Arc<OwnedMutexGuard<()>>)->Result<(MessageRow,Option<Vec<ReactionRow>>)> {
        captured.original.live(self)?;
        let binding=self.core.accounts().storage_binding_for_observation(&captured.original.owner).await?;
        let original=captured.original.clone();let captured=captured.clone();let service=self.clone();
        let value=self.read("metadata_check",life,binding,move|db| {
            let _guard=guard;captured.original.live(&service)?;
            let value=checked(db,&captured)?;captured.original.live(&service)?;Ok(value)
        }).await?;
        #[cfg(test)] self.at("metadata_checked");
        original.live(self)?;Ok(value)
    }
    pub(super) async fn metadata_apply(self:&Arc<Self>,captured:&Captured,observed:Observed,native_sender:Option<String>,life:Arc<Life>,guard:Arc<OwnedMutexGuard<()>>)->Result<MessageMetadataApplied> {
        captured.original.live(self)?;
        let binding=self.core.accounts().storage_binding_for_observation(&captured.original.owner).await?;
        let captured=captured.clone();let service=self.clone();let stop=self.stop.clone();let bus=self.core.bus().clone();
        let result=self.core.ingest().with_ingest(move|ing| {
            let (_life,_guard)=(life,guard);
            let effect=match &observed {Observed::Poll(poll)=>MessageMetadataEffect::Poll(poll.as_ref()),Observed::Reactions(rows)=>MessageMetadataEffect::Reactions(rows)};
            let applied=ing.apply_message_metadata_owned(&captured.original.owner,&binding,&stop,&captured.target,effect,|conn| {
                #[cfg(test)] service.at("metadata_commit");
                ch_db::check_history_generation(conn,&captured.generation)?;
                captured.original.live(&service).map_err(|_|ch_core::ingest::IngestError::from(ch_db::Error::Invalid("message metadata generation changed".into())))?;
                let row=ch_db::get_message(conn,captured.target.message.chat.id,&captured.id)?.ok_or_else(||ch_db::Error::Invalid("message metadata target disappeared".into()))?;
                if row.sender_id.as_ref().zip(native_sender.as_ref()).is_some_and(|(current,observed)|current!=observed) {return Err(ch_db::Error::Invalid("message metadata sender changed".into()).into());}Ok(())
            }).map_err(|_|Failure::Internal)?;
            bus.publish_local("message-metadata",applied.applied.clone());Ok::<_,Failure>(applied)
        }).await??;Ok(result)
    }
    pub(super) async fn metadata_call<P:Serialize,R:DeserializeOwned>(&self,original:&Original,method:&'static str,params:&P,write:bool,entered:&AtomicBool)->Result<(R,Value)> {
        let params=serde_json::to_value(params).map_err(|_|Failure::Invalid)?;original.live(self)?;original.require(method,&params)?;
        if write {entered.store(true,Ordering::SeqCst);}
        let cancel=original.run.child_token();let request=self.core.host().call_raw(&original.owner.owner().plugin_id,method,params,Some(cancel.clone()));tokio::pin!(request);
        let raw=tokio::select! {biased;_=self.stop.cancelled()=>{cancel.cancel();request.as_mut().await},result=request.as_mut()=>result}
            .map_err(|error|if write && !super::ordinary_actions::definite(&error) {Failure::OutcomeUnknown} else {Failure::from(&error)})?;
        #[cfg(test)] if method!="reactions.available" {self.at("metadata_reply");}
        original.live(self).map_err(|error|if write {Failure::OutcomeUnknown} else {error})?;
        let decoded=serde_json::from_value(raw.clone()).map_err(|_|if write {Failure::OutcomeUnknown} else {Failure::Internal})?;Ok((decoded,raw))
    }
}

pub(super) struct PollAction {thread:Thread,id:String,operation:crate::polls::Operation,guard:Arc<OwnedMutexGuard<()>>,changes:broadcast::Sender<crate::events::Invalidation>}
impl Service {
    pub(crate) async fn poll_action(self:&Arc<Self>,thread:Thread,id:String,operation:crate::polls::Operation,guard:OwnedMutexGuard<()>,changes:broadcast::Sender<crate::events::Invalidation>)->Result<Value> {
        if !is_valid_id(&thread.account_id) || !is_valid_id(&thread.chat_id) || thread.topic_id.as_deref().is_some_and(|id|!is_valid_id(id)) || !is_valid_id(&id) || id.starts_with("local:") {return Err(Failure::Invalid);}
        self.admit(Job::PollAction(Box::new(PollAction {thread,id,operation,guard:Arc::new(guard),changes}))).await
    }
    pub(super) async fn poll_work(self:&Arc<Self>,action:PollAction,life:Arc<Life>)->Result<Value> {
        let entered=AtomicBool::new(false);let read=matches!(action.operation,crate::polls::Operation::Refresh);
        let result=match AssertUnwindSafe(self.poll_execute(&action,life,&entered)).catch_unwind().await {
            Ok(result)=>result,Err(_) if entered.load(Ordering::SeqCst)=>Err(Failure::OutcomeUnknown),Err(_)=>Err(Failure::Internal),
        };
        if matches!(result,Err(Failure::OutcomeUnknown)) {crate::events::notify(&action.changes,&action.thread.account_id);}
        if !read && result.is_ok() {crate::events::notify(&action.changes,&action.thread.account_id);}result
    }
    async fn poll_execute(self:&Arc<Self>,action:&PollAction,life:Arc<Life>,entered:&AtomicBool)->Result<Value> {
        use crate::polls::Operation;
        let mut captured=self.metadata_capture(action.thread.clone(),action.id.clone(),false,life.clone(),action.guard.clone()).await?;
        let row=captured.row();let poll=row.poll.as_ref().ok_or(Failure::Conflict)?;
        let (method,params)=match &action.operation {
            Operation::Refresh=>("messages.get",serde_json::to_value(MessagesGetParams {account_id:action.thread.account_id.clone(),chat_id:action.thread.chat_id.clone(),message_id:action.id.clone()})),
            Operation::Vote(ids)=> {
                if poll.closed {return Err(Failure::Conflict);}
                if ids.iter().collect::<BTreeSet<_>>().len()!=ids.len() || ids.iter().any(|id|!is_valid_id(id) || !poll.options.iter().any(|option|&option.id==id)) || !poll.multiple && ids.len()>1 {return Err(Failure::Invalid);}
                if ids.is_empty() && (poll.quiz || !poll.options.iter().any(|option|option.chosen==Some(true))) || poll.quiz && (poll.options.is_empty() || poll.options.iter().any(|option|option.chosen!=Some(false))) {return Err(Failure::Conflict);}
                ("polls.vote",serde_json::to_value(PollsVoteParams {account_id:action.thread.account_id.clone(),chat_id:action.thread.chat_id.clone(),message_id:action.id.clone(),option_ids:ids.clone()}))
            },
            Operation::Close=> {
                if poll.closed || row.direction!="out" || row.forward_from.is_some() {return Err(Failure::Conflict);}
                ("polls.close",serde_json::to_value(PollsCloseParams {account_id:action.thread.account_id.clone(),chat_id:action.thread.chat_id.clone(),message_id:action.id.clone()}))
            },
        };
        let params=params.map_err(|_|Failure::Invalid)?;captured.original.requiring(method,params.clone())?;
        let (current,_)=self.metadata_check(&captured,life.clone(),action.guard.clone()).await?;
        let write=!matches!(action.operation,Operation::Refresh);
        if write && (current.poll!=captured.row().poll || matches!(action.operation,Operation::Close) && current.forward_from.is_some()) {return Err(Failure::Conflict);}
        let (reply,_)=self.metadata_call::<_,OptionalMessageResult>(&captured.original,method,&params,write,entered).await?;
        let finish=async {
            let Some(mut message)=reply.message else {self.metadata_check(&captured,life.clone(),action.guard.clone()).await?;return Ok(json!({"poll":null}));};
            captured.match_message(&mut message)?;
            let Some(poll)=message.poll else {self.metadata_check(&captured,life.clone(),action.guard.clone()).await?;return Ok(json!({"poll":null}));};
            let applied=self.metadata_apply(&captured,Observed::Poll(Box::new(poll)),message.sender_id,life,action.guard.clone()).await?;
            captured.original.live(self)?;Ok(json!({"poll":crate::projection::poll(&applied.message)}))
        }.await;
        finish.map_err(|error|if write {Failure::OutcomeUnknown} else {error})
    }
}


#[cfg(test)]
#[path="metadata_actions_tests.rs"]
mod tests;
