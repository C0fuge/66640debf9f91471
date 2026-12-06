//! Fresh whole-supergroup slow mode, sharing actual chat-settings admission.
use super::*;
use super::group_metadata::{Original,bounded,scope,definite};
use futures_util::FutureExt;
use std::panic::AssertUnwindSafe;

// Validate the captured advertised object, never synthesize choices for a bool cap.
fn choices(caps:&Capabilities)->Option<Vec<u64>> {
    let ch_protocol::capabilities::Flag::Params(params)=caps.get("group.slow_mode")? else {return None;};
    let values=params.get("choices")?.as_array()?;
    if values.len()!=8 {return None;}
    let values=values.iter().map(Value::as_u64).collect::<Option<Vec<_>>>()?;
    let mut sorted=values.clone();sorted.sort_unstable();
    if sorted!=[0,5,10,30,60,300,900,3600] {return None;}
    Some(values)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Metadata {kind:String,can_set:bool}
#[derive(Clone)]
struct Observation {title:Option<String>,seconds:u64,can_set:bool}
impl Observation {
    fn capture(obs:&Conversation,target:&Target)->Option<Self> {
        if target.row.kind!="group" {return None;}
        let metadata:Metadata=serde_json::from_value(obs.ext.as_ref()?.get("telegram")?.get("group_slow_mode")?.clone()).ok()?;
        if metadata.kind!="supergroup" {return None;}
        let seconds=obs.slow_mode_seconds.filter(|seconds|*seconds<=i32::MAX as u64)?;
        let title=obs.title.as_ref().filter(|title|title.len()<=32*1024&&!title.contains('\0')).cloned();
        Some(Self {title,seconds,can_set:metadata.can_set})
    }
}
#[derive(Clone)]
pub(super) struct Proof {original:Original,observed:Observation,choices:Vec<u64>,expires:Instant}
impl Proof {
    pub(super) fn account(&self)->&str {&self.original.target.thread.account_id}
    #[cfg(target_os="linux")]
    pub(super) fn thread(&self)->&Thread {&self.original.target.thread}
    pub(super) fn retained(&self)->bool {self.expires>Instant::now()&&!self.original.target.original.is_revoked()&&!self.original.target.run.is_cancelled()}
}
struct Job {original:Original,write:Option<u64>,expires:Instant,deadline:tokio::time::Instant}
impl Job {
    fn check(&self,core:&Core,cancel:&CancellationToken)->Result<()> {self.original.live(core)?;if self.expires<=Instant::now()||tokio::time::Instant::now()>=self.deadline||cancel.is_cancelled() {return Err(Failure::Unavailable);}Ok(())}
}
impl Service {
    fn slow_mode_review(&self,job:&Job,obs:Option<Observation>)->Result<Value> {
        let mut state=self.state();if state.closed||job.expires<=Instant::now() {return Err(Failure::Unavailable);}
        state.prune_group_proofs();
        let choices=choices(&job.original.target.caps).unwrap_or_default();
        let allowed=!choices.is_empty()&&obs.as_ref().is_some_and(|obs|obs.can_set&&obs.title.is_some());
        let context=if allowed&&state.group_proof_count()<LIMIT {
            let id=token().map_err(|_|Failure::Internal)?;
            if state.group_token_exists(&id) {return Err(Failure::Internal);}
            state.slow_mode.insert(id.clone(),Proof {original:job.original.clone(),observed:obs.as_ref().ok_or(Failure::Internal)?.clone(),choices:choices.clone(),expires:job.expires});Some(id)
        }else{None};
        let issued=context.is_some();
        let value=json!({"thread":job.original.target.thread,"context":context,"title":obs.as_ref().and_then(|o|o.title.as_ref()),"seconds":obs.as_ref().map(|o|o.seconds),"choices":choices,"canSet":issued});
        bounded(&value,128*1024)?;Ok(value)
    }
}
impl App {
    pub(crate) async fn group_slow_mode(&self,thread:Thread,write:Option<(String,u64)>)->Result<Value> {
        self.admit_sign_out_sibling(&thread.account_id);
        let started=Instant::now();let started_async=tokio::time::Instant::now();
        if !scope(&thread) {return Err(Failure::Invalid);}
        if let Some((context,change))=&write {
            if context.is_empty()||context.len()>4096 {return Err(Failure::Invalid);}
            if *change>i32::MAX as u64 {return Err(Failure::Invalid);}
        }
        let svc=self.chat_flags.clone();let permit=svc.slots.clone().try_acquire_owned().map_err(|_|Failure::Conflict)?;
        let guard=self.action_lock(&thread).await?;
        let (account,proof)=svc.admit_account(&thread.account_id,|state| {
            if let Some((context,change))=&write {
                let proof=state.slow_mode.get(context).filter(|proof|proof.original.target.thread==thread).cloned().ok_or(Failure::Conflict)?;
                proof.original.live(&self.core)?;
                if proof.expires<=Instant::now()||!proof.choices.contains(change)||choices(&proof.original.target.caps).as_ref()!=Some(&proof.choices)||!proof.observed.can_set||proof.observed.seconds==*change {return Err(Failure::Conflict);}Ok(Some(proof))
            }else{Ok(None)}
        })?;
        let original=if let Some(proof)=&proof {proof.original.clone()}else{Original::capture(&self.core,self.chat_settings_target(thread).await?)?};
        if original.target.row.kind!="group" {return Err(Failure::Unsupported);}
        let expires=proof.as_ref().map_or(started+TTL,|proof|proof.expires);let remaining=expires.saturating_duration_since(Instant::now());
        let deadline=(started_async+TTL).min(tokio::time::Instant::now()+remaining);
        let job=Job {original,write:write.map(|(_,change)|change),expires,deadline};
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
async fn execute(core:&Arc<Core>,svc:&Service,job:&Job,cancel:CancellationToken,id:Arc<OnceLock<i64>>,actual:Arc<Actual>)->Result<Value> {
    let _actual=actual.clone();
    check_db(core,job,&cancel,actual.clone()).await?;
    let target=&job.original.target;
    let (method,params)=if let Some(seconds)=&job.write {if !choices(&target.caps).is_some_and(|values|values.contains(seconds)) {return Err(Failure::Unsupported);}("group.set_slow_mode",json!({"account_id":target.thread.account_id,"chat_id":target.thread.chat_id,"seconds":seconds}))}else{("chats.get",json!({"account_id":target.thread.account_id,"chat_id":target.thread.chat_id}))};
    job.check(core,&cancel)?;
    let call=core.host().call_raw_tracked(&target.owner.plugin_id,method,params,Some(cancel.clone()),Some(id.clone()));tokio::pin!(call);
    let raw=tokio::select! {biased;_=tokio::time::sleep_until(job.deadline)=>{cancel.cancel();call.as_mut().await},value=call.as_mut()=>value};
    let is_write=job.write.is_some();
    job.check(core,&cancel).map_err(|error|if is_write&&id.get().is_some() {Failure::OutcomeUnknown}else{error})?;
    let raw=raw.map_err(|error|if is_write&&id.get().is_some()&&!definite(&error) {Failure::OutcomeUnknown}else{Failure::from(&error)})?;
    bounded(&raw,1024*1024).map_err(|error|if is_write {Failure::OutcomeUnknown}else{error})?;
    if is_write {
        if raw.as_object().is_none_or(|value|!value.is_empty()) {return Err(Failure::OutcomeUnknown);}
        check_db(core,job,&cancel,actual).await.map_err(|_|Failure::OutcomeUnknown)?;return Ok(Value::Null);
    }
    let mut raw=raw;let _=group_invite_link::take_namespace(&mut raw);
    let obs=serde_json::from_value::<ChatsGetResult>(raw).map_err(|_|Failure::Internal)?.conversation;
    if obs.id!=target.thread.chat_id||obs.kind.as_str()!=target.row.kind {return Err(Failure::Conflict);}
    let observed=Observation::capture(&obs,target);
    check_db(core,job,&cancel,actual).await?;let value=svc.slow_mode_review(job,observed)?;job.check(core,&cancel)?;Ok(value)
}
#[cfg(test)]
#[path="group_slow_mode_tests.rs"]
mod tests;
