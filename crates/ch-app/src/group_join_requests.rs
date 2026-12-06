//! Bounded aggregate observations and one explicitly selected request answer.
use super::group_metadata::{Original, bounded, definite, scope};
use super::*;
use futures_util::FutureExt;
use std::panic::AssertUnwindSafe;

fn positive_id(value: &str) -> bool {
    value.parse::<i64>().is_ok_and(|id| id > 0 && id.to_string() == value)
}
fn safe_label(value: &str) -> bool {
    value.len() <= 32 * 1024 && !value.chars().any(char::is_control)
}
fn action_label(value: &str, id: &str) -> bool {
    safe_label(value) && !value.trim().is_empty() && value != id
}
fn safe_bio(value: &str) -> bool {
    value.len() <= 32 * 1024
        && !value.chars().any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
}
fn valid_date(value: &str) -> bool {
    value.len() <= 64 && Timestamp::parse(value).is_ok()
}
fn supported(core: &Core, original: &Original) -> bool {
    let target = &original.target;
    target.row.kind == "group"
        && ["join_requests", "join_requests.preview"].iter().all(|key| {
            matches!(target.caps.get(key), Some(ch_protocol::capabilities::Flag::Bool(true)))
        })
        && ["join_requests.list", "join_requests.preview_answer", "join_requests.answer"]
            .iter().all(|method| ch_protocol::method(method).is_some())
        && matches!(core.host().plugin_state(&target.owner.plugin_id),
            Some(ch_core::host::PluginState::Running {api_version, ..})
            if ch_protocol::ApiVersion::parse(&api_version).is_ok_and(|v| v.major == 1 && v.minor >= 7))
}
#[derive(Clone, serde::Serialize, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
struct Row {
    user_id: String,
    user_label: Option<String>,
    requested_at: Option<String>,
    about: Option<String>,
}
// Frozen list/Contact DTOs are open. Project only these fields, validating raw
// values before SDK defaults can turn unknown flags into ordinary-user evidence.
fn optional_string(object: &serde_json::Map<String, Value>, key: &str) -> Result<Option<String>> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => Ok(Some(value.clone())),
        _ => Err(Failure::Internal),
    }
}
fn page(raw: Value, self_id: &str) -> Result<(Vec<Row>, Option<String>)> {
    bounded(&raw, 128 * 1024)?;
    let object = raw.as_object().ok_or(Failure::Internal)?;
    let requests = object.get("requests").and_then(Value::as_array).ok_or(Failure::Internal)?;
    if requests.len() > 32 { return Err(Failure::Unsupported); }
    let cursor = optional_string(object, "next_cursor")?;
    if cursor.as_deref().is_some_and(|s| s.is_empty() || s.len() > 4096)
        || requests.is_empty() != cursor.is_none() {
        return Err(Failure::Internal);
    }
    let mut ids = BTreeSet::new();
    let mut rows = Vec::new();
    for request in requests {
        let request = request.as_object().ok_or(Failure::Internal)?;
        let user = request.get("user").and_then(Value::as_object).ok_or(Failure::Internal)?;
        let id = user.get("id").and_then(Value::as_str).filter(|id| positive_id(id)).ok_or(Failure::Internal)?;
        if !ids.insert(id) { return Err(Failure::Internal); }
        let date = optional_string(request, "requested_at")?;
        let about = optional_string(request, "about")?;
        if date.as_deref().is_some_and(|s| !valid_date(s))
            || about.as_deref().is_some_and(|s| !safe_bio(s)) {
            return Err(Failure::Internal);
        }
        let names = ["display_name", "first_name", "last_name", "username"]
            .map(|key| optional_string(user, key)).into_iter().collect::<Result<Vec<_>>>()?;
        if names.iter().flatten().any(|s| !safe_label(s)) { return Err(Failure::Internal); }
        let label = names[0].clone().filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| names[1..3].iter().flatten().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join(" "));
        let label = if action_label(&label, id) { Some(label) } else {
            names[3].clone().filter(|s| action_label(s, id))
        };
        let selectable = id != self_id
            && user.get("is_bot") == Some(&Value::Bool(false))
            && user.get("is_deleted") == Some(&Value::Bool(false))
            && date.is_some();
        rows.push(Row {user_id:id.into(), user_label:label.filter(|_| selectable), requested_at:date, about});
    }
    Ok((rows, cursor))
}
#[derive(Clone, Deserialize, serde::Serialize)]
enum Kind { #[serde(rename="supergroup")] Supergroup }
#[derive(Clone, Deserialize, serde::Serialize, PartialEq)]
#[serde(rename_all="snake_case")]
enum RequestState { Pending, AlreadyMember, Unavailable }
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Observation {
    chat_id: String,
    user_id: String,
    #[serde(deserialize_with="Option::deserialize")] title: Option<String>,
    #[serde(deserialize_with="Option::deserialize")] user_label: Option<String>,
    #[serde(deserialize_with="Option::deserialize")] kind: Option<Kind>,
    state: RequestState,
    #[serde(deserialize_with="Option::deserialize")] requested_at: Option<String>,
    #[serde(deserialize_with="Option::deserialize")] about: Option<String>,
    can_approve: bool,
    can_decline: bool,
}
impl Observation {
    fn decode(raw: Value, thread: &Thread, selected: &str) -> Result<Self> {
        bounded(&raw, 128 * 1024)?;
        let obs: Self = serde_json::from_value(raw).map_err(|_| Failure::Internal)?;
        if obs.chat_id != thread.chat_id || obs.user_id != selected { return Err(Failure::Conflict); }
        if [&obs.title, &obs.user_label].iter().any(|s| s.as_deref().is_some_and(|s| !safe_label(s)))
            || obs.requested_at.as_deref().is_some_and(|s| !valid_date(s))
            || obs.about.as_deref().is_some_and(|s| !safe_bio(s))
            || obs.can_approve != obs.can_decline
            || (obs.can_approve && (obs.state != RequestState::Pending || obs.kind.is_none()
                || obs.title.as_deref().is_none_or(|s| !action_label(s, ""))
                || obs.user_label.as_deref().is_none_or(|s| !action_label(s, selected))
                || obs.requested_at.is_none())) {
            return Err(Failure::Internal);
        }
        Ok(obs)
    }
}
#[derive(Clone)]
struct Chain { seen: BTreeSet<String>, calls: usize }
#[derive(Clone)]
enum Evidence {
    Cursor { native: String, chain: Chain },
    Selection { rows: Arc<Vec<Row>> },
    Pair { observed: Observation },
}
#[derive(Clone)]
pub(super) struct Context { original: Original, evidence: Evidence, expires: Instant }
impl Context {
    pub(super) fn account(&self) -> &str { &self.original.target.thread.account_id }
    #[cfg(target_os="linux")]
    pub(super) fn thread(&self)->&Thread {&self.original.target.thread}
    pub(super) fn retained(&self) -> bool {
        self.expires > Instant::now() && !self.original.target.original.is_revoked()
            && !self.original.target.run.is_cancelled()
    }
}
pub(crate) enum Operation {
    List { limit: u32, cursor: Option<String> },
    Preview { context: String, user_id: String },
    Answer { context: String, user_id: String, approve: bool },
}
impl Operation {
    fn write(&self) -> bool { matches!(self, Self::Answer {..}) }
    fn context(&self) -> Option<&str> {
        match self { Self::List {cursor,..} => cursor.as_deref(), Self::Preview {context,..} | Self::Answer {context,..} => Some(context) }
    }
    fn selected(&self) -> Option<&str> {
        match self { Self::List {..} => None, Self::Preview {user_id,..} | Self::Answer {user_id,..} => Some(user_id) }
    }
}
struct Job {
    original: Original,
    operation: Operation,
    cursor: Option<String>,
    chain: Chain,
    expires: Instant,
    deadline: tokio::time::Instant,
}
impl Job {
    fn check(&self, core: &Core, cancel: &CancellationToken) -> Result<()> {
        self.original.live(core)?;
        if !supported(core, &self.original) { return Err(Failure::Unsupported); }
        if self.expires <= Instant::now() || tokio::time::Instant::now() >= self.deadline || cancel.is_cancelled() {
            return Err(Failure::Unavailable);
        }
        Ok(())
    }
}
// Losing a waiter never releases the actual slot, lane, thread or storage binding.
struct Caller(CancellationToken);
impl Drop for Caller { fn drop(&mut self) { self.0.cancel(); } }
impl App {
    pub(crate) async fn group_join_requests(&self, thread: Thread, operation: Operation) -> Result<Value> {
        self.admit_sign_out_sibling(&thread.account_id);
        let started = Instant::now();
        let started_async = tokio::time::Instant::now();
        if !scope(&thread) || operation.context().is_some_and(|s| s.is_empty() || s.len()>4096)
            || operation.selected().is_some_and(|id| !positive_id(id))
            || matches!(&operation, Operation::List {limit,..} if *limit != 32) {
            return Err(Failure::Invalid);
        }
        let svc = self.chat_flags.clone();
        let permit = svc.slots.clone().try_acquire_owned().map_err(|_| Failure::Conflict)?;
        let guard = self.action_lock(&thread).await?;
        let (account, captured) = svc.admit_account(&thread.account_id, |state| {
            let Some(context) = operation.context() else { return Ok(None); };
            let proof = state.join_requests.get(context).filter(|p| p.original.target.thread == thread && p.retained()).cloned().ok_or(Failure::Conflict)?;
            proof.original.live(&self.core)?;
            if !supported(&self.core, &proof.original) { return Err(Failure::Conflict); }
            match (&operation, &proof.evidence) {
                (Operation::List {..}, Evidence::Cursor {..}) => {},
                (Operation::Preview {user_id,..}, Evidence::Selection {rows})
                    if rows.iter().any(|row| row.user_id == *user_id && row.user_label.is_some() && row.requested_at.is_some()) => {},
                (Operation::Answer {user_id,..}, Evidence::Pair {observed})
                    if observed.user_id == *user_id && observed.state == RequestState::Pending && observed.can_approve && observed.can_decline => {},
                _ => return Err(Failure::Conflict),
            }
            // Detach the exact selected proof BEFORE account-wide sibling invalidation.
            state.join_requests.remove(context).ok_or(Failure::Conflict)?;
            Ok(Some(proof))
        })?;
        let (original, expires, cursor, chain) = if let Some(proof) = captured {
            let expires = if matches!(operation, Operation::Preview {..}) {started + TTL} else {proof.expires};
            let (cursor, chain) = match proof.evidence {
                Evidence::Cursor {native,chain} => (Some(native),chain),
                _ => (None,Chain {seen:BTreeSet::new(),calls:0}),
            };
            (proof.original,expires,cursor,chain)
        } else {
            (Original::capture_join_requests(&self.core,self.chat_settings_target(thread).await?)?,started+TTL,None,Chain {seen:BTreeSet::new(),calls:0})
        };
        let deadline = (started_async + TTL).min(tokio::time::Instant::now()+expires.saturating_duration_since(Instant::now()));
        let job = Job {original,operation,cursor,chain,expires,deadline};
        let cancel = job.original.target.run.child_token();
        job.check(&self.core,&cancel)?;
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
            if state.closed { return Err(Failure::Unavailable); }
            state.tasks.retain(|task| !task.handle.is_finished());
            let handle = tokio::spawn(async move {
                let result = match core.accounts().storage_binding_for_observation(&job.original.target.original).await {
                    Ok(binding) => {
                        let actual = Arc::new(Actual {_account:account,_guard:Some(guard),_permit:permit,_binding:binding});
                        match AssertUnwindSafe(execute(&core,&service,&job,worker_cancel,tracked.clone(),actual)).catch_unwind().await {
                            Ok(value) => value,
                            Err(_) if is_write && tracked.get().is_some() => Err(Failure::OutcomeUnknown),
                            Err(_) => Err(Failure::Internal),
                        }
                    },
                    Err(error) => { drop((account,guard,permit)); Err(error.into()) },
                };
                let _ = send.send(result);
            });
            state.tasks.push(Task {cancel,handle});
        }
        receive.await.map_err(|_| if is_write && id.get().is_some() {Failure::OutcomeUnknown} else {Failure::Unavailable})?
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
async fn execute(core: &Arc<Core>, svc: &Service, job: &Job, cancel: CancellationToken,
    id: Arc<OnceLock<i64>>, actual: Arc<Actual>) -> Result<Value> {
    let _actual = actual.clone();
    check_db(core,job,&cancel,actual.clone()).await?;
    let target = &job.original.target;
    let (method,params) = match &job.operation {
        Operation::List {limit,..} => {
            if job.chain.calls >= 9 { return Err(Failure::Unsupported); }
            let mut params=json!({"account_id":target.thread.account_id,"chat_id":target.thread.chat_id,"limit":limit});
            if let Some(cursor)=&job.cursor {params["cursor"]=json!(cursor);}
            ("join_requests.list",params)
        },
        Operation::Preview {user_id,..} => ("join_requests.preview_answer",json!({"account_id":target.thread.account_id,"chat_id":target.thread.chat_id,"user_id":user_id})),
        Operation::Answer {user_id,approve,..} => ("join_requests.answer",json!({"account_id":target.thread.account_id,"chat_id":target.thread.chat_id,"user_id":user_id,"approve":approve})),
    };
    job.check(core,&cancel)?;
    let call=core.host().call_raw_tracked(&target.owner.plugin_id,method,params,Some(cancel.clone()),Some(id.clone()));
    tokio::pin!(call);
    let raw=tokio::select! { biased; _=tokio::time::sleep_until(job.deadline)=>{cancel.cancel();call.as_mut().await},value=call.as_mut()=>value };
    let is_write=job.operation.write();
    job.check(core,&cancel).map_err(|e| if is_write && id.get().is_some() {Failure::OutcomeUnknown} else {e})?;
    let raw=raw.map_err(|error| if is_write && id.get().is_some() && !definite(&error) {Failure::OutcomeUnknown} else {Failure::from(&error)})?;
    if is_write {
        // Only the frozen native Empty object confirms; never truthiness/null.
        if raw.as_object().is_none_or(|object| !object.is_empty()) {return Err(Failure::OutcomeUnknown);}
        check_db(core,job,&cancel,actual).await.map_err(|_| Failure::OutcomeUnknown)?;
        return Ok(Value::Null);
    }
    let result=if matches!(job.operation,Operation::List {..}) {
        let (rows,cursor)=page(raw,job.original.self_id())?;
        let mut chain=job.chain.clone();
        chain.calls+=1;
        for row in &rows {
            if !chain.seen.insert(row.user_id.clone()) {return Err(Failure::Conflict);}
        }
        if chain.seen.len()>256 || (!rows.is_empty() && chain.calls>8) {return Err(Failure::Unsupported);}
        Read::Page {rows,cursor,chain}
    } else {
        Read::Preview(Observation::decode(raw,&target.thread,job.operation.selected().ok_or(Failure::Internal)?)?)
    };
    check_db(core,job,&cancel,actual).await?;
    svc.join_request_review(core,job,&cancel,result)
}
enum Read { Page {rows:Vec<Row>,cursor:Option<String>,chain:Chain}, Preview(Observation) }
impl Service {
    fn join_request_review(&self,core:&Core,job:&Job,cancel:&CancellationToken,read:Read)->Result<Value> {
        let mut state=self.state();
        if state.closed {return Err(Failure::Unavailable);}
        job.check(core,cancel)?;
        state.prune_group_proofs();
        let available=LIMIT.saturating_sub(state.group_proof_count());
        let mut retained=Vec::new();
        let mut allocate=|evidence:Evidence|->Result<String> {
            let id=token().map_err(|_| Failure::Internal)?;
            if state.group_token_exists(&id) || retained.iter().any(|(key,_)| key==&id) {return Err(Failure::Internal);}
            retained.push((id.clone(),Context {original:job.original.clone(),evidence,expires:job.expires}));
            Ok(id)
        };
        let result=match read {
            Read::Page {rows,cursor,chain}=>{
                let next=if let Some(native)=cursor {
                    if available==0 {return Err(Failure::Conflict);}
                    Some(allocate(Evidence::Cursor {native,chain})?)
                }else{None};
                let selection=if rows.iter().any(|r| r.user_label.is_some() && r.requested_at.is_some()) && available>usize::from(next.is_some()) {
                    Some(allocate(Evidence::Selection {rows:Arc::new(rows.clone())})?)
                }else{None};
                json!({"thread":job.original.target.thread,"requests":rows,"nextCursor":next,"selectionContext":selection})
            },
            Read::Preview(observed)=>{
                let context=if observed.can_approve && observed.can_decline && available>0 {Some(allocate(Evidence::Pair {observed:observed.clone()})?)}else{None};
                json!({"thread":job.original.target.thread,"userId":observed.user_id,"context":context,
                    "title":observed.title,"userLabel":observed.user_label,"kind":observed.kind,"state":observed.state,
                    "requestedAt":observed.requested_at,"about":observed.about,"canApprove":context.is_some(),"canDecline":context.is_some()})
            },
        };
        bounded(&result,128*1024)?;
        state.join_requests.extend(retained);
        Ok(result)
    }
}
#[cfg(test)]
#[path="group_join_requests_tests.rs"]
mod tests;
