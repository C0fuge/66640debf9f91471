//! Account-scoped ADR0070 private invite review, one attempt and pure Open.
//! The shared settings service owns every actual job; human waits hold metadata.
use super::*;
use ch_core::{
    group_join::JoinedGroupRow,
    host::{JoinOrigin, JoinOutcome, JoinReview},
};
use ch_protocol::group_join::GroupPreviewJoinByLinkParams;
use futures_util::FutureExt;
use std::{future::Future, panic::AssertUnwindSafe};

type ThreadLocks = Arc<Mutex<BTreeMap<String, std::sync::Weak<tokio::sync::Mutex<()>>>>>;
type OpenAdmission = (Arc<AccountGuard>, (Original, Arc<JoinedGroupRow>));
#[derive(Clone)]
struct Original {
    origin: Arc<JoinOrigin>,
    storage: AccountStorageObservation,
    run: CancellationToken,
    caps: Arc<Capabilities>,
    account_label: String,
}
impl Original {
    fn account(&self) -> &str {
        &self.storage.owner().account_id
    }
    fn live(&self, core: &Core) -> Result<()> {
        let owner = self.storage.owner();
        if core.storage_failed()
            || self.storage.is_revoked()
            || self.run.is_cancelled()
            || !core
                .host()
                .plugin_state(&owner.plugin_id)
                .and_then(|s| s.capabilities().cloned())
                .is_some_and(|c| Arc::ptr_eq(&c, &self.caps))
            || !core
                .host()
                .account(&owner.plugin_id, &owner.account_id)
                .and_then(|a| a.me)
                .is_some_and(|me| me.id == self.origin.self_id())
        {
            return Err(Failure::Unavailable);
        }
        Ok(())
    }
    fn retained(&self) -> bool {
        !self.storage.is_revoked() && !self.run.is_cancelled()
    }
}
pub(super) struct Proof {
    caller: CancellationToken,
    original: Original,
    review: JoinReview,
    expires: Instant,
}
macro_rules! retained {
    ($ty:ty) => {
        impl $ty {
            pub(super) fn account(&self) -> &str {
                self.original.account()
            }
            pub(super) fn retained(&self) -> bool {
                self.expires > Instant::now()
                    && self.original.retained()
                    && !self.caller.is_cancelled()
            }
        }
    };
}
retained!(Proof);
impl Proof {
    pub(super) fn live(&self, core: &Core) -> bool {
        self.retained() && self.original.live(core).is_ok()
    }
    // Cleanup observes only the original deadline and revocation tokens, never
    // the secret-bearing review or its origin/storage ownership objects.
    pub(super) fn cleanup_watch(&self) -> (Instant, [CancellationToken; 3]) {
        (
            self.expires,
            [
                self.caller.clone(),
                self.original.run.clone(),
                self.original.storage.revocation(),
            ],
        )
    }
}
// One combined64 entry reserves both attempt and independent routing token before
// dispatch. Only genuine sealed ingestion can attach the original nonclone row.
pub(super) struct Receipt {
    original: Original,
    pub(super) open_context: String,
    pub(super) status: &'static str,
    row: Option<Arc<JoinedGroupRow>>,
    expires: Instant,
    _title: String,
    _account_label: String,
}
impl Receipt {
    pub(super) fn retained(&self) -> bool {
        matches!(self.status, "pending" | "unknown") || self.expires > Instant::now()
    }
    pub(super) fn revoke(&mut self) {
        self.row = None;
    }
}
pub(crate) enum Operation {
    Review { link: String },
    Join { context: String },
}
struct Job {
    caller: CancellationToken,
    original: Original,
    expires: Instant,
}
impl Job {
    fn check(&self, core: &Core, cancel: &CancellationToken) -> Result<()> {
        self.original.live(core)?;
        if cancel.is_cancelled() || self.caller.is_cancelled() || Instant::now() >= self.expires {
            return Err(Failure::Unavailable);
        }
        Ok(())
    }
}
struct Caller(CancellationToken);
impl Drop for Caller {
    fn drop(&mut self) {
        self.0.cancel();
    }
}
fn context(v: &str) -> bool {
    v.len() == 32
        && v.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn safe_label(v: &str) -> bool {
    !v.trim().is_empty() && v.len()<=32768 && !v.chars().any(|c|c.is_control()||matches!(c,'\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}
fn fresh_token(state: &State) -> Result<String> {
    let id = token().map_err(|_| Failure::Internal)?;
    if state.group_token_exists(&id) || state.proofs.contains_key(&id) {
        return Err(Failure::Internal);
    }
    Ok(id)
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
    let db_cancel = cancel.clone();
    let db_caller = job.caller.clone();
    let expires = job.expires;
    core.ingest()
        .with_ingest(move |ingest| {
            let _actual = actual;
            original.live(&current)?;
            if db_cancel.is_cancelled() || db_caller.is_cancelled() || Instant::now() >= expires {
                return Err(Failure::Unavailable);
            }
            let before = original.storage.owner();
            if !ch_db::get_account(ingest.db().conn(), &before.account_id)?.is_some_and(|now| {
                now.enabled
                    && now.plugin_id == before.plugin_id
                    && now.created_at == before.created_at
                    && now.me_user_id.as_deref() == Some(original.origin.self_id())
                    && now.label == before.label
            }) {
                return Err(Failure::Conflict);
            }
            original.live(&current)
        })
        .await??;
    job.check(core, cancel)
}
// Caller loss vetoes adoption but never aborts this task or its actual Host/DB work.
fn spawn(
    svc: &Arc<Service>,
    cancel: CancellationToken,
    future: impl Future<Output = Result<Value>> + Send + 'static,
) -> Result<oneshot::Receiver<Result<Value>>> {
    let (send, receive) = oneshot::channel();
    let mut state = svc.state();
    if state.closed {
        return Err(Failure::Unavailable);
    }
    state.tasks.retain(|t| !t.handle.is_finished());
    let handle = tokio::spawn(async move {
        let result = future.await;
        let _ = send.send(result);
    });
    state.tasks.push(Task { cancel, handle });
    Ok(receive)
}
// A transport can revoke adoption without dropping or aborting the actual job.
// Keep awaiting the same owned task after cancellation; its Host/DB guards drain.
async fn receive_owned(
    mut receive: oneshot::Receiver<Result<Value>>,
    caller: &CancellationToken,
    cancel: &CancellationToken,
) -> std::result::Result<Result<Value>, oneshot::error::RecvError> {
    tokio::select! {biased;
        _=caller.cancelled()=> {cancel.cancel();receive.await},
        result=&mut receive=>result,
    }
}

impl App {
    pub(crate) async fn group_join(
        &self,
        account: String,
        operation: Operation,
        caller: CancellationToken,
    ) -> Result<Value> {
        self.admit_sign_out_sibling(&account);
        // Independent original App bounds precede EVERY await, even account capture.
        let admitted = Instant::now();
        let expires = admitted + TTL;
        if caller.is_cancelled() {
            return Err(Failure::Unavailable);
        }
        if account.is_empty() || account.len() > 256 {
            return Err(Failure::Invalid);
        }
        if matches!(&operation, Operation::Review {link} if (GroupPreviewJoinByLinkParams {account_id: account.clone(), link: link.clone()}).validate().is_err())
            || matches!(&operation, Operation::Join {context:c} if !context(c))
        {
            self.chat_flags.invalidate_group_account(&account);
            return Err(Failure::Invalid);
        }
        let svc = self.chat_flags.clone();
        let permit = svc
            .slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| Failure::Conflict)?;
        // Detach EXACT original review before common sibling invalidation.
        enum Detached {
            Review(String),
            Join(Box<Proof>, String, String),
        }
        let (account_guard, detached) = svc.admit_account(&account, |state| {
            state.prune_group_proofs();
            state
                .proofs
                .retain(|_, p| p.target.thread.account_id != account);
            match operation {
                Operation::Review { link } => {
                    if state.group_proof_count() >= LIMIT {
                        return Err(Failure::Conflict);
                    }
                    Ok(Detached::Review(link))
                }
                Operation::Join { context } => {
                    let proof = state
                        .join_reviews
                        .get(&context)
                        .filter(|p| p.account() == account && p.retained())
                        .ok_or(Failure::Conflict)?;
                    proof.original.live(&self.core)?;
                    let open = fresh_token(state)?;
                    if open == context {
                        return Err(Failure::Internal);
                    }
                    let proof = state
                        .join_reviews
                        .remove(&context)
                        .ok_or(Failure::Conflict)?;
                    // Replace its charged proof with ONE immutable attempted receipt.
                    state.join_receipts.insert(
                        context.clone(),
                        Receipt {
                            original: proof.original.clone(),
                            open_context: open.clone(),
                            status: "pending",
                            row: None,
                            expires,
                            _title: proof
                                .review
                                .preview()
                                .title
                                .clone()
                                .ok_or(Failure::Conflict)?,
                            _account_label: proof.original.account_label.clone(),
                        },
                    );
                    Ok(Detached::Join(Box::new(proof), context, open))
                }
            }
        })?;
        // No account or thread is fabricated for an account-scoped operation.
        let original = match &detached {
            Detached::Review(_) => {
                let storage = self
                    .core
                    .accounts()
                    .storage_observation_for(&account)
                    .await?;
                let owner = storage.owner();
                if !owner.enabled {
                    return Err(Failure::Unavailable);
                }
                let run = self
                    .core
                    .host()
                    .running_account_token(&owner.plugin_id, &account)
                    .ok_or(Failure::Unavailable)?;
                let caps = self
                    .core
                    .host()
                    .plugin_state(&owner.plugin_id)
                    .and_then(|s| s.capabilities().cloned())
                    .ok_or(Failure::Unavailable)?;
                let account_label = owner
                    .label
                    .clone()
                    .or_else(|| {
                        self.core
                            .host()
                            .account(&owner.plugin_id, &account)
                            .and_then(|a| a.me)
                            .and_then(|me| me.display_name)
                    })
                    .filter(|label| safe_label(label) && label != &account)
                    .ok_or(Failure::Unsupported)?;
                let origin = self
                    .core
                    .host()
                    .capture_group_join_origin(storage.clone())
                    .await
                    .map_err(|e| Failure::from(&e))?;
                Original {
                    origin: Arc::new(origin),
                    storage,
                    run,
                    caps,
                    account_label,
                }
            }
            Detached::Join(p, ..) => p.original.clone(),
        };
        let expires = match &detached {
            Detached::Join(p, ..) => expires.min(p.expires),
            _ => expires,
        };
        let job = Job {
            original,
            expires,
            caller: caller.clone(),
        };
        let cancel = job.original.run.child_token();
        let _caller = Caller(cancel.clone());
        let core = self.core.clone();
        let service = svc.clone();
        let worker_cancel = cancel.clone();
        let locks = self.action_locks.clone();
        let receipt = match &detached {
            Detached::Join(_, id, _) => Some(id.clone()),
            _ => None,
        };
        let attempted = receipt.is_some();
        let receive = spawn(&svc, cancel.clone(), async move {
            let result = AssertUnwindSafe(async {
                job.check(&core, &worker_cancel)?;
                let binding = core
                    .accounts()
                    .storage_binding_for_observation(&job.original.storage)
                    .await?;
                let actual = Arc::new(Actual {
                    _account: account_guard,
                    _guard: None,
                    _permit: permit,
                    _binding: binding,
                });
                check_db(&core, &job, &worker_cancel, actual.clone()).await?;
                match detached {
                    Detached::Review(link) => {
                        review(&core, &service, &job, link, worker_cancel.clone(), actual).await
                    }
                    Detached::Join(proof, id, open) => {
                        join(
                            &core,
                            &service,
                            &job,
                            proof.review,
                            id,
                            open,
                            worker_cancel.clone(),
                            actual,
                            locks,
                        )
                        .await
                    }
                }
            })
            .catch_unwind()
            .await
            .unwrap_or(Err(if attempted {
                Failure::GroupJoinUnknown
            } else {
                Failure::Internal
            }));
            let result = if attempted
                && (result.is_ok()
                    || matches!(
                        result,
                        Err(Failure::GroupJoinNotDispatched | Failure::GroupJoinRejected)
                    ))
                && job.check(&core, &worker_cancel).is_err()
            {
                Err(Failure::GroupJoinUnknown)
            } else {
                result
            };
            // Every post-admission local/Host/DB/drain error is conservative. Only
            // private settled evidence in join() can issue a positive refusal.
            let mut result = if attempted {
                result.map_err(|e| match e {
                    Failure::GroupJoinNotDispatched | Failure::GroupJoinRejected => e,
                    _ => Failure::GroupJoinUnknown,
                })
            } else {
                result
            };
            if let Some(id) = receipt {
                let mut state = service.state();
                if let Some(r) = state.join_receipts.get_mut(&id)
                    && r.status == "pending"
                {
                    if job.check(&core, &worker_cancel).is_err() {
                        result = Err(Failure::GroupJoinUnknown);
                    }
                    r.status = match &result {
                        Ok(value) if value["approvalRequested"] == true => "approval_requested",
                        Ok(_) => "acknowledged",
                        Err(Failure::GroupJoinNotDispatched | Failure::GroupJoinRejected) => {
                            "refused"
                        }
                        _ => "unknown",
                    };
                    if r.status != "acknowledged" {
                        r.row = None;
                    }
                    r.expires = Instant::now() + TTL;
                }
            }
            result
        });
        let receive = match receive {
            Ok(rx) => rx,
            Err(error) => {
                if attempted {
                    for r in svc
                        .state()
                        .join_receipts
                        .values_mut()
                        .filter(|r| r.original.account() == account && r.status == "pending")
                    {
                        r.status = "unknown";
                    }
                    return Err(Failure::GroupJoinUnknown);
                }
                return Err(error);
            }
        };
        receive_owned(receive, &caller, &cancel)
            .await
            .map_err(|_| {
                if attempted {
                    Failure::GroupJoinUnknown
                } else {
                    Failure::Unavailable
                }
            })?
    }
    pub(crate) async fn open_joined_group(
        &self,
        account: String,
        open: String,
        caller: CancellationToken,
    ) -> Result<Value> {
        self.admit_sign_out_sibling(&account);
        if caller.is_cancelled() {
            return Err(Failure::Unavailable);
        }
        if account.is_empty() || !context(&open) {
            return Err(Failure::Invalid);
        }
        let svc = self.chat_flags.clone();
        let permit = svc
            .slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| Failure::Conflict)?;
        // Open never invalidates/consumes join authority or changes receipt status.
        let (account_guard, (original, row)) = svc.admit_join_open(&account, &open)?;
        let guard = crate::actions::thread_lock(&self.action_locks, &account, row.chat_id(), None)?;
        let core = self.core.clone();
        let cancel = original.run.child_token();
        let _caller = Caller(cancel.clone());
        let worker_cancel = cancel.clone();
        let service = svc.clone();
        let worker_caller = caller.clone();
        let receive = spawn(&svc, cancel.clone(), async move {
            if worker_caller.is_cancelled() {
                return Err(Failure::Unavailable);
            }
            original.live(&core)?;
            let binding = core
                .accounts()
                .storage_binding_for_observation(&original.storage)
                .await?;
            let actual = Arc::new(Actual {
                _account: account_guard,
                _guard: Some(guard),
                _permit: permit,
                _binding: binding,
            });
            original.live(&core)?;
            if worker_cancel.is_cancelled() || worker_caller.is_cancelled() {
                return Err(Failure::Unavailable);
            }
            // Background worker retains SAME actual through real DB completion,
            // regardless of the outer receiver disappearing. No Native request.
            let valid = core.joined_group_row_is_current(&row).await?;
            let _held = actual;
            original.live(&core)?;
            if !valid || worker_cancel.is_cancelled() || worker_caller.is_cancelled() {
                return Err(Failure::Missing);
            }
            let state = service.state();
            if state.closed
                || !state.join_receipts.values().any(|r| {
                    r.open_context == open
                        && r.status == "acknowledged"
                        && r.retained()
                        && r.original.storage == original.storage
                        && r.row.as_ref().is_some_and(|same| Arc::ptr_eq(same, &row))
                })
            {
                return Err(Failure::Missing);
            }
            Ok(
                json!({"thread":{"accountId":row.account_id(),"chatId":row.chat_id(),"topicId":null}}),
            )
        })?;
        receive_owned(receive, &caller, &cancel)
            .await
            .map_err(|_| Failure::Unavailable)?
    }
}
impl Service {
    fn admit_join_open(self: &Arc<Self>, account: &str, open: &str) -> Result<OpenAdmission> {
        let mut state = self.state();
        if state.closed {
            return Err(Failure::Unavailable);
        }
        if state.accounts.contains(account) {
            return Err(Failure::Conflict);
        }
        let r = state
            .join_receipts
            .values()
            .find(|r| {
                r.open_context == open
                    && r.original.account() == account
                    && r.status == "acknowledged"
                    && r.retained()
                    && r.original.retained()
            })
            .ok_or(Failure::Missing)?;
        let value = (r.original.clone(), r.row.clone().ok_or(Failure::Missing)?);
        state.accounts.insert(account.into());
        Ok((
            Arc::new(AccountGuard {
                service: self.clone(),
                account: account.into(),
            }),
            value,
        ))
    }
}
async fn review(
    core: &Arc<Core>,
    svc: &Arc<Service>,
    job: &Job,
    link: String,
    cancel: CancellationToken,
    actual: Arc<Actual>,
) -> Result<Value> {
    let review = core
        .host()
        .preview_group_join(
            &job.original.origin,
            GroupPreviewJoinByLinkParams {
                account_id: job.original.account().into(),
                link,
            },
            cancel.clone(),
            actual.clone(),
            job.expires,
        )
        .await
        .map_err(|e| Failure::from(&e))?;
    check_db(core, job, &cancel, actual.clone()).await?;
    // Known collisions become unavailable before import. The conditional writer
    // independently rechecks absence in its original transaction after ACK.
    let native = review.preview();
    let collision = native.can_join && !core.group_join_target_is_absent(&review).await?;
    check_db(core, job, &cancel, actual).await?;
    let mut state = svc.state();
    job.check(core, &cancel)?;
    state.prune_group_proofs();
    if state.closed {
        return Err(Failure::Unavailable);
    }
    let context = if native.can_join && !collision {
        if state.group_proof_count() >= LIMIT {
            return Err(Failure::Conflict);
        }
        Some(fresh_token(&state)?)
    } else {
        None
    };
    let state_name = if collision {
        "unavailable"
    } else {
        match native.state.as_str() {
            "eligible" => "eligible",
            "already_member" => "alreadyMember",
            "unavailable" => "unavailable",
            _ => return Err(Failure::Unavailable),
        }
    };
    let result = json!({"accountId":job.original.account(),"context":context,
        "chatId":if collision {None}else{native.chat_id.as_ref()},"title":native.title,"about":native.about,
        "kind":if collision {None}else{native.kind.as_ref()},"state":state_name,"canJoin":context.is_some()});
    group_metadata::bounded(&result, 128 * 1024)?;
    if let Some(context) = context {
        state.join_reviews.insert(
            context,
            Proof {
                caller: job.caller.clone(),
                original: job.original.clone(),
                expires: job.expires.min(review.expires_at()),
                review,
            },
        );
        svc.start_invite_cleaner(&mut state, core);
    }
    Ok(result)
}
#[allow(clippy::too_many_arguments)]
async fn join(
    core: &Arc<Core>,
    svc: &Service,
    job: &Job,
    review: JoinReview,
    id: String,
    open: String,
    cancel: CancellationToken,
    actual: Arc<Actual>,
    locks: ThreadLocks,
) -> Result<Value> {
    check_db(core, job, &cancel, actual.clone()).await?;
    let outcome = core
        .host()
        .join_original_group(review, cancel.clone(), actual.clone(), job.expires)
        .await
        .map_err(|_| Failure::GroupJoinUnknown)?;
    job.check(core, &cancel)
        .map_err(|_| Failure::GroupJoinUnknown)?;
    match outcome {
        JoinOutcome::ApprovalRequested(ack) => {
            if ack.origin().storage() != &job.original.storage
                || ack.origin().account_id() != job.original.account()
                || Instant::now() >= ack.expires_at()
            {
                return Err(Failure::GroupJoinUnknown);
            }
            check_db(core, job, &cancel, actual).await?;
            drop(ack);
            Ok(json!({"approvalRequested":true}))
        }
        JoinOutcome::Refused(refused) => {
            // Only this unforgeable actual original terminal result qualifies.
            if refused.origin().storage() != &job.original.storage
                || refused.origin().account_id() != job.original.account()
                || Instant::now() >= refused.expires_at()
            {
                return Err(Failure::GroupJoinUnknown);
            }
            let failure = match refused.basis() {
                "not_dispatched" => Failure::GroupJoinNotDispatched,
                "telegram_rejected" => Failure::GroupJoinRejected,
                _ => return Err(Failure::GroupJoinUnknown),
            };
            drop(refused);
            check_db(core, job, &cancel, actual)
                .await
                .map_err(|_| Failure::GroupJoinUnknown)?;
            Err(failure)
        }
        JoinOutcome::Acknowledged(ack) => {
            // Account lane is already held. Only NOW acquire the actual new
            // whole-thread mutex from the existing coordination map.
            let guard =
                crate::actions::thread_lock(&locks, job.original.account(), ack.chat_id(), None)?;
            struct NewThread {
                _actual: Arc<Actual>,
                _guard: tokio::sync::OwnedMutexGuard<()>,
            }
            let thread = Arc::new(NewThread {
                _actual: actual.clone(),
                _guard: guard,
            });
            job.check(core, &cancel)?;
            let observed = core
                .host()
                .read_joined_group(ack, cancel.clone(), thread.clone())
                .await
                .map_err(|_| Failure::GroupJoinUnknown)?;
            job.check(core, &cancel)?;
            let original = job.original.clone();
            let current = core.clone();
            let expiry = job.expires;
            let token = cancel.clone();
            let caller = job.caller.clone();
            #[cfg(test)]
            let hook = svc.join_adopt.lock().unwrap().clone();
            let row = Arc::new(
                core.ingest_joined_group(
                    observed,
                    Arc::new(move || {
                        #[cfg(test)]
                        if hook.as_ref().is_some_and(|h| !h()) {
                            return false;
                        }
                        !token.is_cancelled()
                            && !caller.is_cancelled()
                            && Instant::now() < expiry
                            && original.live(&current).is_ok()
                    }),
                )
                .await?,
            );
            check_db(core, job, &cancel, actual).await?;
            if !core.joined_group_row_is_current(&row).await? {
                return Err(Failure::GroupJoinUnknown);
            }
            job.check(core, &cancel)?;
            let mut state = svc.state();
            if state.closed {
                return Err(Failure::GroupJoinUnknown);
            }
            job.check(core, &cancel)?;
            let receipt = state
                .join_receipts
                .get_mut(&id)
                .filter(|r| {
                    r.status == "pending"
                        && r.open_context == open
                        && r.original.storage == job.original.storage
                })
                .ok_or(Failure::GroupJoinUnknown)?;
            receipt.row = Some(row.clone());
            // Return routes only; first navigation still calls the pure Open API.
            Ok(
                json!({"thread":{"accountId":row.account_id(),"chatId":row.chat_id(),"topicId":null},"openContext":open}),
            )
        }
    }
}
#[cfg(test)]
#[path = "group_join_tests.rs"]
mod tests;
