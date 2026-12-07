//! Fresh original-owned default permissions, sharing actual chat-settings admission.
use super::*;
use super::group_metadata::{Original,bounded,scope,definite};
use futures_util::FutureExt;
use std::panic::AssertUnwindSafe;

const KEYS: [&str; 3] = ["invite_users", "pin_messages", "change_info"];
const SEND_KEYS: [&str; 14] = [
    "invite_users", "pin_messages", "change_info", "send_plain", "send_photos",
    "send_videos", "send_roundvideos", "send_audios", "send_voices", "send_docs",
    "send_sticker_group", "embed_links", "send_polls", "send_reactions",
];
type Permissions = BTreeMap<String, bool>;

fn exact_keys<'a>(values: impl IntoIterator<Item = &'a str>, expected: &[&str]) -> bool {
    let values = values.into_iter().collect::<Vec<_>>();
    values.len() == expected.len()
        && values.into_iter().collect::<BTreeSet<_>>() == expected.iter().copied().collect::<BTreeSet<_>>()
}

// Read the actual capability object. A boolean capability grants no editor.
fn keys(caps: &Capabilities) -> Option<Vec<String>> {
    let ch_protocol::capabilities::Flag::Params(params) = caps.get("group.permissions")? else { return None; };
    if params.len() != 1 { return None; }
    let values = params.get("keys")?.as_array()?;
    if !matches!(values.len(), 3 | 14) { return None; }
    let values = values.iter().map(|value| value.as_str().map(str::to_owned)).collect::<Option<Vec<_>>>()?;
    if !exact_keys(values.iter().map(String::as_str), &KEYS)
        && !exact_keys(values.iter().map(String::as_str), &SEND_KEYS) { return None; }
    Some(values)
}
fn valid_patch(patch: &Permissions) -> bool {
    !patch.is_empty() && patch.len() <= SEND_KEYS.len() && patch.keys().all(|key| SEND_KEYS.contains(&key.as_str()))
}
#[derive(Clone, Deserialize, serde::Serialize)]
enum Kind {
    #[serde(rename="basicGroup")] BasicGroup,
    #[serde(rename="supergroup")] Supergroup,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Metadata { kind: Kind, can_set: bool }
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SendingMetadata { kind: Kind, can_set: bool, writable_keys: Vec<String> }
#[derive(Clone)]
struct Observation { title: Option<String>, kind: Kind, permissions: Permissions, writable_keys: Vec<String> }
fn dependency(permissions: &Permissions) -> bool {
    permissions.get("embed_links") != Some(&true) || permissions.get("send_plain") == Some(&true)
}
fn eligible(keys: &[String], permissions: &Permissions) -> Vec<String> {
    keys.iter().filter(|key| permissions.contains_key(*key)).cloned().collect()
}
impl Observation {
    fn capture(obs: &Conversation, target: &Target) -> Option<Self> {
        if target.row.kind != "group" { return None; }
        let keys = keys(&target.caps)?;
        let namespace = obs.ext.as_ref()?.get(if target.owner.plugin_id == "max" { "max" } else { "telegram" })?.get("group_permissions")?.clone();
        let permissions = obs.permissions.as_ref()?;
        let base = exact_keys(permissions.keys().map(String::as_str), &KEYS);
        let modern = exact_keys(permissions.keys().map(String::as_str), &SEND_KEYS) && dependency(permissions);
        let (kind, writable_keys) = if keys.len() == KEYS.len() {
            if !base { return None; }
            let metadata: Metadata = serde_json::from_value(namespace).ok()?;
            (metadata.kind, if metadata.can_set { keys.clone() } else { Vec::new() })
        } else {
            if !base && !modern { return None; }
            let metadata: SendingMetadata = serde_json::from_value(namespace).ok()?;
            if metadata.can_set == metadata.writable_keys.is_empty()
                || (!metadata.writable_keys.is_empty() && metadata.writable_keys != eligible(&keys, permissions)) { return None; }
            (metadata.kind, metadata.writable_keys)
        };
        let title = obs.title.as_ref().filter(|title| title.len() <= 32*1024 && !title.contains('\0')).cloned();
        Some(Self { title, kind, permissions: permissions.clone(), writable_keys })
    }
}
#[derive(Clone)]
pub(super) struct Proof {original:Original,observed:Observation,keys:Vec<String>,expires:Instant}
impl Proof {
    fn allows(&self, patch: &Permissions) -> bool {
        if !valid_patch(patch) || self.observed.title.is_none()
            || keys(&self.original.target.caps).as_ref() != Some(&self.keys)
            || self.observed.writable_keys.is_empty()
            || self.observed.writable_keys != eligible(&self.keys, &self.observed.permissions)
            || !patch.keys().all(|key| self.observed.writable_keys.contains(key)) { return false; }
        if self.observed.permissions.len() == SEND_KEYS.len() {
            let mut resulting = self.observed.permissions.clone();
            resulting.extend(patch.clone());
            return dependency(&resulting);
        }
        true
    }
    pub(super) fn account(&self)->&str {&self.original.target.thread.account_id}
    #[cfg(target_os="linux")]
    pub(super) fn thread(&self)->&Thread {&self.original.target.thread}
    pub(super) fn retained(&self)->bool {self.expires>Instant::now()&&!self.original.target.original.is_revoked()&&!self.original.target.run.is_cancelled()}
}
struct Job {original:Original,write:Option<Permissions>,expires:Instant,deadline:tokio::time::Instant}
impl Job {
    fn check(&self,core:&Core,cancel:&CancellationToken)->Result<()> {self.original.live(core)?;if self.expires<=Instant::now()||tokio::time::Instant::now()>=self.deadline||cancel.is_cancelled() {return Err(Failure::Unavailable);}Ok(())}
}
impl Service {
    fn permissions_review(&self,job:&Job,obs:Option<Observation>)->Result<Value> {
        let mut state=self.state();if state.closed||job.expires<=Instant::now() {return Err(Failure::Unavailable);}
        state.prune_group_proofs();
        let keys=keys(&job.original.target.caps).unwrap_or_default();
        let allowed=!keys.is_empty()&&obs.as_ref().is_some_and(|obs|!obs.writable_keys.is_empty()&&obs.title.is_some());
        let context=if allowed&&state.group_proof_count()<LIMIT {
            let id=token().map_err(|_|Failure::Internal)?;
            if state.group_token_exists(&id) {return Err(Failure::Internal);}
            state.permissions.insert(id.clone(),Proof {original:job.original.clone(),observed:obs.as_ref().ok_or(Failure::Internal)?.clone(),keys:keys.clone(),expires:job.expires});Some(id)
        }else{None};
        let issued=context.is_some();
        let writable_keys=if issued {obs.as_ref().ok_or(Failure::Internal)?.writable_keys.clone()}else{Vec::new()};
        let value=json!({"thread":job.original.target.thread,"context":context,"title":obs.as_ref().and_then(|o|o.title.as_ref()),"kind":obs.as_ref().map(|o|&o.kind),"permissions":obs.as_ref().map(|o|&o.permissions),"keys":keys,"writableKeys":writable_keys,"canSet":issued});
        bounded(&value,128*1024)?;Ok(value)
    }
}
impl App {
    pub(crate) async fn group_permissions(&self,thread:Thread,write:Option<(String,Permissions)>)->Result<Value> {
        self.admit_sign_out_sibling(&thread.account_id);
        let started=Instant::now();let started_async=tokio::time::Instant::now();
        if !scope(&thread) {return Err(Failure::Invalid);}
        if let Some((context,change))=&write {
            if context.is_empty()||context.len()>4096 {return Err(Failure::Invalid);}
            if !valid_patch(change) {return Err(Failure::Invalid);}
        }
        let svc=self.chat_flags.clone();let permit=svc.slots.clone().try_acquire_owned().map_err(|_|Failure::Conflict)?;
        let guard=self.action_lock(&thread).await?;
        let (account,proof)=svc.admit_account(&thread.account_id,|state| {
            if let Some((context,change))=&write {
                let proof=state.permissions.get(context).filter(|proof|proof.original.target.thread==thread).cloned().ok_or(Failure::Conflict)?;
                proof.original.live(&self.core)?;
                if proof.expires<=Instant::now()||!proof.allows(change) {return Err(Failure::Conflict);}Ok(Some(proof))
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
    let (method,params)=if let Some(patch)=&job.write {if keys(&target.caps).is_none()||!valid_patch(patch) {return Err(Failure::Unsupported);}("group.set_permissions",json!({"account_id":target.thread.account_id,"chat_id":target.thread.chat_id,"permissions":patch}))}else{("chats.get",json!({"account_id":target.thread.account_id,"chat_id":target.thread.chat_id}))};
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
    check_db(core,job,&cancel,actual).await?;let value=svc.permissions_review(job,observed)?;job.check(core,&cancel)?;Ok(value)
}
#[cfg(test)]
#[path="group_permissions_tests.rs"]
mod tests;
