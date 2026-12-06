//! One explicitly selected original contact, using the existing settings lifetime.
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
    value.len() <= 32 * 1024 && !value.trim().is_empty() && !value.chars().any(char::is_control)
}
fn supported(core: &Core, original: &Original) -> bool {
    let target = &original.target;
    target.row.kind == "group"
        && [
            "contacts.list",
            "members",
            "members.invite",
            "members.invite.preview",
        ]
        .iter()
        .all(|key| {
            matches!(
                target.caps.get(key),
                Some(ch_protocol::capabilities::Flag::Bool(true))
            )
        })
        && ["contacts.list", "members.preview_invite", "members.invite"]
            .iter()
            .all(|method| ch_protocol::method(method).is_some())
        && matches!(core.host().plugin_state(&target.owner.plugin_id),
            Some(ch_core::host::PluginState::Running {api_version, ..})
            if ch_protocol::ApiVersion::parse(&api_version).is_ok_and(|v| v.major == 1 && v.minor >= 4))
}
#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct Candidate {
    user_id: String,
    label: String,
    username: Option<String>,
}
// Read only the fields needed for a literal choice. Never retain the contact DTO,
// ext, presence, bio or phone, and never turn missing flags into false.
fn candidates(raw: Value, self_id: &str) -> Result<Vec<Candidate>> {
    bounded(&raw, 1024 * 1024)?;
    let object = raw.as_object().ok_or(Failure::Internal)?;
    if object
        .get("next_cursor")
        .is_some_and(|cursor| !cursor.is_null())
    {
        return Err(Failure::Unsupported);
    }
    let rows = object
        .get("contacts")
        .and_then(Value::as_array)
        .ok_or(Failure::Internal)?;
    if rows.len() > 256 {
        return Err(Failure::Unsupported);
    }
    let mut ids = BTreeSet::new();
    let mut result = Vec::new();
    for row in rows {
        let row = row.as_object().ok_or(Failure::Internal)?;
        let id = row
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| positive_id(id))
            .ok_or(Failure::Unsupported)?;
        // Validate the complete source bounds before filtering known-safe rows;
        // a malformed identity or over-bound name cannot issue a partial proof.
        for field in ["display_name", "first_name", "last_name", "username"] {
            if row
                .get(field)
                .and_then(Value::as_str)
                .is_some_and(|text| text.len() > 32 * 1024)
            {
                return Err(Failure::Unsupported);
            }
        }
        if !ids.insert(id) {
            return Err(Failure::Unsupported);
        }
        if id == self_id
            || row.get("is_contact") != Some(&Value::Bool(true))
            || row.get("is_bot") != Some(&Value::Bool(false))
            || row.get("is_deleted") != Some(&Value::Bool(false))
        {
            continue;
        }
        let mut names = Vec::new();
        let mut malformed = false;
        for field in ["display_name", "first_name", "last_name", "username"] {
            match row.get(field) {
                None | Some(Value::Null) => names.push(None),
                Some(Value::String(value)) if value.is_empty() || safe_text(value) => {
                    names.push(Some(value.clone()))
                }
                _ => {
                    malformed = true;
                    break;
                }
            }
        }
        if malformed {
            continue;
        }
        let label = names[0]
            .clone()
            .filter(|name| safe_text(name))
            .unwrap_or_else(|| {
                names[1..3]
                    .iter()
                    .flatten()
                    .filter(|name| !name.is_empty())
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(" ")
            });
        if !safe_text(&label) || label == id {
            continue;
        }
        result.push(Candidate {
            user_id: id.into(),
            label,
            username: names[3].clone().filter(|name| !name.is_empty()),
        });
    }
    bounded(&json!({"items":result}), 128 * 1024)?;
    Ok(result)
}
#[derive(Clone, Deserialize, serde::Serialize)]
enum Kind {
    #[serde(rename = "basicGroup")]
    BasicGroup,
    #[serde(rename = "supergroup")]
    Supergroup,
}
#[derive(Clone, Deserialize, serde::Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Eligibility {
    Eligible,
    AlreadyMember,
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
    eligibility: Eligibility,
    can_invite: bool,
}
impl Observation {
    fn decode(raw: Value, thread: &Thread, selected: &str) -> Result<Self> {
        bounded(&raw, 128 * 1024)?;
        let obs: Self = serde_json::from_value(raw).map_err(|_| Failure::Internal)?;
        if obs.chat_id != thread.chat_id || obs.user_id != selected {
            return Err(Failure::Conflict);
        }
        if obs.title.as_deref().is_some_and(|v| !safe_text(v))
            || obs
                .user_label
                .as_deref()
                .is_some_and(|v| !safe_text(v) || v == selected)
            || obs.can_invite != (obs.eligibility == Eligibility::Eligible)
            || (obs.can_invite
                && (obs.title.is_none() || obs.user_label.is_none() || obs.kind.is_none()))
        {
            return Err(Failure::Internal);
        }
        Ok(obs)
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InviteResult {
    failed: Vec<String>,
}
fn added(raw: Value, user_id: &str) -> Result<Value> {
    bounded(&raw, 128 * 1024).map_err(|_| Failure::OutcomeUnknown)?;
    let result: InviteResult = serde_json::from_value(raw).map_err(|_| Failure::OutcomeUnknown)?;
    match result.failed.as_slice() {
        [] => Ok(json!({"added":true})),
        [failed] if failed == user_id => Ok(json!({"added":false})),
        _ => Err(Failure::OutcomeUnknown),
    }
}
#[derive(Clone)]
pub(super) struct Choice {
    original: Original,
    items: Arc<Vec<Candidate>>,
    expires: Instant,
}
#[derive(Clone)]
pub(super) struct Proof {
    original: Original,
    selected: Candidate,
    observed: Observation,
    expires: Instant,
}
macro_rules! retained {
    ($kind:ty) => {
        impl $kind {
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
    };
}
retained!(Choice);
retained!(Proof);
pub(crate) enum Operation {
    Choices,
    Preview { context: String, user_id: String },
    Invite { context: String, user_id: String },
}
impl Operation {
    fn write(&self) -> bool {
        matches!(self, Self::Invite { .. })
    }
    fn selection(&self) -> Option<(&str, &str)> {
        match self {
            Self::Choices => None,
            Self::Preview { context, user_id } | Self::Invite { context, user_id } => {
                Some((context, user_id))
            }
        }
    }
}
struct Job {
    original: Original,
    selected: Option<Candidate>,
    operation: Operation,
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
// Caller loss prevents a not-yet-dispatched operation. The tracked worker still
// owns actual admission and its storage binding until the Host call settles.
struct Caller(CancellationToken);
impl Drop for Caller {
    fn drop(&mut self) {
        self.0.cancel();
    }
}
impl App {
    pub(crate) async fn group_member_invite(
        &self,
        thread: Thread,
        operation: Operation,
    ) -> Result<Value> {
        self.admit_sign_out_sibling(&thread.account_id);
        let started = Instant::now();
        let started_async = tokio::time::Instant::now();
        if !scope(&thread)
            || operation.selection().is_some_and(|(context, id)| {
                context.is_empty() || context.len() > 4096 || !positive_id(id)
            })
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
        let (account, captured) =
            svc.admit_account(&thread.account_id, |state| match &operation {
                Operation::Choices => Ok(None),
                Operation::Preview { context, user_id } => {
                    let choice = state
                        .member_choices
                        .get(context)
                        .filter(|c| c.original.target.thread == thread && c.retained())
                        .ok_or(Failure::Conflict)?;
                    choice.original.live(&self.core)?;
                    if !supported(&self.core, &choice.original) {
                        return Err(Failure::Conflict);
                    }
                    let selected = choice
                        .items
                        .iter()
                        .find(|item| item.user_id == *user_id)
                        .cloned()
                        .ok_or(Failure::Conflict)?;
                    Ok(Some((
                        choice.original.clone(),
                        started + TTL,
                        Some(selected),
                    )))
                }
                Operation::Invite { context, user_id } => {
                    let proof = state
                        .member_invites
                        .get(context)
                        .filter(|p| {
                            p.original.target.thread == thread
                                && p.retained()
                                && p.selected.user_id == *user_id
                                && p.observed.can_invite
                        })
                        .ok_or(Failure::Conflict)?;
                    proof.original.live(&self.core)?;
                    if !supported(&self.core, &proof.original) {
                        return Err(Failure::Conflict);
                    }
                    Ok(Some((
                        proof.original.clone(),
                        proof.expires,
                        Some(proof.selected.clone()),
                    )))
                }
            })?;
        let (original, expires, selected) = if let Some(captured) = captured {
            captured
        } else {
            (
                Original::capture(&self.core, self.chat_settings_target(thread).await?)?,
                started + TTL,
                None,
            )
        };
        let remaining = expires.saturating_duration_since(Instant::now());
        let deadline = (started_async + TTL).min(tokio::time::Instant::now() + remaining);
        let job = Job {
            original,
            selected,
            operation,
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
        let is_write = job.operation.write();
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
    let (method, params) = match &job.operation {
        Operation::Choices => (
            "contacts.list",
            json!({"account_id":target.thread.account_id}),
        ),
        Operation::Preview { user_id, .. } => (
            "members.preview_invite",
            json!({"account_id":target.thread.account_id,"chat_id":target.thread.chat_id,"user_id":user_id}),
        ),
        Operation::Invite { user_id, .. } => (
            "members.invite",
            json!({"account_id":target.thread.account_id,"chat_id":target.thread.chat_id,"user_ids":[user_id]}),
        ),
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
    let is_write = job.operation.write();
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
    if let Operation::Invite { user_id, .. } = &job.operation {
        let result = added(raw, user_id)?;
        check_db(core, job, &cancel, actual)
            .await
            .map_err(|_| Failure::OutcomeUnknown)?;
        return Ok(result);
    }
    let items = if matches!(job.operation, Operation::Choices) {
        Some(candidates(raw.clone(), job.original.self_id())?)
    } else {
        None
    };
    let observed = if let Operation::Preview { user_id, .. } = &job.operation {
        Some(Observation::decode(raw, &target.thread, user_id)?)
    } else {
        None
    };
    check_db(core, job, &cancel, actual).await?;
    svc.member_review(core, job, &cancel, items, observed)
}
impl Service {
    fn member_review(
        &self,
        core: &Core,
        job: &Job,
        cancel: &CancellationToken,
        items: Option<Vec<Candidate>>,
        observed: Option<Observation>,
    ) -> Result<Value> {
        let target = &job.original.target;
        let mut state = self.state();
        if state.closed {
            return Err(Failure::Unavailable);
        }
        job.check(core, cancel)?;
        state.prune_group_proofs();
        let allowed = items.as_ref().is_some_and(|items| !items.is_empty())
            || observed.as_ref().is_some_and(|obs| obs.can_invite);
        let context = if allowed && state.group_proof_count() < LIMIT {
            let context = token().map_err(|_| Failure::Internal)?;
            if state.group_token_exists(&context) {
                return Err(Failure::Internal);
            }
            Some(context)
        } else {
            None
        };
        let result = if let Some(items) = &items {
            json!({"thread":target.thread,"choiceContext":context,"items":items})
        } else {
            let obs = observed.as_ref().ok_or(Failure::Internal)?;
            json!({"thread":target.thread,"userId":obs.user_id,"context":context,"title":obs.title,"userLabel":obs.user_label,"kind":obs.kind,"eligibility":obs.eligibility,"canInvite":context.is_some()})
        };
        bounded(&result, 128 * 1024)?;
        if let Some(context) = context {
            if let Some(items) = items {
                state.member_choices.insert(
                    context,
                    Choice {
                        original: job.original.clone(),
                        items: Arc::new(items),
                        expires: job.expires,
                    },
                );
            } else {
                let observed = observed.ok_or(Failure::Internal)?;
                let selected = job
                    .selected
                    .clone()
                    .filter(|selected| selected.user_id == observed.user_id)
                    .ok_or(Failure::Internal)?;
                state.member_invites.insert(
                    context,
                    Proof {
                        original: job.original.clone(),
                        selected,
                        observed,
                        expires: job.expires,
                    },
                );
            }
        }
        Ok(result)
    }
}

#[cfg(test)]
#[path = "group_member_invite_tests.rs"]
mod tests;
