//! Purpose-bound durable ordinary sticker attempts; no History echo or generic outbox.
use super::*;
use super::sticker_favorites::{Proof,Original};
use crate::replies::Selection;
use ch_core::sticker_sends::{self as durable,Identity,Receipt,Target as SendTargetRows};
use serde::{Serialize,Deserialize};
use sha2::{Digest,Sha256};
use std::{collections::BTreeMap,time::{Duration,Instant}};

#[derive(Clone,Serialize,Deserialize,PartialEq)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
pub(crate) struct SendTarget {pub thread:Thread,#[serde(deserialize_with="Option::deserialize")] pub reply_to:Option<Selection>}
#[derive(Clone,Serialize,Deserialize)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
pub(crate) struct SendIntent {pub thread:Thread,pub sticker_id:String,pub send_context:String,pub request_key:String,#[serde(deserialize_with="Option::deserialize")] pub reply_to:Option<Selection>}
#[derive(Clone)]
pub(super) struct SendProof {proof:Proof,target:SendTarget,rows:SendTargetRows}
struct Attempt {digest:[u8;32],owner:Arc<AccountStorageObservation>,pending:bool}
struct OwnerFence {owner:Arc<AccountStorageObservation>,stamp:String}
pub(super) struct Controls {service:Option<String>,entries:BTreeMap<String,SendProof>,attempts:BTreeMap<(String,String),Attempt>,owners:BTreeMap<String,OwnerFence>,writing:BTreeSet<String>}
impl Default for Controls {fn default()->Self {Self {service:sticker_favorites::token(),entries:BTreeMap::new(),attempts:BTreeMap::new(),owners:BTreeMap::new(),writing:BTreeSet::new()}}}
impl Controls {
    pub(super) fn writing(&self,account:&str)->bool {self.writing.contains(account)}
    pub(super) fn close(&mut self){self.entries.clear();}
    fn lookup_owner(&self,account:&str,context:&str)->std::result::Result<Option<Arc<AccountStorageObservation>>,()> {
        let mut parts=context.split('.');let service=parts.next();
        if self.service.as_deref()!=service{return Ok(None);}
        let stamp=parts.next().ok_or(())?;let nonce=parts.next().ok_or(())?;
        let hex=|value:&str|value.len()==32&&value.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b));
        if parts.next().is_some()||!hex(stamp)||!hex(nonce){return Err(());}
        let fence=self.owners.get(account).ok_or(())?;
        if fence.stamp!=stamp||fence.owner.is_revoked(){return Err(());}
        Ok(Some(fence.owner.clone()))
    }
    pub(super) fn issue(&mut self,proof:Proof,target:SendTarget,rows:SendTargetRows)->Option<String> {
        self.entries.retain(|_,p|p.proof.expires>Instant::now()&&!p.proof.original.owner.is_revoked()&&!p.proof.original.scope.revoke.is_cancelled()&&!p.proof.original.flight.run.is_cancelled());
        if !proof.valid_origin()||self.entries.len()>=128||self.writing.contains(&proof.original.flight.account){return None;}
        let account=&proof.original.flight.account;let service=self.service.as_ref()?;
        if proof.original.owner.is_revoked(){return None;}
        if let Some(fence)=self.owners.get_mut(account) {
            if fence.owner.is_revoked(){let stamp=sticker_favorites::token()?;if stamp==fence.stamp{return None;}*fence=OwnerFence {owner:Arc::new(proof.original.owner.clone()),stamp};}
            else if *fence.owner!=proof.original.owner {return None;}
        }else{
            if self.owners.len()>=128{return None;}
            self.owners.insert(account.clone(),OwnerFence {owner:Arc::new(proof.original.owner.clone()),stamp:sticker_favorites::token()?});
        }
        let context=format!("{}.{}.{}",service,self.owners.get(account)?.stamp,sticker_favorites::token()?);
        if self.entries.contains_key(&context){return None;}
        self.entries.insert(context.clone(),SendProof {proof,target,rows});Some(context)
    }
}
fn digest(value:&impl Serialize)->Result<[u8;32]> {Ok(Sha256::digest(serde_json::to_vec(value).map_err(|_|Failure::Invalid)?).into())}
fn identity(intent:&SendIntent)->Result<Identity> {
    if !is_valid_id(&intent.thread.account_id)||!is_valid_id(&intent.thread.chat_id)||intent.thread.topic_id.as_deref().is_some_and(|id|!is_valid_id(id))||!is_valid_id(&intent.sticker_id)||intent.send_context.is_empty()||intent.send_context.len()>4096
        ||intent.request_key.is_empty()||intent.request_key.len()>64||!intent.request_key.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'_'|b'-')) {return Err(Failure::Invalid);}
    if let Some(reply)=&intent.reply_to
        &&(!reply.bounded()||reply.owner_context.account_id!=intent.thread.account_id||!is_valid_id(&reply.message_id)||reply.message_id.starts_with("local:")||reply.row_key.parse::<i64>().ok().is_none_or(|n|n<=0||n.to_string()!=reply.row_key)){return Err(Failure::Invalid);}
    Ok(Identity {account:intent.thread.account_id.clone(),key:intent.request_key.clone(),proof:Sha256::digest(intent.send_context.as_bytes()).into(),intent:digest(intent)?})
}
fn value(receipt:Receipt)->Result<Value>{serde_json::to_value(receipt).map_err(|_|Failure::Internal)}
fn failure(error:durable::Error)->Failure {match error {durable::Error::Conflict=>Failure::Conflict,durable::Error::Unavailable=>Failure::Unavailable,_=>Failure::OutcomeUnknown}}
struct Lane {controls:Arc<Mutex<Controls>>,account:String,key:String}
impl Drop for Lane {fn drop(&mut self){let mut controls=self.controls.lock().unwrap_or_else(|e|e.into_inner());controls.writing.remove(&self.account);
        controls.attempts.remove(&(self.account.clone(),self.key.clone()));}}
