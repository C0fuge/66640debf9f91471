//! Fresh whole-group metadata, sharing chat-settings admission and no cache writes.
use super::*;
use ch_core::host::{AccountPhase,HostError,PluginState};
use ch_protocol::{ErrorCode,common::is_valid_id,dto::Contact,events::AccountState};
use futures_util::FutureExt;
use std::panic::AssertUnwindSafe;

const READ_TEXT:usize=32*1024;
pub(super) fn bounded(raw:&Value,budget:usize)->Result<()> {if serde_json::to_vec(raw).map_err(|_|Failure::Internal)?.len()>budget {return Err(Failure::Unsupported);}Ok(())}
pub(super) fn scope(thread:&Thread)->bool {is_valid_id(&thread.account_id)&&is_valid_id(&thread.chat_id)&&!thread.chat_id.starts_with("local:")&&thread.topic_id.is_none()}
fn text(value:&str,limit:usize,nonblank:bool)->bool {!value.contains('\0')&&value.encode_utf16().count()<=limit&&(!nonblank||!value.trim().is_empty())}
#[derive(Clone,Deserialize,serde::Serialize)]
enum Kind {#[serde(rename="basicGroup")] BasicGroup,#[serde(rename="supergroup")] Supergroup,#[serde(rename="broadcast")] Broadcast}
#[derive(Clone,Deserialize)]
#[serde(deny_unknown_fields)]
struct Metadata {kind:Kind,can_edit_title:bool,can_edit_about:bool}
#[derive(Clone)]
struct Observation {title:String,about:String,metadata:Metadata}
impl Observation {
    fn capture(obs:&Conversation,target:&Target)->Option<Self> {
        let metadata:Metadata=serde_json::from_value(obs.ext.as_ref()?.get(if target.owner.plugin_id == "max" { "max" } else { "telegram" })?.get("group_metadata")?.clone()).ok()?;
        if !matches!((&metadata.kind,target.row.kind.as_str()),(Kind::BasicGroup|Kind::Supergroup,"group")|(Kind::Broadcast,"channel")) {return None;}
        let title=obs.title.as_ref()?;let about=obs.about.as_ref()?;
        if title.len()>READ_TEXT||about.len()>READ_TEXT||title.contains('\0')||about.contains('\0') {return None;}
        Some(Self {title:title.clone(),about:about.clone(),metadata})
    }
}
#[derive(Clone)]
pub(crate) struct Original {pub(crate) target:Arc<Target>,me:Contact,handshake:String,requires_chat_get:bool}
impl Original {
    pub(super) fn capture(core:&Core,target:Arc<Target>)->Result<Self> {
        Self::capture_with_chat_get(core,target,true)
    }
    // The pair preview supplies its own observation and never calls chats.get.
    pub(super) fn capture_member_ban(core:&Core,target:Arc<Target>)->Result<Self> {
        Self::capture_with_chat_get(core,target,false)
    }
    // The API1.6 admin pair supplies its own observation.
    pub(super) fn capture_member_admin(core:&Core,target:Arc<Target>)->Result<Self> {
        Self::capture_with_chat_get(core,target,false)
    }
    // API1.7 join-request list/pair supply their own observations.
    pub(super) fn capture_join_requests(core:&Core,target:Arc<Target>)->Result<Self> {
        Self::capture_with_chat_get(core,target,false)
    }
    // Photo support is checked strictly and can project an unavailable read on older runs.
    pub(crate) fn capture_group_photo(core:&Core,target:Arc<Target>)->Result<Self> {
        Self::capture_with_chat_get(core,target,false)
    }
    fn capture_with_chat_get(core:&Core,target:Arc<Target>,requires_chat_get:bool)->Result<Self> {
        if !matches!(target.row.kind.as_str(),"group"|"channel") {return Err(Failure::Unsupported);}
        let me=core.host().account(&target.owner.plugin_id,&target.owner.account_id).and_then(|row|row.me).filter(|me|is_valid_id(&me.id)).ok_or(Failure::Unavailable)?;
        let handshake=match core.host().plugin_state(&target.owner.plugin_id) {Some(PluginState::Running {api_version,..})=>api_version,_=>return Err(Failure::Unavailable)};
        let value=Self {target,me,handshake,requires_chat_get};value.live(core)?;Ok(value)
    }
    pub(super) fn self_id(&self)->&str {&self.me.id}
    pub(crate) fn live(&self,core:&Core)->Result<()> {
        self.target.live(core)?;
        let row=core.host().account(&self.target.owner.plugin_id,&self.target.owner.account_id).ok_or(Failure::Unavailable)?;
        if row.phase!=AccountPhase::Running||row.state!=AccountState::Connected||row.reconnecting||row.me.as_ref()!=Some(&self.me) {return Err(Failure::Conflict);}
        if !matches!(core.host().plugin_state(&self.target.owner.plugin_id),Some(PluginState::Running {api_version,..}) if api_version==self.handshake) {return Err(Failure::Conflict);}
        if self.requires_chat_get&&!self.target.caps.has("chat.get") {return Err(Failure::Unsupported);}Ok(())
    }
}
#[derive(Clone)]
pub(super) struct Proof {original:Original,observed:Observation,expires:Instant}
impl Proof {
    pub(super) fn account(&self)->&str {&self.original.target.thread.account_id}
    #[cfg(target_os="linux")]
    pub(super) fn thread(&self)->&Thread {&self.original.target.thread}
    pub(super) fn retained(&self)->bool {self.expires>Instant::now()&&!self.original.target.original.is_revoked()&&!self.original.target.run.is_cancelled()}
}
pub(crate) enum Change {Title(String),About(String)}
impl Change {
    fn validate(&self)->Result<()> {let valid=match self {Self::Title(v)=>text(v,128,true),Self::About(v)=>text(v,255,false)};if valid {Ok(())}else{Err(Failure::Invalid)}}
    fn allowed(&self,proof:&Proof)->bool {match self {Self::Title(v)=>proof.observed.metadata.can_edit_title&&v!=&proof.observed.title,Self::About(v)=>proof.observed.metadata.can_edit_about&&v!=&proof.observed.about}}
    fn method(&self)->&'static str {match self {Self::Title(_)=>"group.edit_title",Self::About(_)=>"group.edit_about"}}
    fn params(&self,thread:&Thread)->Value {match self {Self::Title(v)=>json!({"account_id":thread.account_id,"chat_id":thread.chat_id,"title":v}),Self::About(v)=>json!({"account_id":thread.account_id,"chat_id":thread.chat_id,"about":v})}}
}
pub(super) fn definite(error:&HostError)->bool {
    match error {
        HostError::Rpc(error)=>{
            if error.data.as_ref().is_some_and(|data|data.reason.as_deref()==Some("outcome_unknown")||data.extra.get("outcome").and_then(Value::as_str)==Some("unknown")
                ||data.extra.get("outcome_unknown").and_then(Value::as_bool)==Some(true)||data.extra.get("outcomeUnknown").and_then(Value::as_bool)==Some(true)) {return false;}
            matches!(error.code(),ErrorCode::InvalidParams|ErrorCode::InvalidRequest|ErrorCode::NotFound|ErrorCode::UnknownAccount|ErrorCode::MethodNotFound|ErrorCode::NotSupported|ErrorCode::AuthRequired|ErrorCode::Forbidden)
        },
        HostError::UnknownPlugin(_)|HostError::UnknownAccount(_)|HostError::PluginNotRunning {..}|HostError::InvalidMethod(..)=>true,
        _=>false,
    }
}
struct Job {original:Original,write:Option<Change>,expires:Instant,deadline:tokio::time::Instant}
impl Job {
    fn check(&self,core:&Core,cancel:&CancellationToken)->Result<()> {self.original.live(core)?;if self.expires<=Instant::now()||tokio::time::Instant::now()>=self.deadline||cancel.is_cancelled() {return Err(Failure::Unavailable);}Ok(())}
}
impl Service {
    fn metadata_review(&self,job:&Job,obs:Option<Observation>)->Result<Value> {
        let mut state=self.state();if state.closed||job.expires<=Instant::now() {return Err(Failure::Unavailable);}
        state.prune_group_proofs();
        let supported=job.original.target.caps.has("group.edit");let can_title=supported&&obs.as_ref().is_some_and(|obs|obs.metadata.can_edit_title);let can_about=supported&&obs.as_ref().is_some_and(|obs|obs.metadata.can_edit_about);
        let context=if (can_title||can_about)&&state.group_proof_count()<LIMIT {
            let id=token().map_err(|_|Failure::Internal)?;if state.group_token_exists(&id) {return Err(Failure::Internal);}
            state.metadata.insert(id.clone(),Proof {original:job.original.clone(),observed:obs.as_ref().ok_or(Failure::Internal)?.clone(),expires:job.expires});Some(id)
        }else{None};
        let issued=context.is_some();
        let value=json!({"thread":job.original.target.thread,"context":context,"title":obs.as_ref().map(|o|&o.title),"about":obs.as_ref().map(|o|&o.about),"kind":obs.as_ref().map(|o|&o.metadata.kind),"canEditTitle":issued&&can_title,"canEditAbout":issued&&can_about});
        bounded(&value,128*1024)?;Ok(value)
    }
}
impl App {
    pub(crate) async fn group_metadata(&self,thread:Thread,write:Option<(String,Change)>)->Result<Value> {
        self.admit_sign_out_sibling(&thread.account_id);
        let started=Instant::now();let started_async=tokio::time::Instant::now();
        if !scope(&thread) {return Err(Failure::Invalid);}
        if let Some((context,change))=&write {if context.is_empty()||context.len()>4096 {return Err(Failure::Invalid);}change.validate()?;}
        let svc=self.chat_flags.clone();let permit=svc.slots.clone().try_acquire_owned().map_err(|_|Failure::Conflict)?;
        let guard=self.action_lock(&thread).await?;
        let (account,proof)=svc.admit_account(&thread.account_id,|state| {
            if let Some((context,change))=&write {
                let proof=state.metadata.get(context).filter(|proof|proof.original.target.thread==thread).cloned().ok_or(Failure::Conflict)?;
                proof.original.live(&self.core)?;
                if proof.expires<=Instant::now()||!proof.original.target.caps.has("group.edit")||!change.allowed(&proof) {return Err(Failure::Conflict);}Ok(Some(proof))
            }else{Ok(None)}
        })?;
        let original=if let Some(proof)=&proof {proof.original.clone()}else{Original::capture(&self.core,self.chat_settings_target(thread).await?)?};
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
    let (method,params)=if let Some(change)=&job.write {if !target.caps.has("group.edit") {return Err(Failure::Unsupported);}(change.method(),change.params(&target.thread))}else{("chats.get",json!({"account_id":target.thread.account_id,"chat_id":target.thread.chat_id}))};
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
    let mut raw=raw;group_invite_link::strip_namespace(&mut raw);
    let obs=serde_json::from_value::<ChatsGetResult>(raw).map_err(|_|Failure::Internal)?.conversation;
    if obs.id!=target.thread.chat_id||obs.kind.as_str()!=target.row.kind {return Err(Failure::Conflict);}
    let observed=Observation::capture(&obs,target);
    check_db(core,job,&cancel,actual).await?;let value=svc.metadata_review(job,observed)?;job.check(core,&cancel)?;Ok(value)
}
#[cfg(test)]
#[path="group_metadata_tests.rs"]
mod tests;
