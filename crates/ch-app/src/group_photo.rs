//! Original-owned removal of one current group photo. Native owns every photo fact.
use super::group_metadata::{Original, bounded, definite, scope};
use super::*;
use futures_util::FutureExt;
use std::panic::AssertUnwindSafe;

fn compatible(api: &str) -> bool {
    ch_protocol::ApiVersion::parse(api).is_ok_and(|v| v.major == 1 && v.minor >= 7)
}
fn safe_title(title: &str) -> bool {
    title.len() <= 32 * 1024 && !title.chars().any(|c| c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
}
/// Capture actual frozen method rows and this original plugin's advertised facts.
/// Host sends InitializeParams.api_version from API_VERSION, not the manifest.
#[derive(Clone, PartialEq)]
struct Support {
    manifest: ch_protocol::manifest::Manifest,
    api: String,
    plugin_version: Option<String>,
    methods: [ch_protocol::MethodInfo; 2],
}
impl Support {
    fn capture(core: &Core, original: &Original) -> Option<Self> {
        let target = &original.target;
        if target.row.kind != "group" || !compatible(ch_protocol::API_VERSION)
            || !["chat.get", "group.photo"].iter().all(|key| {
                matches!(target.caps.get(key), Some(ch_protocol::capabilities::Flag::Bool(true)))
            })
        { return None; }
        let plugin = core.host().plugin(&target.owner.plugin_id)?;
        let manifest = plugin.info.manifest?;
        let ch_core::host::PluginState::Running {api_version, plugin_version, capabilities} = plugin.state else {return None;};
        if !compatible(&manifest.api_version) || !compatible(&api_version)
            || !Arc::ptr_eq(&target.caps, &capabilities) { return None; }
        let methods = [*ch_protocol::method("chats.get")?, *ch_protocol::method("group.edit_photo")?];
        if methods.iter().any(|m| m.direction != ch_protocol::CallDirection::CoreToPlugin)
            || methods[0].capability != Some("chat.get")
            || methods[1].capability != Some("group.photo")
        { return None; }
        Some(Self {manifest, api:api_version, plugin_version, methods})
    }
}

#[derive(Clone, Copy, PartialEq, Deserialize, serde::Serialize)]
#[serde(rename_all="lowercase")]
enum PhotoState {Present, Absent, Unavailable}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Metadata {kind:String, state:PhotoState, can_remove:bool}
#[derive(Clone)]
struct Observation {title:Option<String>, state:PhotoState, can_remove:bool}
impl Observation {
    fn capture(obs: &Conversation, target: &Target) -> Option<Self> {
        if target.row.kind != "group" { return None; }
        let meta: Metadata = serde_json::from_value(obs.ext.as_ref()?.get("telegram")?.get("group_photo")?.clone()).ok()?;
        if meta.kind != "supergroup" || (meta.can_remove && meta.state != PhotoState::Present) { return None; }
        let title = obs.title.as_ref().filter(|v| safe_title(v)).cloned();
        Some(Self {title, state:meta.state, can_remove:meta.can_remove})
    }
    fn actionable(&self, thread: &Thread) -> bool {
        self.can_remove && self.state == PhotoState::Present
            && self.title.as_deref().is_some_and(|v| !v.trim().is_empty() && v != thread.chat_id)
    }
}
#[derive(Clone)]
pub(super) struct Proof {original:Original, support:Support, observed:Observation, expires:Instant}
impl Proof {
    pub(super) fn account(&self) -> &str {&self.original.target.thread.account_id}
    #[cfg(target_os="linux")]
    pub(super) fn thread(&self)->&Thread {&self.original.target.thread}
    pub(super) fn retained(&self) -> bool {
        self.expires > Instant::now() && !self.original.target.original.is_revoked()
            && !self.original.target.run.is_cancelled()
    }
}
struct Job {original:Original, support:Option<Support>, write:bool, expires:Instant, deadline:tokio::time::Instant}
impl Job {
    fn check(&self, core: &Core, cancel: &CancellationToken) -> Result<()> {
        self.original.live(core)?;
        if self.support != Support::capture(core, &self.original) {return Err(Failure::Conflict);}
        if self.expires <= Instant::now() || tokio::time::Instant::now() >= self.deadline || cancel.is_cancelled() {
            return Err(Failure::Unavailable);
        }
        Ok(())
    }
}
// Caller loss is a permanent veto before dispatch; actual work keeps all guards.
struct Caller(CancellationToken);
impl Drop for Caller {fn drop(&mut self) {self.0.cancel();}}

impl App {
    pub(crate) async fn group_photo(&self, thread:Thread, context:Option<String>) -> Result<Value> {
        self.admit_sign_out_sibling(&thread.account_id);
        let started = Instant::now();
        let started_async = tokio::time::Instant::now();
        if !scope(&thread) || context.as_ref().is_some_and(|v| v.is_empty() || v.len() > 4096) {
            return Err(Failure::Invalid);
        }
        let svc = self.chat_flags.clone();
        let permit = svc.slots.clone().try_acquire_owned().map_err(|_| Failure::Conflict)?;
        let guard = self.action_lock(&thread).await?;
        let (account, proof) = svc.admit_account(&thread.account_id, |state| {
            if let Some(context) = &context {
                let proof = state.photo.get(context).filter(|p| p.original.target.thread == thread && p.retained()).cloned().ok_or(Failure::Conflict)?;
                proof.original.live(&self.core)?;
                if !proof.observed.actionable(&thread) || Some(proof.support.clone()) != Support::capture(&self.core, &proof.original) {
                    return Err(Failure::Conflict);
                }
                // Consume before sibling invalidation; detached facts remain valid for this job.
                state.photo.remove(context);
                Ok(Some(proof))
            } else {Ok(None)}
        })?;
        let original = if let Some(proof) = &proof {proof.original.clone()} else {
            Original::capture_group_photo(&self.core, self.chat_settings_target(thread).await?)?
        };
        if original.target.row.kind != "group" {return Err(Failure::Unsupported);}
        let support = match &proof {Some(p) => Some(p.support.clone()), None => Support::capture(&self.core, &original)};
        let expires = proof.as_ref().map_or(started + TTL, |p| p.expires);
        let deadline = (started_async + TTL).min(tokio::time::Instant::now() + expires.saturating_duration_since(Instant::now()));
        let job = Job {original, support, write:context.is_some(), expires, deadline};
        let cancel = job.original.target.run.child_token();
        job.check(&self.core, &cancel)?;
        let _caller = Caller(cancel.clone());
        let worker_cancel = cancel.clone();
        let core = self.core.clone();
        let service = svc.clone();
        let id = Arc::new(OnceLock::new());
        let tracked = id.clone();
        let is_write = job.write;
        let (send, receive) = oneshot::channel();
        {
            let mut state = svc.state();
            if state.closed {return Err(Failure::Unavailable);}
            state.tasks.retain(|task| !task.handle.is_finished());
            let handle = tokio::spawn(async move {
                let result = match core.accounts().storage_binding_for_observation(&job.original.target.original).await {
                    Ok(binding) => {
                        let actual = Arc::new(Actual {_account:account, _guard:Some(guard), _permit:permit, _binding:binding});
                        match AssertUnwindSafe(execute(&core, &service, &job, worker_cancel, tracked.clone(), actual)).catch_unwind().await {
                            Ok(value) => value,
                            Err(_) if is_write && tracked.get().is_some() => Err(Failure::OutcomeUnknown),
                            Err(_) => Err(Failure::Internal),
                        }
                    },
                    Err(error) => {drop((account, guard, permit)); Err(error.into())},
                };
                let _ = send.send(result);
            });
            state.tasks.push(Task {cancel, handle});
        }
        receive.await.map_err(|_| if is_write && id.get().is_some() {Failure::OutcomeUnknown} else {Failure::Unavailable})?
    }
}
async fn check_db(core:&Arc<Core>, job:&Job, cancel:&CancellationToken, actual:Arc<Actual>) -> Result<()> {
    job.check(core, cancel)?;
    let original = job.original.clone();
    let current = core.clone();
    let worker_cancel = cancel.clone();
    let expires = job.expires;
    let deadline = job.deadline;
    core.ingest().with_ingest(move |ingest| {
        let _actual = actual;
        original.live(&current)?;
        if expires <= Instant::now() || tokio::time::Instant::now() >= deadline || worker_cancel.is_cancelled() {return Err(Failure::Unavailable);}
        original.target.exists(ingest.db())?;
        let row = ch_db::get_account(ingest.db().conn(), &original.target.owner.account_id)?.ok_or(Failure::Unavailable)?;
        if row.label != original.target.owner.label {return Err(Failure::Conflict);}
        original.live(&current)
    }).await??;
    job.check(core, cancel)
}
async fn execute(core:&Arc<Core>, svc:&Service, job:&Job, cancel:CancellationToken, id:Arc<OnceLock<i64>>, actual:Arc<Actual>) -> Result<Value> {
    let _actual = actual.clone();
    check_db(core, job, &cancel, actual.clone()).await?;
    if job.support.is_none() {
        if job.write {return Err(Failure::Unsupported);}
        return svc.photo_review(core, job, &cancel, None);
    }
    let target = &job.original.target;
    let method = if job.write {"group.edit_photo"} else {"chats.get"};
    // Omitted path is the ONLY native removal form. Never use optional SDK defaults.
    let params = json!({"account_id":target.thread.account_id, "chat_id":target.thread.chat_id});
    job.check(core, &cancel)?;
    let call = core.host().call_raw_tracked(&target.owner.plugin_id, method, params, Some(cancel.clone()), Some(id.clone()));
    tokio::pin!(call);
    let raw = tokio::select! {biased; _ = tokio::time::sleep_until(job.deadline) => {cancel.cancel(); call.as_mut().await}, value = call.as_mut() => value};
    job.check(core, &cancel).map_err(|e| if job.write && id.get().is_some() {Failure::OutcomeUnknown} else {e})?;
    let raw = raw.map_err(|error| if job.write && id.get().is_some() && !definite(&error) {Failure::OutcomeUnknown} else {Failure::from(&error)})?;
    bounded(&raw, 1024 * 1024).map_err(|e| if job.write {Failure::OutcomeUnknown} else {e})?;
    if job.write {
        if raw.as_object().is_none_or(|object| !object.is_empty()) {return Err(Failure::OutcomeUnknown);}
        check_db(core, job, &cancel, actual).await.map_err(|_| Failure::OutcomeUnknown)?;
        return Ok(Value::Null);
    }
    let mut raw = raw;
    let _ = group_invite_link::take_namespace(&mut raw);
    let obs = serde_json::from_value::<ChatsGetResult>(raw).map_err(|_| Failure::Internal)?.conversation;
    if obs.id != target.thread.chat_id || obs.kind.as_str() != target.row.kind {return Err(Failure::Conflict);}
    let observed = Observation::capture(&obs, target);
    check_db(core, job, &cancel, actual).await?;
    svc.photo_review(core, job, &cancel, observed)
}
impl Service {
    fn photo_review(&self, core:&Core, job:&Job, cancel:&CancellationToken, observed:Option<Observation>) -> Result<Value> {
        let mut state = self.state();
        if state.closed {return Err(Failure::Unavailable);}
        job.check(core, cancel)?;
        state.prune_group_proofs();
        let context = if job.support.is_some() && observed.as_ref().is_some_and(|o| o.actionable(&job.original.target.thread)) && state.group_proof_count() < LIMIT {
            let id = token().map_err(|_| Failure::Internal)?;
            if state.group_token_exists(&id) {return Err(Failure::Internal);}
            Some(id)
        } else {None};
        let value = json!({"thread":job.original.target.thread, "context":context,
            "title":observed.as_ref().and_then(|o| o.title.as_ref()),
            "kind":observed.as_ref().map(|_| "supergroup"),
            "state":observed.as_ref().map_or(PhotoState::Unavailable, |o| o.state), "canRemove":context.is_some()});
        bounded(&value, 128 * 1024)?;
        if let Some(context) = context {
            state.photo.insert(context, Proof {original:job.original.clone(), support:job.support.clone().ok_or(Failure::Internal)?, observed:observed.ok_or(Failure::Internal)?, expires:job.expires});
        }
        Ok(value)
    }
}
#[cfg(test)]
#[path="group_photo_tests.rs"]
mod tests;
