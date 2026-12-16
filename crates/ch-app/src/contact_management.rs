//! Explicit original-owned lookup and contact membership writes, no cache effects.
use super::*;
use ch_protocol::{dto::Contact,methods::{ContactsSetParams,LookupUsernameParams,LookupPhoneParams,LookupUsernameResult}};
use serde::Deserialize;

#[derive(Clone,Deserialize)]
#[serde(tag="kind",rename_all="camelCase",deny_unknown_fields)]
pub(crate) enum Field {Preserve {},Set {value:String}}
#[derive(Clone,Deserialize)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
pub(crate) struct Fields {first_name:Field,last_name:Field,phone:Field}
#[derive(Clone,Deserialize)]
#[serde(tag="kind",rename_all="camelCase",deny_unknown_fields)]
pub(crate) enum Change {Add {fields:Fields},Edit {fields:Fields},Remove {}}
fn phone(value:&str)->bool {let digits=value.strip_prefix('+').unwrap_or(value);value.len()<=32&&(1..=15).contains(&digits.len())&&digits.bytes().all(|byte|byte.is_ascii_digit())}
fn name(value:&str)->bool {value.len()<=256&&!value.trim().is_empty()}
impl Change {
    fn params(&self,account:&str,user:&str,membership:bool)->Result<Value> {
        let fields=match self {Self::Add {fields} if !membership=>Some(fields),Self::Edit {fields} if membership=>Some(fields),Self::Remove {} if membership=>None,_=>return Err(Failure::Conflict)};
        let mut params=ContactsSetParams {account_id:account.into(),user_id:user.into(),add:fields.is_some(),..Default::default()};
        if let Some(fields)=fields {
            if matches!(self,Self::Edit {..})&&matches!((&fields.first_name,&fields.last_name,&fields.phone),(Field::Preserve {},Field::Preserve {},Field::Preserve {})) {return Err(Failure::Invalid);}
            for (field,output,is_phone) in [(&fields.first_name,&mut params.first_name,false),(&fields.last_name,&mut params.last_name,false),(&fields.phone,&mut params.phone,true)] {
                if let Field::Set {value}=field {let valid=if is_phone {phone(value)}else{name(value)};if !valid {return Err(Failure::Invalid);}*output=Some(value.clone());}
            }
        }
        serde_json::to_value(params).map_err(|_|Failure::Invalid)
    }
}
#[derive(Clone)]
pub(super) struct ContactProof {original:Original,user:String,membership:bool,source:Option<Box<Sender>>,expires:Instant}
impl Registry {
    pub(super) fn prune_contacts(&mut self,now:Instant) {self.contact_entries.retain(|_,proof|proof.expires>now&&!proof.original.owner.is_revoked()&&!proof.original.run.is_cancelled()&&!proof.original.scope.revoked.is_cancelled());}
    pub(super) fn invalidate_contacts(&mut self,account:&str) {self.contact_entries.retain(|_,proof|proof.original.owner.owner().account_id!=account);}
    fn issue_contact(&mut self,proof:ContactProof)->Option<String> {self.prune();if self.context_count()>=CONTEXTS {return None;}let token=token()?;if self.context_token_used(&token) {return None;}self.contact_entries.insert(token.clone(),proof);Some(token)}
}
fn can_issue(original:&Original,user:&str,membership:Option<bool>,deleted:Option<bool>,core:&Core,stop:&CancellationToken)->bool {
    original.current(core,stop).is_ok()&&valid_user(user)&&membership.is_some()&&deleted!=Some(true)
        &&original.self_id.as_ref().is_some_and(|id|id!=user)&&original.caps.has("contacts.edit")
}
pub(in crate::pinned) fn issue_sender(registry:&Arc<Mutex<Registry>>,original:Original,core:&Core,stop:&CancellationToken,db:&Db,
    sender:(&Thread,&crate::replies::Selection,&profile_cards::MessageTarget),profile:&Profile)->Option<String> {
    if !can_issue(&original,&profile.user_id,profile.is_contact,None,core,stop) {return None;}
    let (thread,selection,target)=sender;
    let proof=ContactProof {original,user:profile.user_id.clone(),membership:profile.is_contact?,source:Some(Box::new(Sender {thread:thread.clone(),selection:selection.clone(),identity:Identity::from(target,db).ok()?,user:profile.user_id.clone(),blocked:None})),expires:Instant::now()+TTL};
    lock(registry).issue_contact(proof)
}
fn contact(contact:&Contact)->Result<Value> {
    if !valid_user(&contact.id) {return Err(Failure::Internal);}
    bounded(json!({"userId":contact.id,"displayName":contact.display_name,"firstName":contact.first_name,"lastName":contact.last_name,"username":contact.username,"phone":contact.phone,
        "isContact":contact.is_contact,"isBot":contact.is_bot,"isDeleted":contact.is_deleted,"isVerified":contact.is_verified,"isPremium":contact.is_premium}))
}
enum Intent {Lookup {account:String,value:String,by_phone:bool},Set {account:String,user:String,token:String,change:Change}}
pub(in crate::pinned) struct Job {intent:Intent,proof:Option<ContactProof>,guard:Option<Arc<UserGuard>>}
impl Job {
    pub(in crate::pinned) fn admit(mut self,service:&Service)->Result<Self> {
        if let Intent::Set {account,user,token,change}=&self.intent {
            let mut registry=lock(&service.user_controls);registry.prune();
            let proof=registry.contact_entries.get(token).filter(|proof|proof.original.owner.owner().account_id==*account&&proof.user==*user).cloned().ok_or(Failure::Conflict)?;
            proof.original.current(&service.core,&service.stop)?;
            if !can_issue(&proof.original,user,Some(proof.membership),None,&service.core,&service.stop) {return Err(Failure::Unsupported);}
            let params=change.params(account,user,proof.membership)?;proof.original.require("contacts.set",&params)?;
            let key=(proof.original.owner.owner().plugin_id.clone(),account.clone(),user.clone());if registry.users.iter().any(|(_,id,_)|id==account)||!registry.users.insert(key.clone()) {return Err(Failure::Conflict);}
            self.guard=Some(Arc::new(UserGuard {registry:service.user_controls.clone(),key}));registry.invalidate_account(account);self.proof=Some(proof);
        }
        Ok(self)
    }
}
impl Service {
    pub(crate) async fn lookup_contact(self:&Arc<Self>,account:String,value:String,by_phone:bool)->Result<Value> {
        self.admit_sign_out_sibling(&account);
        let spelling=value.strip_prefix('@').unwrap_or(&value);
        let invalid=if by_phone {!phone(&value)}else{value.len()>256||spelling.trim().is_empty()};
        if !is_valid_id(&account)||invalid {return Err(Failure::Invalid);}
        self.admit(super::super::Job::ContactControl(Box::new(Job {intent:Intent::Lookup {account,value,by_phone},proof:None,guard:None}))).await
    }
    pub(crate) async fn set_contact(self:&Arc<Self>,account:String,user:String,token:String,change:Change)->Result<Value> {
        self.admit_sign_out_sibling(&account);
        if !is_valid_id(&account)||!valid_user(&user)||!valid_token(&token) {return Err(Failure::Invalid);}
        self.admit(super::super::Job::ContactControl(Box::new(Job {intent:Intent::Set {account,user,token,change},proof:None,guard:None}))).await
    }
    pub(in crate::pinned) async fn contact_work(self:&Arc<Self>,job:Job,life:Arc<Life>)->Result<Value> {
        let _actual_life=life.clone();
        let entered=AtomicBool::new(false);
        match AssertUnwindSafe(self.contact_execute(&job,life,&entered)).catch_unwind().await {Ok(result)=>result,Err(_) if entered.load(Ordering::SeqCst)=>Err(Failure::OutcomeUnknown),Err(_)=>Err(Failure::Internal)}
    }
    async fn contact_check(self:&Arc<Self>,proof:&ContactProof,life:Arc<Life>,guard:Option<Arc<UserGuard>>)->Result<()> {
        proof.original.control(&self.core,&self.stop)?;let binding=self.core.accounts().storage_binding_for_observation(&proof.original.owner).await?;
        let expected=proof.clone();let service=self.clone();
        self.read("contact_check",life,binding,move|db| {let _guard=guard;expected.original.control(&service.core,&service.stop)?;if let Some(source)=&expected.source {source.check(db)?;}expected.original.control(&service.core,&service.stop)}).await?;
        #[cfg(test)] self.at("contact_checked");
        proof.original.control(&self.core,&self.stop)
    }
    async fn contact_execute(self:&Arc<Self>,job:&Job,life:Arc<Life>,entered:&AtomicBool)->Result<Value> {
        match &job.intent {
            Intent::Set {account,user,change,..}=>{
                let proof=job.proof.as_ref().ok_or(Failure::Internal)?;self.contact_check(proof,life.clone(),job.guard.clone()).await?;
                let params=change.params(account,user,proof.membership)?;
                let _:Empty=self.user_call(&proof.original,"contacts.set",params,true,entered).await?;
                self.contact_check(proof,life,job.guard.clone()).await.map_err(|_|Failure::OutcomeUnknown)?;Ok(Value::Null)
            },
            Intent::Lookup {account,value,by_phone}=>self.lookup_work(account,value,*by_phone,life,entered).await,
        }
    }
    async fn lookup_work(self:&Arc<Self>,account:&str,value:&str,by_phone:bool,life:Arc<Life>,entered:&AtomicBool)->Result<Value> {
        let owner=self.core.accounts().storage_observation_for(account).await?;
        let plugin=&owner.owner().plugin_id;let caps=self.core.host().plugin_state(plugin).and_then(|state|state.capabilities().cloned()).ok_or(Failure::Unavailable)?;
        let run=self.core.host().running_account_token(plugin,account).ok_or(Failure::Unavailable)?;let original=self.user_original(owner,run,caps)?;original.current(&self.core,&self.stop)?;
        let method=if by_phone {"lookup.phone"}else{"lookup.username"};
        let params=if by_phone {serde_json::to_value(LookupPhoneParams {account_id:account.into(),phone:value.into()})}else{serde_json::to_value(LookupUsernameParams {account_id:account.into(),username:value.into()})}.map_err(|_|Failure::Invalid)?;
        original.require(method,&params)?;
        let photo=self.capture_photo(&original.owner,&original.run,&original.caps).await;
        original.current(&self.core,&self.stop)?;
        let binding=self.core.accounts().storage_binding_for_observation(&original.owner).await?;let before=original.clone();let service=self.clone();
        self.read("contact_lookup_capture",life.clone(),binding,move|_|before.current(&service.core,&service.stop)).await?;original.current(&self.core,&self.stop)?;
        // Read the known optional branch even on phone, so a contradictory
        // conversation result cannot silently become a successful not-found card.
        let result:LookupUsernameResult=self.user_call(&original,method,params,false,entered).await?;
        if result.contact.is_some()&&result.conversation.is_some()||by_phone&&result.conversation.is_some() {return Err(Failure::Unsupported);}
        let contact_value=result.contact.as_ref().map(contact).transpose()?;
        let conversation=result.conversation.map(|chat| {
            if !valid_user(&chat.id)||!matches!(chat.kind.as_str(),"group"|"channel") {return Err(Failure::Unsupported);}
            bounded(json!({"chatId":chat.id,"kind":chat.kind,"title":chat.title,"username":chat.username,"isForum":chat.is_forum}))
        }).transpose()?;
        let account=account.to_owned();bounded(json!({"accountId":account,"contact":contact_value,"conversation":conversation,"contactContext":"0".repeat(32),"botContext":"0".repeat(32),"photoContext":"0".repeat(32)}))?;
        let binding=self.core.accounts().storage_binding_for_observation(&original.owner).await?;let expected=original.clone();let service=self.clone();let registry=self.user_controls.clone();
        let answer=self.read("contact_lookup_projection",life,binding,move|db| {
            expected.current(&service.core,&service.stop)?;
            let photo_context=result.contact.as_ref().and_then(|contact|photo.as_ref().and_then(|capture|capture.issue_lookup(&service,db,contact)));
            let bot_context=result.contact.as_ref().and_then(|contact|bot_reads::issue_lookup(&service,&expected,contact));
            let context=result.contact.and_then(|contact| {
                if !can_issue(&expected,&contact.id,contact.is_contact,contact.is_deleted,&service.core,&service.stop) {return None;}
                lock(&registry).issue_contact(ContactProof {original:expected.clone(),user:contact.id,membership:contact.is_contact?,source:None,expires:Instant::now()+TTL})
            });
            let value=bounded(json!({"accountId":account,"contact":contact_value,"conversation":conversation,"contactContext":context,"botContext":bot_context,"photoContext":photo_context}))?;expected.current(&service.core,&service.stop)?;Ok(value)
        }).await?;original.current(&self.core,&self.stop)?;Ok(answer)
    }
}
#[cfg(test)]
#[path="contact_management_tests.rs"]
mod tests;