struct Work {intent:SendIntent,id:Identity,proof:Option<SendProof>,original_owner:Option<Arc<AccountStorageObservation>>,
    life:Arc<Life>,lane:Option<Lane>,send:oneshot::Sender<Result<Value>>}
impl Service {
    pub(crate) fn sticker_account_removed(&self,account:&str) {
        let mut controls=self.sticker_sends.lock().unwrap_or_else(|e|e.into_inner());
        // Only the genuine committed removal event releases this negative memory.
        // A delayed event cannot remove a newly issued non-revoked owner's fence.
        if controls.owners.get(account).is_some_and(|fence|fence.owner.is_revoked()){controls.owners.remove(account);}
    }
    pub(crate) async fn sticker_admission(self:&Arc<Self>,intent:SendIntent,enqueue:bool)->Result<Value> {
        let id=identity(&intent)?;let key=(id.account.clone(),id.key.clone());
        {
            let controls=self.sticker_sends.lock().unwrap_or_else(|e|e.into_inner());
            if controls.lookup_owner(&id.account,&intent.send_context).is_err(){return value(Receipt::unknown(&id.key));}
            if let Some(attempt)=controls.attempts.get(&key){if attempt.digest!=id.intent{return Err(Failure::Conflict);}
        if attempt.owner.is_revoked(){return value(Receipt::unknown(&id.key));}
        if attempt.pending{return value(Receipt::pending(&id.key));}}
        }
        let (send,receive)=oneshot::channel();
        {
            let mut state=self.state.lock().unwrap_or_else(|e|e.into_inner());
        if state.closed{return Err(Failure::Unavailable);}
            let slot=self.slots.clone().try_acquire_owned().map_err(|_|Failure::Conflict)?;
            let life=Arc::new(Life {_slot:slot,_directory:self.directory.clone()});
            // The state admission mutex serializes this reciprocal negative fence.
            let catalog_writing=self.sticker_favorites.lock().unwrap_or_else(|e|e.into_inner()).writing(&id.account);
            let mut controls=self.sticker_sends.lock().unwrap_or_else(|e|e.into_inner());
            // Recheck under the same admission reservation; concurrent identical keys never create another worker.
            if controls.lookup_owner(&id.account,&intent.send_context).is_err(){return value(Receipt::unknown(&id.key));}
            if let Some(attempt)=controls.attempts.get(&key){if attempt.digest!=id.intent{return Err(Failure::Conflict);}
        if attempt.owner.is_revoked(){return value(Receipt::unknown(&id.key));}
                if attempt.pending{return value(Receipt::pending(&id.key));}}
            let proof=if enqueue&&self.sticker_ready {
                controls.entries.get(&intent.send_context).cloned().filter(|p|p.proof.expires>Instant::now())
            }else{None};
            if let Some(proof)=&proof {
                if controls.writing.contains(&id.account)||catalog_writing{return Err(Failure::Conflict);}
                proof.proof.original.current(self)?;
                if proof.target!= (SendTarget {thread:intent.thread.clone(),reply_to:intent.reply_to.clone()})||!proof.proof.issued.contains_key(&intent.sticker_id)||proof.proof.original.flight.me.is_none(){return Err(Failure::Conflict);}
                proof.proof.original.flight.require("stickers.send",&json!({"account_id":id.account,"chat_id":intent.thread.chat_id,"sticker_id":intent.sticker_id}))?;
            }
            #[cfg(test)] self.at("sticker_send_before_reservation");
            // Complete every fallible owner lookup before changing proof/lane/pending state.
            let original_owner=controls.lookup_owner(&id.account,&intent.send_context).map_err(|_|Failure::Conflict)?;
            if proof.is_some() {
                let owner=original_owner.clone().ok_or(Failure::Conflict)?;
                controls.entries.remove(&intent.send_context);controls.writing.insert(id.account.clone());
                controls.attempts.insert(key.clone(),Attempt {digest:id.intent,owner,pending:true});
            }
            let lane=proof.as_ref().map(|_|Lane {controls:self.sticker_sends.clone(),account:id.account.clone(),key:id.key.clone()});
            let service=self.clone();state.tasks.retain(|task|!task.is_finished());
            state.tasks.push(tokio::spawn(async move {
                let work=service.sticker_send_work(Work {intent,id,proof,original_owner,life,lane,send});
                // A panic cannot create native retry authority; durable lookup remains the only recovery.
                let _=AssertUnwindSafe(work).catch_unwind().await;
            }));
        }
        receive.await.map_err(|_|Failure::OutcomeUnknown)?
    }
    async fn sticker_send_work(self:&Arc<Self>,work:Work) {
        let Work {intent,id,proof,original_owner,life,lane:_lane,send}=work;
        let _actual=life.clone();
        if !self.sticker_ready {let _=send.send(value(Receipt::unknown(&id.key)));return;}
        #[cfg(test)] self.at("sticker_send_before_lookup");
        if original_owner.as_ref().is_some_and(|owner|owner.is_revoked())||self.sticker_sends.lock().unwrap_or_else(|e|e.into_inner()).lookup_owner(&id.account,&intent.send_context).is_err(){let _=send.send(value(Receipt::unknown(&id.key)));return;}
        let existing=durable::lookup(&self.core,id.clone()).await;
        #[cfg(test)] self.at("sticker_send_lookup_reply");
        if original_owner.as_ref().is_some_and(|owner|owner.is_revoked())||self.sticker_sends.lock().unwrap_or_else(|e|e.into_inner()).lookup_owner(&id.account,&intent.send_context).is_err(){let _=send.send(value(Receipt::unknown(&id.key)));return;}
        match existing {
            Ok(receipt) if receipt.send_id.is_some()=>{let _=send.send(value(receipt));return;},
            Err(durable::Error::Conflict)=>{let _=send.send(Err(Failure::Conflict));return;},
            Err(_)=>{let _=send.send(value(Receipt::unknown(&id.key)));return;},
            _=>{},
        }
        let Some(proof)=proof else {let _=send.send(value(Receipt::unknown(&id.key)));return;};
        let original=proof.proof.original.clone();
        if original.current(self).is_err(){let _=send.send(Err(Failure::Conflict));return;}
        let service=self.clone();let expected=original.clone();let actual_life=life;
        let live=Arc::new(move||{let _=&actual_life;expected.current(&service).is_ok()&&expected.flight.caps.has("stickers.send")});
        let authority=match durable::Authority::new(original.owner.clone(),proof.rows,&intent.sticker_id,self.stop.clone(),proof.proof.expires,live,original.flight.run.clone()) {Ok(authority)=>authority,Err(error)=>{let _=send.send(Err(failure(error)));return;}};
        let admission=match durable::admit(&self.core,id.clone(),authority).await {Ok(admission)=>admission,Err(error)=>{let _=send.send(Err(failure(error)));return;}};
        if let Some(attempt)=self.sticker_sends.lock().unwrap_or_else(|e|e.into_inner()).attempts.get_mut(&(id.account.clone(),id.key.clone())){attempt.pending=false;}
        let _=send.send(value(admission.receipt));
        if let Some(grant)=admission.grant {let _=durable::execute(self.core.clone(),grant,tokio::time::Instant::now()+Duration::from_secs(60)).await;}
    }
    pub(super) async fn capture_sticker_send_target(self:&Arc<Self>,original:&Original,target:SendTarget,reply_owner:Option<AccountStorageObservation>,life:Arc<Life>)->Result<SendTargetRows> {
        if target.thread.account_id!=original.flight.account||reply_owner.as_ref().is_some_and(|owner|*owner!=original.owner){return Err(Failure::Conflict);}
        original.current(self)?;let binding=self.core.accounts().storage_binding_for_observation(&original.owner).await?;original.current(self)?;
        let owner=original.owner.clone();let expected=original.clone();let service=self.clone();
        self.read("sticker_send_target",life,binding,move|db|{
            expected.current(&service)?;
            let reply=target.reply_to.as_ref().map(|r|r.row_key.parse::<i64>().map(|row|(r.message_id.as_str(),row)).map_err(|_|Failure::Invalid)).transpose()?;
            SendTargetRows::capture(db.conn(),&owner,&target.thread.chat_id,target.thread.topic_id.as_deref(),reply).map_err(failure)
        }).await
    }
}

#[cfg(test)]
#[path="sticker_sends_tests.rs"]
mod tests;
