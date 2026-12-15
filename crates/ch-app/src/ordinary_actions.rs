//! Existing four message actions, owned through actual native and canonical work.
use super::*;
use ch_core::{host::HostError,ingest::{MessageActionEffect,MessageActionTarget}};
use ch_db::MessageRow;
use ch_protocol::{Empty,ErrorCode,dto::Entity,methods::{MessagesDeleteParams,MessagesEditParams,MessagesEditResult,MessagesPinParams,MessagesUnpinParams}};
use std::sync::atomic::{AtomicBool,Ordering};
use tokio::sync::{OwnedMutexGuard,broadcast};

#[derive(Clone)]
pub(crate) enum Intent {
    Edit {id:String,text:String,entities:Vec<Entity>,caption:bool},
    Delete {ids:Vec<String>,revoke:bool},
    Pin {id:String,silent:Option<bool>},
}
impl Intent {
    fn edits_caption(&self) -> bool { matches!(self, Self::Edit { caption: true, .. }) }
    fn ids(&self)->&[String] {match self {Self::Edit {id,..}|Self::Pin {id,..}=>std::slice::from_ref(id),Self::Delete {ids,..}=>ids}}
    fn method(&self)->&'static str {match self {Self::Edit {..}=>"messages.edit",Self::Delete {..}=>"messages.delete",Self::Pin {silent:Some(_),..}=>"messages.pin",Self::Pin {silent:None,..}=>"messages.unpin"}}
    fn params(&self,thread:&Thread)->Result<Value> {
        let account_id=thread.account_id.clone();let chat_id=thread.chat_id.clone();
        match self {
            Self::Edit {id,text,entities,..}=>serde_json::to_value(MessagesEditParams {account_id,chat_id,message_id:id.clone(),text:Some(text.clone()),entities:Some(entities.clone()),..Default::default()}),
            Self::Delete {ids,revoke}=>serde_json::to_value(MessagesDeleteParams {account_id,chat_id,message_ids:ids.clone(),revoke:*revoke}),
            Self::Pin {id,silent:Some(silent)}=>serde_json::to_value(MessagesPinParams {account_id,chat_id,message_id:id.clone(),silent:Some(*silent),for_me_only:None}),
            Self::Pin {id,silent:None}=>serde_json::to_value(MessagesUnpinParams {account_id,chat_id,message_id:Some(id.clone())}),
        }.map_err(|_|Failure::Invalid)
    }
}
pub(super) struct Action {
    thread:Thread,intent:Intent,guard:Arc<OwnedMutexGuard<()>>,
    changes:broadcast::Sender<crate::events::Invalidation>,
}
impl Action {
    fn unknown(&self)->Failure {crate::events::notify(&self.changes,&self.thread.account_id);Failure::OutcomeUnknown}
}
#[derive(Clone)]
struct Original {owner:AccountStorageObservation,run:CancellationToken,caps:Arc<Capabilities>,method:&'static str,params:Value}
impl Original {
    fn live(&self,core:&Core,stop:&CancellationToken)->Result<()> {
        if core.storage_failed() {return Err(Failure::StorageUnavailable);}
        if stop.is_cancelled() || self.owner.is_revoked() || self.run.is_cancelled() {return Err(Failure::Unavailable);}
        let caps=core.host().plugin_state(&self.owner.owner().plugin_id).and_then(|state|state.capabilities().cloned()).ok_or(Failure::Unavailable)?;
        if !Arc::ptr_eq(&caps,&self.caps) {return Err(Failure::Conflict);}
        let info=ch_protocol::method(self.method).ok_or(Failure::Internal)?;
        if info.capability.is_some_and(|key|!caps.has(key)) || info.missing_capabilities(&self.params,|key|caps.has(key)).next().is_some() {return Err(Failure::Unsupported);}Ok(())
    }
}
fn valid(thread:&Thread,intent:&Intent)->bool {
    let ids=intent.ids();is_valid_id(&thread.account_id) && is_valid_id(&thread.chat_id)
        && thread.topic_id.as_deref().is_none_or(is_valid_id) && (1..=100).contains(&ids.len())
        && ids.iter().all(|id|is_valid_id(id) && !id.starts_with("local:")) && ids.iter().collect::<BTreeSet<_>>().len()==ids.len()
}
fn eligible(row:&MessageRow,intent:&Intent)->Result<()> {
    if row.action.is_some() || matches!(row.delivery.as_deref(),Some("sending"|"failed")) {return Err(Failure::Conflict);}
    match intent {
        Intent::Edit {caption,..} if !MessageActionTarget::editable(row, *caption)=>Err(Failure::Conflict),
        Intent::Pin {..} if row.deleted_at.is_some()=>Err(Failure::Conflict),
        _=>Ok(()),
    }
}
fn capture(db:&Db,thread:&Thread,intent:&Intent)->Result<MessageActionTarget> {
    let scope=Target::capture(db,thread)?;
    let messages=intent.ids().iter().map(|id| {
        let row=ch_db::get_message(db.conn(),scope.chat.id,id)?.ok_or(Failure::Missing)?;
        if row.topic_id!=thread.topic_id {return Err(Failure::Missing);}eligible(&row,intent)?;Ok(row)
    }).collect::<Result<Vec<_>>>()?;
    Ok(MessageActionTarget {chat:scope.chat,topic:scope.topic,messages})
}
fn same_message(old:&MessageRow,row:&MessageRow)->bool {
    row.id==old.id && row.created_at==old.created_at && row.conversation_id==old.conversation_id
        && row.message_id==old.message_id && row.topic_id==old.topic_id && row.sent_at==old.sent_at && row.direction==old.direction
        && old.sender_id.as_ref().is_none_or(|sender|row.sender_id.as_ref()==Some(sender))
}
fn recheck(db:&Db,thread:&Thread,intent:&Intent,target:&MessageActionTarget)->Result<()> {
    let current=capture(db,thread,intent)?;
    if current.chat.id!=target.chat.id || current.chat.created_at!=target.chat.created_at || current.chat.kind!=target.chat.kind
        || current.topic.as_ref().map(|row|(row.id,row.created_at))!=target.topic.as_ref().map(|row|(row.id,row.created_at))
        || !target.messages.iter().zip(&current.messages).all(|(old,row)| {
            same_message(old,row) && (!intent.edits_caption() || MessageActionTarget::same_attachment(old,row))
        }) {return Err(Failure::Conflict);}
    Ok(())
}
fn native_unknown(error:&HostError)->bool {
    let HostError::Rpc(error)=error else {return false;};
    error.data.as_ref().is_some_and(|data|data.reason.as_deref()==Some("outcome_unknown")
        || data.extra.get("outcome").and_then(Value::as_str)==Some("unknown")
        || data.extra.get("outcome_unknown").and_then(Value::as_bool)==Some(true)
        || data.extra.get("outcomeUnknown").and_then(Value::as_bool)==Some(true))
}
pub(super) fn definite(error:&HostError)->bool {
    if native_unknown(error) {return false;}
    match error {
        HostError::UnknownPlugin(_) | HostError::UnknownAccount(_) | HostError::PluginNotRunning {..}
        | HostError::InvalidMethod(..) | HostError::AccountBusy(..) | HostError::AccountAlreadyStarted(_) | HostError::SingleAccount(_)=>true,
        HostError::Rpc(error)=>matches!(error.code(),ErrorCode::InvalidParams|ErrorCode::InvalidRequest|ErrorCode::NotFound
            |ErrorCode::UnknownAccount|ErrorCode::MethodNotFound|ErrorCode::NotSupported|ErrorCode::AuthRequired|ErrorCode::Forbidden),
        _=>false,
    }
}
impl Service {
    pub(crate) async fn ordinary_action(self:&Arc<Self>,thread:Thread,intent:Intent,guard:OwnedMutexGuard<()>,changes:broadcast::Sender<crate::events::Invalidation>)->Result<Value> {
        if !valid(&thread,&intent) {return Err(Failure::Invalid);}
        self.admit(Job::OrdinaryAction(Box::new(Action {thread,intent,guard:Arc::new(guard),changes}))).await
    }
    pub(super) async fn ordinary_work(&self,action:Action,life:Arc<Life>)->Result<Value> {
        let entered=AtomicBool::new(false);
        match AssertUnwindSafe(self.ordinary_execute(&action,life,&entered)).catch_unwind().await {
            Ok(result)=>result,Err(_) if entered.load(Ordering::SeqCst)=>Err(action.unknown()),Err(_)=>Err(Failure::Internal),
        }
    }
    async fn ordinary_execute(&self,action:&Action,life:Arc<Life>,entered:&AtomicBool)->Result<Value> {
        let _actual_life=life.clone();
        if self.core.storage_failed() {return Err(Failure::StorageUnavailable);}
        if self.stop.is_cancelled() {return Err(Failure::Unavailable);}
        let owner=self.core.accounts().storage_observation_for(&action.thread.account_id).await?;
        let plugin=owner.owner().plugin_id.clone();
        if action.intent.edits_caption() && plugin != "telegram" { return Err(Failure::Unsupported); }
        let caps=self.core.host().plugin_state(&plugin).and_then(|state|state.capabilities().cloned()).ok_or(Failure::Unavailable)?;
        let run=self.core.host().running_account_token(&plugin,&action.thread.account_id).ok_or(Failure::Unavailable)?;
        let original=Original {owner,run,caps,method:action.intent.method(),params:action.intent.params(&action.thread)?};
        original.live(&self.core,&self.stop)?;
        let binding=self.core.accounts().storage_binding_for_observation(&original.owner).await?;
        let captured=original.clone();let thread=action.thread.clone();let intent=action.intent.clone();
        let core=self.core.clone();let stop=self.stop.clone();let guard=action.guard.clone();
        let target=Arc::new(self.read("ordinary_capture",life.clone(),binding,move|db| {
            let _guard=guard;captured.live(&core,&stop)?;
            capture(db,&thread,&intent)
        }).await?);
        #[cfg(test)] self.at("ordinary_captured");
        // Any delay between initial selection and dispatch must still resolve
        // this original incarnation, not a new account/thread/message by ID.
        let binding=self.core.accounts().storage_binding_for_observation(&original.owner).await?;
        let captured=original.clone();let thread=action.thread.clone();let intent=action.intent.clone();let expected=target.clone();
        let core=self.core.clone();let stop=self.stop.clone();let guard=action.guard.clone();
        self.read("ordinary_preflight",life.clone(),binding,move|db| {
            let _guard=guard;captured.live(&core,&stop)?;recheck(db,&thread,&intent,&expected)
        }).await?;
        original.live(&self.core,&self.stop)?;
        entered.store(true,Ordering::SeqCst);
        let cancel=original.run.child_token();let request=self.core.host().call_raw(&plugin,original.method,original.params.clone(),Some(cancel.clone()));tokio::pin!(request);
        let raw=tokio::select! {biased;
            _=self.stop.cancelled()=>{cancel.cancel();request.as_mut().await},
            result=request.as_mut()=>result,
        }.map_err(|error|if definite(&error) {Failure::from(&error)} else {action.unknown()})?;
        #[cfg(test)] self.at("ordinary_reply");
        original.live(&self.core,&self.stop).map_err(|_|action.unknown())?;
        let edited=if let Intent::Edit {caption,text,..}=&action.intent {
            let result:MessagesEditResult=serde_json::from_value(raw).map_err(|_|action.unknown())?;
            if result.message.id!=action.intent.ids()[0] || result.message.chat_id!=action.thread.chat_id || result.message.topic_id!=action.thread.topic_id {return Err(action.unknown());}
            if *caption && (result.message.text.is_none()
                || text.is_empty() && result.message.text.as_deref() != Some(""))
            {
                return Err(action.unknown());
            }
            Some(result.message)
        } else {
            if !raw.is_object() {return Err(action.unknown());}
            serde_json::from_value::<Empty>(raw).map_err(|_|action.unknown())?;None
        };
        let binding=self.core.accounts().storage_binding_for_observation(&original.owner).await.map_err(|_|action.unknown())?;
        let captured=original.clone();let core=self.core.clone();let stop=self.stop.clone();let guard=action.guard.clone();let bus=self.core.bus().clone();
        let pinned=match &action.intent {Intent::Pin {silent,..}=>Some(silent.is_some()),_=>None};
        #[cfg(test)] let checkpoint=self.checkpoint.clone();
        self.core.ingest().with_ingest(move|ing| {
            let (_life,_guard)=(life,guard);
            let effect=match edited.as_ref() {Some(message)=>MessageActionEffect::Edited(message),None=>match pinned {Some(value)=>MessageActionEffect::Pinned(value),None=>MessageActionEffect::Deleted}};
            let applied=ing.apply_message_action_owned(&captured.owner,&binding,&stop,&target,effect,|_conn| {
                #[cfg(test)] {let hook=checkpoint.lock().unwrap_or_else(|error|error.into_inner()).clone();if let Some(hook)=hook {hook("ordinary_commit");}}
                captured.live(&core,&stop).map_err(|_|ch_core::ingest::IngestError::from(ch_db::Error::Invalid("ordinary action generation changed".into())))
            }).map_err(|_|Failure::OutcomeUnknown)?;
            bus.publish_local("message-actions",applied);Ok::<_,Failure>(())
        }).await.map_err(|_|action.unknown())?.map_err(|_|action.unknown())?;
        original.live(&self.core,&self.stop).map_err(|_|action.unknown())?;Ok(Value::Null)
    }
}
#[cfg(test)]
#[path="ordinary_actions_tests.rs"]
mod tests;
