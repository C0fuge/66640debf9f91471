//! Selected-user administrator promotion, privilege patch or demotion in the shared settings lifetime.
use super::group_metadata::{Original, bounded, definite, scope};
use super::*;
use futures_util::FutureExt;
use std::panic::AssertUnwindSafe;

fn positive_id(value: &str) -> bool {
    value
        .parse::<i64>()
        .is_ok_and(|id| id > 0 && id.to_string() == value)
}
fn safe_text(value: &str) -> bool {
    value.len() <= 32 * 1024 && !value.chars().any(char::is_control)
}
fn supported(core: &Core, original: &Original) -> bool {
    let target = &original.target;
    target.row.kind == "group"
        && ["members", "members.admin", "members.admin.preview"]
            .iter()
            .all(|key| {
                matches!(
                    target.caps.get(key),
                    Some(ch_protocol::capabilities::Flag::Bool(true))
                )
            })
        && ["members.preview_admin", "members.set_admin"]
            .iter()
            .all(|method| ch_protocol::method(method).is_some())
        && matches!(core.host().plugin_state(&target.owner.plugin_id),
            Some(ch_core::host::PluginState::Running {api_version, ..})
            if ch_protocol::ApiVersion::parse(&api_version).is_ok_and(|v| v.major == 1 && v.minor >= 6))
}
#[derive(Clone, Deserialize, serde::Serialize)]
enum Kind {
    #[serde(rename = "supergroup")]
    Supergroup,
}
/// The UI supplies a complete fixed draft, never an arbitrary native rights map.
#[derive(Clone, Deserialize, serde::Serialize, PartialEq, Debug)]
#[serde(deny_unknown_fields)]
pub(crate) struct AdminRights {
    change_info: bool,
    delete_messages: bool,
    ban_users: bool,
    invite_users: bool,
    pin_messages: bool,
    add_admins: bool,
    manage_call: bool,
    manage_topics: bool,
}
impl AdminRights {
    fn values(&self) -> [(&'static str, bool); 8] {
        [
            ("change_info", self.change_info),
            ("delete_messages", self.delete_messages),
            ("ban_users", self.ban_users),
            ("invite_users", self.invite_users),
            ("pin_messages", self.pin_messages),
            ("add_admins", self.add_admins),
            ("manage_call", self.manage_call),
            ("manage_topics", self.manage_topics),
        ]
    }
    fn within(&self, ceiling: &Self) -> bool {
        self.values()
            .iter()
            .zip(ceiling.values())
            .all(|((_, value), (_, allowed))| !*value || allowed)
    }
}
#[derive(Clone, Deserialize, serde::Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum MemberState {
    Member,
    Admin,
    Unavailable,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Observation {
    chat_id: String,
    user_id: String,
    #[serde(deserialize_with = "Option::deserialize")]
    title: Option<String>,
    #[serde(deserialize_with = "Option::deserialize")]
    user_label: Option<String>,
    #[serde(deserialize_with = "Option::deserialize")]
    kind: Option<Kind>,
    state: MemberState,
    #[serde(deserialize_with = "Option::deserialize")]
    rights: Option<AdminRights>,
    #[serde(deserialize_with = "Option::deserialize")]
    grantable: Option<AdminRights>,
    #[serde(deserialize_with = "Option::deserialize")]
    rank: Option<String>,
    can_set: bool,
    can_demote: bool,
}
impl Observation {
    fn decode(raw: Value, thread: &Thread, selected: &str) -> Result<Self> {
        bounded(&raw, 128 * 1024)?;
        let obs: Self = serde_json::from_value(raw).map_err(|_| Failure::Internal)?;
        if obs.chat_id != thread.chat_id || obs.user_id != selected {
            return Err(Failure::Conflict);
        }
        if [&obs.title, &obs.user_label, &obs.rank]
            .iter()
            .any(|text| text.as_deref().is_some_and(|v| !safe_text(v)))
            || (obs.state != MemberState::Admin && obs.rights.is_some())
            || (!obs.can_set && (obs.can_demote || obs.grantable.is_some()))
            || (obs.can_demote && (obs.state != MemberState::Admin || obs.rank.is_some()))
            || (obs.can_set
                && (obs.state == MemberState::Unavailable
                    || obs.title.as_deref().is_none_or(|v| v.trim().is_empty())
                    || obs
                        .user_label
                        .as_deref()
                        .is_none_or(|v| v.trim().is_empty() || v == selected)
                    || obs.kind.is_none()
                    || obs.grantable.is_none()
                    || (obs.state == MemberState::Member && obs.rank.is_some())
                    || (obs.state == MemberState::Admin && obs.rights.is_none())
                    || obs
                        .rights
                        .as_ref()
                        .zip(obs.grantable.as_ref())
                        .is_some_and(|(rights, ceiling)| !rights.within(ceiling))))
        {
            return Err(Failure::Internal);
        }
        Ok(obs)
    }
    fn change(&self, admin: bool, rights: Option<&AdminRights>) -> Result<Write> {
        if !self.can_set {
            return Err(Failure::Conflict);
        }
        if !admin {
            if rights.is_some()
                || !self.can_demote
                || self.state != MemberState::Admin
                || self.rank.is_some()
            {
                return Err(Failure::Conflict);
            }
            return Ok(Write {
                admin,
                rights: None,
            });
        }
        let rights = rights.ok_or(Failure::Invalid)?;
        let ceiling = self.grantable.as_ref().ok_or(Failure::Conflict)?;
        if !rights.within(ceiling) {
            return Err(Failure::Conflict);
        }
        let mut patch = serde_json::Map::new();
        match self.state {
            MemberState::Member => {
                if self.rank.is_some() || self.rights.is_some() {
                    return Err(Failure::Conflict);
                }
                for (key, value) in rights.values() {
                    patch.insert(key.into(), json!(value));
                }
                patch.insert("other".into(), json!(true));
            }
            MemberState::Admin => {
                let original = self.rights.as_ref().ok_or(Failure::Conflict)?;
                if !original.within(ceiling) {
                    return Err(Failure::Conflict);
                }
                for ((key, value), (_, before)) in
                    rights.values().into_iter().zip(original.values())
                {
                    if value != before {
                        patch.insert(key.into(), json!(value));
                    }
                }
                if patch.is_empty() {
                    return Err(Failure::Conflict);
                }
            }
            MemberState::Unavailable => return Err(Failure::Conflict),
        }
        Ok(Write {
            admin,
            rights: Some(Value::Object(patch)),
        })
    }
}
struct Write {
    admin: bool,
    rights: Option<Value>,
}
#[derive(Clone)]
pub(super) struct Proof {
    original: Original,
    observed: Observation,
    expires: Instant,
}
impl Proof {
    pub(super) fn account(&self) -> &str {
        &self.original.target.thread.account_id
    }
    #[cfg(target_os="linux")]
    pub(super) fn thread(&self)->&Thread {&self.original.target.thread}
    pub(super) fn retained(&self) -> bool {
        self.expires > Instant::now()
            && !self.original.target.original.is_revoked()
            && !self.original.target.run.is_cancelled()
    }
}
struct Job {
    original: Original,
    user_id: String,
    write: Option<Write>,
    expires: Instant,
    deadline: tokio::time::Instant,
}
impl Job {
    fn check(&self, core: &Core, cancel: &CancellationToken) -> Result<()> {
        self.original.live(core)?;
        if !supported(core, &self.original) {
            return Err(Failure::Unsupported);
        }
        if self.expires <= Instant::now()
            || tokio::time::Instant::now() >= self.deadline
            || cancel.is_cancelled()
        {
            return Err(Failure::Unavailable);
        }
        Ok(())
    }
}
// Caller loss cancels admission before dispatch, while actual work retains every guard until settlement.
struct Caller(CancellationToken);
impl Drop for Caller {
    fn drop(&mut self) {
        self.0.cancel();
    }
}
impl App {
    pub(crate) async fn group_member_admin(
        &self,
        thread: Thread,
        user_id: String,
        write: Option<(String, bool, Option<AdminRights>)>,
    ) -> Result<Value> {
        self.admit_sign_out_sibling(&thread.account_id);
        let started = Instant::now();
        let started_async = tokio::time::Instant::now();
        if !scope(&thread)
            || !positive_id(&user_id)
            || write
                .as_ref()
                .is_some_and(|(context, _, _)| context.is_empty() || context.len() > 4096)
        {
            return Err(Failure::Invalid);
        }
        let svc = self.chat_flags.clone();
        let permit = svc
            .slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| Failure::Conflict)?;
        let guard = self.action_lock(&thread).await?;
        let (account, admitted) = svc.admit_account(&thread.account_id, |state| {
            if let Some((context, admin, rights)) = &write {
                let proof = state
                    .member_admins
                    .get(context)
                    .filter(|proof| {
                        proof.original.target.thread == thread
                            && proof.observed.user_id == user_id
                            && proof.retained()
                    })
                    .cloned()
                    .ok_or(Failure::Conflict)?;
                proof.original.live(&self.core)?;
                if !supported(&self.core, &proof.original) {
                    return Err(Failure::Conflict);
                }
                let change = proof.observed.change(*admin, rights.as_ref())?;
                Ok(Some((proof, change)))
            } else {
                Ok(None)
            }
        })?;
        let (proof, change) = match admitted {
            Some((proof, change)) => (Some(proof), Some(change)),
            None => (None, None),
        };
        let original = if let Some(proof) = &proof {
            proof.original.clone()
        } else {
            Original::capture_member_admin(&self.core, self.chat_settings_target(thread).await?)?
        };
        let expires = proof.as_ref().map_or(started + TTL, |proof| proof.expires);
        let remaining = expires.saturating_duration_since(Instant::now());
        let deadline = (started_async + TTL).min(tokio::time::Instant::now() + remaining);
        let job = Job {
            original,
            user_id,
            write: change,
            expires,
            deadline,
        };
        let cancel = job.original.target.run.child_token();
        job.check(&self.core, &cancel)?;
        let _caller = Caller(cancel.clone());
        let worker_cancel = cancel.clone();
        let core = self.core.clone();
        let service = svc.clone();
        let id = Arc::new(OnceLock::new());
        let tracked = id.clone();
        let is_write = job.write.is_some();
        let (send, receive) = oneshot::channel();
        {
            let mut state = svc.state();
            if state.closed {
                return Err(Failure::Unavailable);
            }
            state.tasks.retain(|task| !task.handle.is_finished());
            let handle = tokio::spawn(async move {
                let result = match core
                    .accounts()
                    .storage_binding_for_observation(&job.original.target.original)
                    .await
                {
                    Ok(binding) => {
                        let actual = Arc::new(Actual {
                            _account: account,
                            _guard: Some(guard),
                            _permit: permit,
                            _binding: binding,
                        });
                        match AssertUnwindSafe(execute(
                            &core,
                            &service,
                            &job,
                            worker_cancel,
                            tracked.clone(),
                            actual,
                        ))
                        .catch_unwind()
                        .await
                        {
                            Ok(value) => value,
                            Err(_) if is_write && tracked.get().is_some() => {
                                Err(Failure::OutcomeUnknown)
                            }
                            Err(_) => Err(Failure::Internal),
                        }
                    }
                    Err(error) => {
                        drop((account, guard, permit));
                        Err(error.into())
                    }
                };
                let _ = send.send(result);
            });
            state.tasks.push(Task { cancel, handle });
        }
        receive.await.map_err(|_| {
            if is_write && id.get().is_some() {
                Failure::OutcomeUnknown
            } else {
                Failure::Unavailable
            }
        })?
    }
}
async fn check_db(
    core: &Arc<Core>,
    job: &Job,
    cancel: &CancellationToken,
    actual: Arc<Actual>,
) -> Result<()> {
    job.check(core, cancel)?;
    let original = job.original.clone();
    let current = core.clone();
    let worker_cancel = cancel.clone();
    let expires = job.expires;
    let deadline = job.deadline;
    core.ingest()
        .with_ingest(move |ingest| {
            let _actual = actual;
            original.live(&current)?;
            if expires <= Instant::now()
                || tokio::time::Instant::now() >= deadline
                || worker_cancel.is_cancelled()
            {
                return Err(Failure::Unavailable);
            }
            original.target.exists(ingest.db())?;
            original.live(&current)
        })
        .await??;
    job.check(core, cancel)
}
async fn execute(
    core: &Arc<Core>,
    svc: &Service,
    job: &Job,
    cancel: CancellationToken,
    id: Arc<OnceLock<i64>>,
    actual: Arc<Actual>,
) -> Result<Value> {
    let _actual = actual.clone();
    check_db(core, job, &cancel, actual.clone()).await?;
    let target = &job.original.target;
    let (method, params) = if let Some(change) = &job.write {
        let mut params = json!({"account_id":target.thread.account_id,"chat_id":target.thread.chat_id,"user_id":job.user_id,"admin":change.admin});
        if let Some(rights) = &change.rights {
            params["rights"] = rights.clone();
        }
        ("members.set_admin", params)
    } else {
        (
            "members.preview_admin",
            json!({"account_id":target.thread.account_id,"chat_id":target.thread.chat_id,"user_id":job.user_id}),
        )
    };
    job.check(core, &cancel)?;
    let call = core.host().call_raw_tracked(
        &target.owner.plugin_id,
        method,
        params,
        Some(cancel.clone()),
        Some(id.clone()),
    );
    tokio::pin!(call);
    let raw = tokio::select! { biased; _ = tokio::time::sleep_until(job.deadline) => {cancel.cancel(); call.as_mut().await}, value = call.as_mut() => value };
    let is_write = job.write.is_some();
    job.check(core, &cancel).map_err(|error| {
        if is_write && id.get().is_some() {
            Failure::OutcomeUnknown
        } else {
            error
        }
    })?;
    let raw = raw.map_err(|error| {
        if is_write && id.get().is_some() && !definite(&error) {
            Failure::OutcomeUnknown
        } else {
            Failure::from(&error)
        }
    })?;
    if is_write {
        if raw.as_object().is_none_or(|object| !object.is_empty()) {
            return Err(Failure::OutcomeUnknown);
        }
        check_db(core, job, &cancel, actual)
            .await
            .map_err(|_| Failure::OutcomeUnknown)?;
        return Ok(Value::Null);
    }
    let observed = Observation::decode(raw, &target.thread, &job.user_id)?;
    check_db(core, job, &cancel, actual).await?;
    svc.member_admin_review(core, job, &cancel, observed)
}
impl Service {
    fn member_admin_review(
        &self,
        core: &Core,
        job: &Job,
        cancel: &CancellationToken,
        observed: Observation,
    ) -> Result<Value> {
        let mut state = self.state();
        if state.closed {
            return Err(Failure::Unavailable);
        }
        job.check(core, cancel)?;
        state.prune_group_proofs();
        let context = if observed.can_set && state.group_proof_count() < LIMIT {
            let id = token().map_err(|_| Failure::Internal)?;
            if state.group_token_exists(&id) {
                return Err(Failure::Internal);
            }
            Some(id)
        } else {
            None
        };
        let value = json!({"thread":job.original.target.thread,"userId":observed.user_id,"context":context,
            "title":observed.title,"userLabel":observed.user_label,"kind":observed.kind,"state":observed.state,
            "rights":observed.rights,"grantable":if context.is_some() {observed.grantable.as_ref()} else {None},"rank":observed.rank,
            "canSet":context.is_some(),"canDemote":context.is_some() && observed.can_demote});
        bounded(&value, 128 * 1024)?;
        if let Some(context) = context {
            state.member_admins.insert(
                context,
                Proof {
                    original: job.original.clone(),
                    observed,
                    expires: job.expires,
                },
            );
        }
        Ok(value)
    }
}
#[cfg(test)]
#[path = "group_member_admin_tests.rs"]
mod tests;
