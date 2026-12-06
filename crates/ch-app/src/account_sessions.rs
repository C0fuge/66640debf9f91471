//! Original-owned authorization metadata and one-use account termination controls.
use super::*;
use ch_core::host::AccountPhase;
use ch_protocol::{Empty,dto::Session,events::AccountState,methods::{SessionsListParams,SessionsListResult,SessionsTerminateParams}};
use serde::de::DeserializeOwned;
use std::{collections::BTreeMap,sync::atomic::{AtomicBool,Ordering},time::{Duration,Instant}};
const CONTEXTS:usize=128;
const TTL:Duration=Duration::from_secs(300);
const BUDGET:usize=128*1024;
fn lock<T>(value:&Mutex<T>)->std::sync::MutexGuard<'_,T> {value.lock().unwrap_or_else(std::sync::PoisonError::into_inner)}
fn token()->Result<String> {let mut bytes=[0u8;16];getrandom::fill(&mut bytes).map_err(|_|Failure::Internal)?;Ok(bytes.iter().map(|byte|format!("{byte:02x}")).collect())}
fn valid_context(value:&str)->bool {!value.is_empty()&&value.len()<=4096}
fn bounded(value:Value)->Result<Value> {if serde_json::to_vec(&value).map_err(|_|Failure::Internal)?.len()>BUDGET {Err(Failure::Unsupported)}else{Ok(value)}}
fn me(core:&Core,owner:&AccountStorageObservation)->Option<String> {core.host().account(&owner.owner().plugin_id,&owner.owner().account_id)?.me.map(|me|me.id).filter(|id|is_valid_id(id))}
struct Scope {revoke:CancellationToken}
#[derive(Clone)]
struct Original {owner:AccountStorageObservation,run:CancellationToken,caps:Arc<Capabilities>,me:Option<String>,scope:Arc<Scope>}
impl Original {
    fn control(&self,service:&Service)->Result<()> {
        if service.core.storage_failed() {return Err(Failure::StorageUnavailable);}
        if service.stop.is_cancelled()||self.owner.is_revoked()||self.run.is_cancelled() {return Err(Failure::Unavailable);}
        let owner=self.owner.owner();let info=service.core.host().account(&owner.plugin_id,&owner.account_id).ok_or(Failure::Unavailable)?;
        if info.phase!=AccountPhase::Running||info.state!=AccountState::Connected||info.reconnecting {return Err(Failure::Unavailable);}
        let caps=service.core.host().plugin_state(&owner.plugin_id).and_then(|state|state.capabilities().cloned()).ok_or(Failure::Unavailable)?;
        if !Arc::ptr_eq(&caps,&self.caps)||me(&service.core,&self.owner)!=self.me {return Err(Failure::Conflict);}
        if !caps.has("sessions") {return Err(Failure::Unsupported);}Ok(())
    }
    fn current(&self,service:&Service)->Result<()> {if self.scope.revoke.is_cancelled() {return Err(Failure::Conflict);}self.control(service)}
    fn require(&self,method:&str,params:&Value)->Result<()> {let method=ch_protocol::method(method).ok_or(Failure::Internal)?;
        if method.capability.is_some_and(|key|!self.caps.has(key))||method.missing_capabilities(params,|key|self.caps.has(key)).next().is_some() {return Err(Failure::Unsupported);}Ok(())}
}
#[derive(Clone)]
struct Proof {original:Original,issued:BTreeMap<String,bool>,expires:Instant}
type AccountKey=(String,String);
#[derive(Default)]
pub(super) struct Controls {entries:BTreeMap<String,Proof>,scopes:BTreeMap<String,Arc<Scope>>,writing:BTreeSet<AccountKey>}
impl Controls {
    pub(super) fn close(&mut self) {for scope in self.scopes.values() {scope.revoke.cancel();}self.entries.clear();self.scopes.clear();}
    fn prune(&mut self) {let now=Instant::now();self.entries.retain(|_,proof|proof.expires>now&&!proof.original.owner.is_revoked()&&!proof.original.run.is_cancelled()&&!proof.original.scope.revoke.is_cancelled());self.scopes.retain(|_,scope|Arc::strong_count(scope)>1);}
    fn scope(&mut self,account:&str)->Arc<Scope> {self.prune();self.scopes.entry(account.into()).or_insert_with(||Arc::new(Scope {revoke:CancellationToken::new()})).clone()}
    fn busy(&self,account:&str)->bool {self.writing.iter().any(|(_,id)|id==account)}
    fn revoke(&mut self,account:&str) {if let Some(scope)=self.scopes.remove(account) {scope.revoke.cancel();}self.entries.retain(|_,proof|proof.original.owner.owner().account_id!=account);}
    fn issue(&mut self,proof:Proof)->Option<String> {self.prune();if self.entries.len()>=CONTEXTS||self.busy(&proof.original.owner.owner().account_id) {return None;}let token=token().ok()?;if self.entries.contains_key(&token) {return None;}self.entries.insert(token.clone(),proof);Some(token)}
}
struct WriteGuard {controls:Arc<Mutex<Controls>>,key:AccountKey}
impl Drop for WriteGuard {fn drop(&mut self) {lock(&self.controls).writing.remove(&self.key);}}
enum Intent {List {account:String,scope:Option<Arc<Scope>>},Terminate {account:String,context:String,target:Option<String>}}
pub(super) struct Job {intent:Intent,proof:Option<Proof>,guard:Option<Arc<WriteGuard>>}
impl Job {
    pub(super) fn admit(mut self,service:&Service)->Result<Self> {
        let mut controls=lock(&service.account_sessions);controls.prune();
        match &mut self.intent {
            Intent::List {account,scope}=>{if controls.busy(account) {return Err(Failure::Conflict);}*scope=Some(controls.scope(account));},
            Intent::Terminate {account,context,target}=>{
                let proof=controls.entries.get(context).filter(|proof|proof.original.owner.owner().account_id==*account).cloned().ok_or(Failure::Conflict)?;proof.original.current(service)?;
                if proof.original.me.is_none() {return Err(Failure::Unsupported);}
                if let Some(id)=target&&proof.issued.get(id)!=Some(&false) {return Err(Failure::Invalid);}
                let params=serde_json::to_value(SessionsTerminateParams {account_id:account.clone(),session_id:target.clone()}).map_err(|_|Failure::Invalid)?;proof.original.require("sessions.terminate",&params)?;
                let key=(proof.original.owner.owner().plugin_id.clone(),account.clone());if !controls.writing.insert(key.clone()) {return Err(Failure::Conflict);}
                self.guard=Some(Arc::new(WriteGuard {controls:service.account_sessions.clone(),key}));controls.revoke(account);self.proof=Some(proof);
            },
        }
        Ok(self)
    }
}
fn project(row:Session)->Result<Value> {
    if !is_valid_id(&row.id)||[&row.device,&row.platform,&row.app].iter().any(|value|value.len()>4096)
        ||[&row.ip,&row.country,&row.location].iter().any(|value|value.as_ref().is_some_and(|value|value.len()>4096)) {return Err(Failure::Unsupported);}
    bounded(json!({"sessionId":row.id,"device":row.device,"platform":row.platform,"app":row.app,"ip":row.ip,"country":row.country,"location":row.location,
        "createdAt":row.created_at.map(|time|time.unix_millis().to_string()),"activeAt":row.active_at.map(|time|time.unix_millis().to_string()),"current":row.current,"official":row.official}))
}
impl Service {
    pub(crate) async fn list_account_sessions(self:&Arc<Self>,account:String)->Result<Value> {
        self.admit_sign_out_sibling(&account);
        if !is_valid_id(&account) {return Err(Failure::Invalid);}
        self.admit(super::Job::AccountSessions(Box::new(Job {intent:Intent::List {account,scope:None},proof:None,guard:None}))).await
    }
    pub(crate) async fn terminate_account_sessions(self:&Arc<Self>,account:String,context:String,target:Option<String>)->Result<Value> {
        self.admit_sign_out_sibling(&account);
        if !is_valid_id(&account)||!valid_context(&context)||target.as_deref().is_some_and(|id|!is_valid_id(id)) {return Err(Failure::Invalid);}
        self.admit(super::Job::AccountSessions(Box::new(Job {intent:Intent::Terminate {account,context,target},proof:None,guard:None}))).await
    }
    async fn session_check(self:&Arc<Self>,original:&Original,life:Arc<Life>,guard:Option<Arc<WriteGuard>>,write:bool)->Result<()> {
        if write {original.control(self)?;}else{original.current(self)?;}
        let binding=self.core.accounts().storage_binding_for_observation(&original.owner).await?;let expected=original.clone();let service=self.clone();
        self.read("account_sessions_check",life,binding,move|_| {let _guard=guard;if write {expected.control(&service)}else{expected.current(&service)}}).await?;
        #[cfg(test)] self.at("account_sessions_checked");
        if write {original.control(self)}else{original.current(self)}
    }
    async fn session_call<P:serde::Serialize,R:DeserializeOwned>(&self,original:&Original,method:&'static str,params:P,write:bool,entered:&AtomicBool)->Result<R> {
        if write {original.control(self)?;}else{original.current(self)?;}
        let params=serde_json::to_value(params).map_err(|_|Failure::Invalid)?;original.require(method,&params)?;
        if write {entered.store(true,Ordering::SeqCst);}
        let cancel=original.run.child_token();let call=self.core.host().call_raw(&original.owner.owner().plugin_id,method,params,Some(cancel.clone()));tokio::pin!(call);
        let value=tokio::select! {biased;_=self.stop.cancelled()=>{cancel.cancel();call.as_mut().await},result=call.as_mut()=>result}
            .map_err(|error|if write&&!ordinary_actions::definite(&error) {Failure::OutcomeUnknown}else{Failure::from(&error)})?;
        #[cfg(test)] self.at("account_sessions_reply");
        let control=if write {original.control(self)}else{original.current(self)};control.map_err(|error|if write {Failure::OutcomeUnknown}else{error})?;
        if write&&!value.is_object() {return Err(Failure::OutcomeUnknown);}
        serde_json::from_value(value).map_err(|_|if write {Failure::OutcomeUnknown}else{Failure::Internal})
    }
    pub(super) async fn account_sessions_work(self:&Arc<Self>,job:Job,life:Arc<Life>)->Result<Value> {
        let _actual_life=life.clone();let entered=AtomicBool::new(false);
        match AssertUnwindSafe(self.account_sessions_execute(&job,life,&entered)).catch_unwind().await {Ok(value)=>value,Err(_) if entered.load(Ordering::SeqCst)=>Err(Failure::OutcomeUnknown),Err(_)=>Err(Failure::Internal)}
    }
    async fn account_sessions_execute(self:&Arc<Self>,job:&Job,life:Arc<Life>,entered:&AtomicBool)->Result<Value> {
        match &job.intent {
            Intent::Terminate {account,target,..}=>{
                let proof=job.proof.as_ref().ok_or(Failure::Internal)?;self.session_check(&proof.original,life.clone(),job.guard.clone(),true).await?;
                let _:Empty=self.session_call(&proof.original,"sessions.terminate",SessionsTerminateParams {account_id:account.clone(),session_id:target.clone()},true,entered).await?;
                self.session_check(&proof.original,life,job.guard.clone(),true).await.map_err(|_|Failure::OutcomeUnknown)?;Ok(Value::Null)
            },
            Intent::List {account,scope}=>{
                let scope=scope.as_ref().ok_or(Failure::Internal)?.clone();if scope.revoke.is_cancelled() {return Err(Failure::Conflict);}
                let owner=self.core.accounts().storage_observation_for(account).await?;let plugin=&owner.owner().plugin_id;
                let caps=self.core.host().plugin_state(plugin).and_then(|state|state.capabilities().cloned()).ok_or(Failure::Unavailable)?;
                let run=self.core.host().running_account_token(plugin,account).ok_or(Failure::Unavailable)?;
                let original=Original {me:me(&self.core,&owner),owner,run,caps,scope};original.current(self)?;
                self.session_check(&original,life.clone(),None,false).await?;
                let result:SessionsListResult=self.session_call(&original,"sessions.list",SessionsListParams {account_id:account.clone()},false,entered).await?;
                if result.sessions.is_empty()||result.sessions.len()>256 {return Err(Failure::Internal);}
                let mut issued=BTreeMap::new();let mut items=Vec::new();let mut current=0;
                for row in result.sessions {
                    if issued.insert(row.id.clone(),row.current).is_some() {return Err(Failure::Internal);}
                    if row.current {current+=1;}
                    items.push(project(row)?);
                }
                if current!=1 {return Err(Failure::Internal);}
                bounded(json!({"accountId":account,"items":items,"sessionContext":"0".repeat(32)}))?;
                let binding=self.core.accounts().storage_binding_for_observation(&original.owner).await?;let expected=original.clone();let service=self.clone();let controls=self.account_sessions.clone();let account=account.clone();
                let answer=self.read("account_sessions_projection",life,binding,move|_| {
                    expected.current(&service)?;
                    let context=if expected.me.is_some() {lock(&controls).issue(Proof {original:expected.clone(),issued,expires:Instant::now()+TTL})}else{None};
                    let value=bounded(json!({"accountId":account,"items":items,"sessionContext":context}))?;expected.current(&service)?;Ok(value)
                }).await?;original.current(self)?;Ok(answer)
            },
        }
    }
}
#[cfg(test)]
#[path="account_sessions_tests.rs"]
mod tests;
