//! Transient permanent invite links; original authority and actual settings lane.
use super::*;
use super::group_metadata::{Original,bounded,scope,definite};
use futures_util::{FutureExt, StreamExt};
use sha2::{Digest,Sha256};
use std::panic::AssertUnwindSafe;

/// Conservative raw ASCII subset; preserve bytes and never navigate to validate.
fn valid_link(plugin:&str,link:&str)->bool {
    if link.len()>2048 {return false;}
    let hash=if plugin=="max" {link.strip_prefix("https://max.ru/join/")}
        else {link.strip_prefix("https://t.me/+").or_else(||link.strip_prefix("https://t.me/joinchat/"))};
    hash.is_some_and(|hash|!hash.is_empty()&&hash.bytes().all(|byte|byte.is_ascii_alphanumeric()||matches!(byte,b'_'|b'-')))
}
fn link_digest(link:&str)->String {format!("{:x}",Sha256::digest(link.as_bytes()))}
fn take_namespaces(raw:&mut Value)->(Option<Value>,Option<Value>) {
    let Some(ext)=raw.get_mut("conversation").and_then(|row|row.get_mut("ext")) else {return (None,None);};
    let telegram=ext.get_mut("telegram").and_then(Value::as_object_mut).and_then(|values|values.remove("group_invite_link"));
    let max=ext.get_mut("max").and_then(Value::as_object_mut).and_then(|values|values.remove("group_invite_link"));
    (telegram,max)
}
/// Remove bearer URLs before decoding or retaining a sibling observation.
pub(super) fn strip_namespace(raw:&mut Value) {
    let _=take_namespaces(raw);
}
fn take_namespace(raw:&mut Value,plugin:&str)->Option<Value> {
    let (telegram,max)=take_namespaces(raw);
    if plugin=="max" {max}else{telegram}
}
#[derive(Clone,Deserialize,serde::Serialize)]
enum Kind {#[serde(rename="basicGroup")] BasicGroup,#[serde(rename="supergroup")] Supergroup,#[serde(rename="broadcast")] Broadcast}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Metadata {
    kind:Kind,
    #[serde(deserialize_with="Option::deserialize")]
    link:Option<String>,
    can_reuse:bool,can_rotate:bool,
}
#[derive(Clone)]
struct Observation {title:Option<String>,kind:Kind,link:Option<String>,allowed:bool}
impl Observation {
    fn capture(obs:&Conversation,target:&Target,namespace:Option<Value>)->Option<Self> {
        let metadata:Metadata=serde_json::from_value(namespace?).ok()?;
        if !matches!((&metadata.kind,target.row.kind.as_str()),(Kind::BasicGroup|Kind::Supergroup,"group")|(Kind::Broadcast,"channel")) {return None;}
        if metadata.can_reuse!=metadata.can_rotate {return None;}
        if metadata.link.as_ref().is_some_and(|link|!valid_link(&target.owner.plugin_id,link)) {return None;}
        if metadata.can_reuse&&metadata.link.is_none() {return None;}
        let title=obs.title.as_ref().filter(|title|title.len()<=32*1024&&!title.contains('\0')).cloned();
        let visible=title.is_some()&&target.caps.has("group.invite_link");
        let allowed=metadata.can_reuse&&visible;
        Some(Self {title,kind:metadata.kind,link:if visible {metadata.link}else{None},allowed})
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ActionResult {link:String}
fn action_result(raw:Value,plugin:&str)->Result<Value> {
    bounded(&raw,128*1024).map_err(|_|Failure::OutcomeUnknown)?;
    let result:ActionResult=serde_json::from_value(raw).map_err(|_|Failure::OutcomeUnknown)?;
    if !valid_link(plugin,&result.link) {return Err(Failure::OutcomeUnknown);}
    Ok(json!({"link":result.link}))
}
#[derive(Clone)]
pub(super) struct Proof {original:Original,observed:Observation,expires:Instant}
impl Proof {
    pub(super) fn account(&self)->&str {&self.original.target.thread.account_id}
    #[cfg(target_os="linux")]
    pub(super) fn thread(&self)->&Thread {&self.original.target.thread}
    pub(super) fn retained(&self)->bool {self.expires>Instant::now()&&!self.original.target.original.is_revoked()&&!self.original.target.run.is_cancelled()}
}
struct Job {original:Original,write:Option<bool>,reviewed_digest:Option<String>,expires:Instant,deadline:tokio::time::Instant}
impl Job {
    fn check(&self,core:&Core,cancel:&CancellationToken)->Result<()> {self.original.live(core)?;if self.expires<=Instant::now()||tokio::time::Instant::now()>=self.deadline||cancel.is_cancelled() {return Err(Failure::Unavailable);}Ok(())}
}
impl Service {
    fn invite_review(self:&Arc<Self>,job:&Job,obs:Option<Observation>,core:&Arc<Core>)->Result<Value> {
        let mut state=self.state();if state.closed||job.expires<=Instant::now() {return Err(Failure::Unavailable);}
        state.prune_group_proofs();
        let allowed=obs.as_ref().is_some_and(|obs|obs.allowed);
        let context=if allowed&&state.group_proof_count()<LIMIT {
            let id=token().map_err(|_|Failure::Internal)?;
            if state.group_token_exists(&id) {return Err(Failure::Internal);}
            state.invite.insert(id.clone(),Proof {original:job.original.clone(),observed:obs.as_ref().ok_or(Failure::Internal)?.clone(),expires:job.expires});Some(id)
        }else{None};
        let issued=context.is_some();
        if issued {self.start_invite_cleaner(&mut state,core);}else{self.invite_wake.notify_one();}
        let value=json!({"thread":job.original.target.thread,"context":context,"title":obs.as_ref().and_then(|o|o.title.as_ref()),"kind":obs.as_ref().map(|o|&o.kind),"link":obs.as_ref().and_then(|o|o.link.as_ref()),"canReuse":issued,"canRotate":issued});
        bounded(&value,128*1024)?;Ok(value)
    }
    // Both secret-bearing proof families share one tracked service task.
    pub(super) fn start_invite_cleaner(self:&Arc<Self>,state:&mut State,core:&Arc<Core>) {
        if !state.invite_cleaner {
            state.invite_cleaner=true;
            let service=Arc::downgrade(self);let current=core.clone();let changes=core.subscribe();
            let cancel=CancellationToken::new();let worker_cancel=cancel.clone();
            let handle=tokio::spawn(async move {expire_proofs(service,current,changes,worker_cancel).await;});
            state.tasks.push(Task {cancel,handle});
        }
        self.invite_wake.notify_one();
    }
}
// One bounded, tracked cleanup task per service, never a timer per proof. No URL
// copies enter this task. Wake on original deadlines, replacement or lifecycle.
async fn expire_proofs(service:std::sync::Weak<Service>,core:Arc<Core>,mut changes:tokio::sync::broadcast::Receiver<ch_core::runtime::CoreChange>,cancel:CancellationToken) {
    loop {
        let Some(current)=service.upgrade() else {return;};
        let (expires,revocations)={
            let mut state=current.state();
            state.invite.retain(|_,proof|proof.retained()&&proof.original.live(&core).is_ok());
            state.join_reviews.retain(|_,proof|proof.live(&core));
            #[cfg(target_os="linux")] if core.storage_failed() {state.invalidate_clear(None);state.invalidate_leave(None,None);}
            #[cfg(target_os="linux")] let clear=state.clear_cleanup().into_iter().chain(state.leave_cleanup()).collect::<Vec<_>>();
            #[cfg(not(target_os="linux"))] let clear:Vec<(Instant,Vec<CancellationToken>)>=Vec::new();
            if core.storage_failed() {state.invalidate_account_sign_out(None,None);state.invalidate_pinned(None,None);state.invalidate_folder_rules(None,None);}
            let pinned=state.pinned_cleanup().into_iter().chain(state.folder_rules_cleanup()).chain(state.account_sign_out_cleanup()).collect::<Vec<_>>();
            let clear=clear.into_iter().chain(pinned).collect::<Vec<_>>();
            if state.closed||(state.invite.is_empty()&&state.join_reviews.is_empty()&&clear.is_empty()) {state.invite_cleaner=false;return;}
            let watches:Vec<_>=state.join_reviews.values().map(|proof| {let (deadline,tokens)=proof.cleanup_watch();(deadline,tokens.to_vec())}).chain(clear).collect();
            let expires=state.invite.values().map(|proof|proof.expires).chain(watches.iter().map(|(expires,_)|*expires)).min().expect("nonempty secret proofs");
            let revocations:futures_util::stream::FuturesUnordered<_>=watches.into_iter().flat_map(|(_,tokens)|tokens).map(|token|token.cancelled_owned()).collect();
            (expires,revocations)
        };
        let wake=current.invite_wake.clone();drop(current);
        tokio::select! {biased;
            _=cancel.cancelled()=>return,
            _=tokio::time::sleep_until(tokio::time::Instant::from_std(expires))=>{},
            _=async move {
                let mut revocations=revocations;
                if revocations.next().await.is_none() {std::future::pending::<()>().await;}
            }=>{},
            _=wake.notified()=>{},
            change=changes.recv()=>{if matches!(change,Err(tokio::sync::broadcast::error::RecvError::Closed)) {return;}},
        }
    }
}
impl App {
    pub(crate) async fn group_invite_link(&self,thread:Thread,write:Option<(String,bool)>)->Result<Value> {
        self.admit_sign_out_sibling(&thread.account_id);
        let started=Instant::now();let started_async=tokio::time::Instant::now();
        if !scope(&thread) {return Err(Failure::Invalid);}
        if write.as_ref().is_some_and(|(context, _)| context.is_empty() || context.len() > 4096) {
            return Err(Failure::Invalid);
        }
        let svc=self.chat_flags.clone();let permit=svc.slots.clone().try_acquire_owned().map_err(|_|Failure::Conflict)?;
        let guard=self.action_lock(&thread).await?;
        let (account,proof)=svc.admit_account(&thread.account_id,|state| {
            if let Some((context,_))=&write {
                let proof=state.invite.get(context).filter(|proof|proof.original.target.thread==thread).cloned().ok_or(Failure::Conflict)?;
                proof.original.live(&self.core)?;
                if proof.expires<=Instant::now()||!proof.original.target.caps.has("group.invite_link")||!proof.observed.allowed
                    ||proof.observed.link.as_ref().is_none_or(|link|!valid_link(&proof.original.target.owner.plugin_id,link)) {return Err(Failure::Conflict);}Ok(Some(proof))
            }else{Ok(None)}
        })?;
        let original=if let Some(proof)=&proof {proof.original.clone()}else{Original::capture(&self.core,self.chat_settings_target(thread).await?)?};
        let expires=proof.as_ref().map_or(started+TTL,|proof|proof.expires);let remaining=expires.saturating_duration_since(Instant::now());
        let deadline=(started_async+TTL).min(tokio::time::Instant::now()+remaining);
        let reviewed_digest=if original.target.owner.plugin_id=="max" {
            proof.as_ref().and_then(|proof|proof.observed.link.as_deref()).map(link_digest)
        }else{None};
        let job=Job {original,write:write.map(|(_,change)|change),reviewed_digest,expires,deadline};
        // Admission consumed the stored proof. Keep only the URL-free job while
        // native work drains; an original proof URL must not survive its expiry.
        drop(proof);
        let cancel=job.original.target.run.child_token();job.check(&self.core,&cancel)?;
        let worker_cancel=cancel.clone();let core=self.core.clone();let service=svc.clone();let id=Arc::new(OnceLock::new());let tracked=id.clone();let is_write=job.write.is_some();let (send,receive)=oneshot::channel();
        {
            let mut state=svc.state();if state.closed {return Err(Failure::Unavailable);}state.tasks.retain(|task|!task.handle.is_finished());
            let handle=tokio::spawn(async move {
                let result=match core.accounts().storage_binding_for_observation(&job.original.target.original).await {
                    Ok(binding)=>{
                        let actual=Arc::new(Actual {_account:account,_guard:Some(guard),_permit:permit,_binding:binding});
                        match AssertUnwindSafe(execute(&core,&service,&job,worker_cancel,tracked.clone(),actual)).catch_unwind().await {Ok(value)=>value,Err(_) if is_write&&tracked.get().is_some()=>Err(Failure::OutcomeUnknown),Err(_)=>Err(Failure::Internal)}
                    },Err(error)=>{drop((account,guard,permit));Err(error.into())},
                };
                let _=send.send(result);
            });state.tasks.push(Task {cancel,handle});
        }
        receive.await.map_err(|_|if is_write&&id.get().is_some() {Failure::OutcomeUnknown}else{Failure::Unavailable})?
    }
}
async fn check_db(core:&Arc<Core>,job:&Job,cancel:&CancellationToken,actual:Arc<Actual>)->Result<()> {
    job.check(core,cancel)?;let original=job.original.clone();let current=core.clone();let worker_cancel=cancel.clone();let expires=job.expires;let deadline=job.deadline;
    core.ingest().with_ingest(move|ingest| {
        let _actual=actual;original.live(&current)?;
        if expires<=Instant::now()||tokio::time::Instant::now()>=deadline||worker_cancel.is_cancelled() {return Err(Failure::Unavailable);}
        original.target.exists(ingest.db())?;original.live(&current)
    }).await??;job.check(core,cancel)
}
async fn execute(core:&Arc<Core>,svc:&Arc<Service>,job:&Job,cancel:CancellationToken,id:Arc<OnceLock<i64>>,actual:Arc<Actual>)->Result<Value> {
    let _actual=actual.clone();
    check_db(core,job,&cancel,actual.clone()).await?;
    let target=&job.original.target;
    let (method,params)=if let Some(revoke)=job.write {
        if !target.caps.has("group.invite_link") {return Err(Failure::Unsupported);}
        let mut params=json!({"account_id":target.thread.account_id,"chat_id":target.thread.chat_id,"revoke":revoke});
        if revoke&&target.owner.plugin_id=="max" {
            params["x-max-invite-proof"]=json!(job.reviewed_digest.as_ref().ok_or(Failure::Conflict)?);
        }
        ("group.invite_link",params)
    }else{("chats.get",json!({"account_id":target.thread.account_id,"chat_id":target.thread.chat_id}))};
    job.check(core,&cancel)?;
    let call=core.host().call_raw_tracked(&target.owner.plugin_id,method,params,Some(cancel.clone()),Some(id.clone()));tokio::pin!(call);
    let raw=tokio::select! {biased;_=tokio::time::sleep_until(job.deadline)=>{cancel.cancel();call.as_mut().await},value=call.as_mut()=>value};
    let is_write=job.write.is_some();
    job.check(core,&cancel).map_err(|error|if is_write&&id.get().is_some() {Failure::OutcomeUnknown}else{error})?;
    let raw=raw.map_err(|error|if is_write&&id.get().is_some()&&!definite(&error) {Failure::OutcomeUnknown}else{Failure::from(&error)})?;
    if is_write {
        let result=action_result(raw,&target.owner.plugin_id)?;
        if let Some(expected)=&job.reviewed_digest {
            let link=result["link"].as_str().ok_or(Failure::OutcomeUnknown)?;
            if (&link_digest(link)==expected)==job.write.unwrap_or(false) {return Err(Failure::OutcomeUnknown);}
        }
        check_db(core,job,&cancel,actual).await.map_err(|_|Failure::OutcomeUnknown)?;return Ok(result);
    }
    bounded(&raw,128*1024)?;
    let mut raw=raw;let namespace=take_namespace(&mut raw,&target.owner.plugin_id);
    let obs=serde_json::from_value::<ChatsGetResult>(raw).map_err(|_|Failure::Internal)?.conversation;
    if obs.id!=target.thread.chat_id||obs.kind.as_str()!=target.row.kind {return Err(Failure::Conflict);}
    let observed=Observation::capture(&obs,target,namespace);
    check_db(core,job,&cancel,actual).await?;let value=svc.invite_review(job,observed,core)?;job.check(core,&cancel)?;Ok(value)
}
#[cfg(test)]
#[path="group_invite_link_tests.rs"]
mod tests;
