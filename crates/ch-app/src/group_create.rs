//! Account-scoped ADR0069 choices, immutable review, one attempt and pure Open.
//! The shared settings service owns every actual job; human waits hold metadata.
use super::*;
use ch_core::{
    group_creation::CreatedGroupRow,
    host::{CreationCandidate, CreationOrigin, CreationOutcome, CreationReview},
};
use ch_protocol::group_create::GroupPreviewCreateParams;
use futures_util::FutureExt;
use std::{future::Future, panic::AssertUnwindSafe};

type ThreadLocks = Arc<Mutex<BTreeMap<String, std::sync::Weak<tokio::sync::Mutex<()>>>>>;
type OpenAdmission = (Arc<AccountGuard>, (Original, Arc<CreatedGroupRow>));
#[derive(Clone)]
struct Original {
    origin: Arc<CreationOrigin>,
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
pub(super) struct Choice {
    caller: CancellationToken,
    original: Original,
    items: Vec<CreationCandidate>,
    expires: Instant,
}
pub(super) struct Proof {
    caller: CancellationToken,
    original: Original,
    review: CreationReview,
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
retained!(Choice);
retained!(Proof);
// One combined64 entry reserves both attempt and independent routing token before
// dispatch. Only genuine sealed ingestion can attach the original nonclone row.
pub(super) struct Receipt {
    original: Original,
    pub(super) open_context: String,
    pub(super) status: &'static str,
    row: Option<Arc<CreatedGroupRow>>,
    expires: Instant,
    _title: String,
    _user_label: String,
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
    Choices,
    Review {
        context: String,
        user_id: String,
        title: String,
    },
    Create {
        context: String,
    },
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
fn positive(v: &str) -> bool {
    v.parse::<i64>().is_ok_and(|n| n > 0 && n.to_string() == v)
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
    pub(crate) async fn group_create(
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
        if let Operation::Review {
            context: c,
            user_id,
            title,
        } = &operation
            && (!context(c)
                || !positive(user_id)
                || (GroupPreviewCreateParams {
                    account_id: account.clone(),
                    user_id: user_id.clone(),
                    title: title.clone(),
                })
                .validate()
                .is_err())
        {
            self.chat_flags.invalidate_group_account(&account);
            return Err(Failure::Invalid);
        }
        if matches!(&operation,Operation::Create {context:c} if !context(c)) {
            self.chat_flags.invalidate_group_account(&account);
            return Err(Failure::Invalid);
        }
        let svc = self.chat_flags.clone();
        let permit = svc
            .slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| Failure::Conflict)?;
        // Detach EXACT original choice/review before common sibling invalidation.
        enum Detached {
            Choices,
            Review(Box<Choice>, String, String),
            Create(Box<Proof>, String, String),
        }
        let (account_guard, detached) = svc.admit_account(&account, |state| {
            state.prune_group_proofs();
            state
                .proofs
                .retain(|_, p| p.target.thread.account_id != account);
            match operation {
                Operation::Choices => {
                    if state.group_proof_count() >= LIMIT {
                        return Err(Failure::Conflict);
                    }
                    Ok(Detached::Choices)
                }
                Operation::Review {
                    context,
                    user_id,
                    title,
                } => {
                    let choice = state
                        .creation_choices
                        .get(&context)
                        .filter(|p| {
                            p.account() == account
                                && p.retained()
                                && p.items.iter().any(|i| i.user_id == user_id)
                        })
                        .ok_or(Failure::Conflict)?;
                    choice.original.live(&self.core)?;
                    let choice = state
                        .creation_choices
                        .remove(&context)
                        .ok_or(Failure::Conflict)?;
                    Ok(Detached::Review(Box::new(choice), user_id, title))
                }
                Operation::Create { context } => {
                    let proof = state
                        .creation_reviews
                        .get(&context)
                        .filter(|p| p.account() == account && p.retained())
                        .ok_or(Failure::Conflict)?;
                    proof.original.live(&self.core)?;
                    let open = fresh_token(state)?;
                    if open == context {
                        return Err(Failure::Internal);
                    }
                    let proof = state
                        .creation_reviews
                        .remove(&context)
                        .ok_or(Failure::Conflict)?;
                    // Replace its charged proof with ONE immutable attempted receipt.
                    state.creation_receipts.insert(
                        context.clone(),
                        Receipt {
                            original: proof.original.clone(),
                            open_context: open.clone(),
                            status: "pending",
                            row: None,
                            expires,
                            _title: proof.review.preview().title.clone(),
                            _user_label: proof
                                .review
                                .preview()
                                .user_label
                                .clone()
                                .ok_or(Failure::Conflict)?,
                            _account_label: proof.original.account_label.clone(),
                        },
                    );
                    Ok(Detached::Create(Box::new(proof), context, open))
                }
            }
        })?;
        // No account or thread is fabricated for an account-scoped operation.
        let original = match &detached {
            Detached::Choices => {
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
                    .capture_group_creation_origin(storage.clone())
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
            Detached::Review(p, ..) => p.original.clone(),
            Detached::Create(p, ..) => p.original.clone(),
        };
        let expires = match &detached {
            Detached::Create(p, ..) => expires.min(p.expires),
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
            Detached::Create(_, id, _) => Some(id.clone()),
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
                    Detached::Choices => {
                        choices(&core, &service, &job, worker_cancel.clone(), actual).await
                    }
                    Detached::Review(_, user, title) => {
                        review(
                            &core,
                            &service,
                            &job,
                            user,
                            title,
                            worker_cancel.clone(),
                            actual,
                        )
                        .await
                    }
                    Detached::Create(proof, id, open) => {
                        create(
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
                Failure::GroupCreateUnknown
            } else {
                Failure::Internal
            }));
            let result = if attempted
                && (result.is_ok()
                    || matches!(
                        result,
                        Err(Failure::GroupCreateNotDispatched | Failure::GroupCreateRejected)
                    ))
                && job.check(&core, &worker_cancel).is_err()
            {
                Err(Failure::GroupCreateUnknown)
            } else {
                result
            };
            // Every post-admission local/Host/DB/drain error is conservative. Only
            // private settled evidence in create() can issue a positive refusal.
            let mut result = if attempted {
                result.map_err(|e| match e {
                    Failure::GroupCreateNotDispatched | Failure::GroupCreateRejected => e,
                    _ => Failure::GroupCreateUnknown,
                })
            } else {
                result
            };
            if let Some(id) = receipt {
                let mut state = service.state();
                if let Some(r) = state.creation_receipts.get_mut(&id)
                    && r.status == "pending"
                {
                    if job.check(&core,&worker_cancel).is_err() {result=Err(Failure::GroupCreateUnknown);}
                    r.status = match &result {
                        Ok(_) => "acknowledged",
                        Err(Failure::GroupCreateNotDispatched | Failure::GroupCreateRejected) => {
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
                        .creation_receipts
                        .values_mut()
                        .filter(|r| r.original.account() == account && r.status == "pending")
                    {
                        r.status = "unknown";
                    }
                    return Err(Failure::GroupCreateUnknown);
                }
                return Err(error);
            }
        };
        receive_owned(receive, &caller, &cancel)
            .await
            .map_err(|_| {
                if attempted {
                    Failure::GroupCreateUnknown
                } else {
                    Failure::Unavailable
                }
            })?
    }
    pub(crate) async fn open_created_group(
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
        // Open never invalidates/consumes creation authority or changes receipt status.
        let (account_guard, (original, row)) = svc.admit_open(&account, &open)?;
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
            let valid = core.created_group_row_is_current(&row).await?;
            let _held = actual;
            original.live(&core)?;
            if !valid || worker_cancel.is_cancelled() || worker_caller.is_cancelled() {
                return Err(Failure::Missing);
            }
            let state = service.state();
            if state.closed
                || !state.creation_receipts.values().any(|r| {
                    r.open_context == open
                        && r.status == "acknowledged"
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
    fn admit_open(self: &Arc<Self>, account: &str, open: &str) -> Result<OpenAdmission> {
        let mut state = self.state();
        if state.closed {
            return Err(Failure::Unavailable);
        }
        if state.accounts.contains(account) {
            return Err(Failure::Conflict);
        }
        let r = state
            .creation_receipts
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
async fn choices(
    core: &Arc<Core>,
    svc: &Service,
    job: &Job,
    cancel: CancellationToken,
    actual: Arc<Actual>,
) -> Result<Value> {
    let items = if job.original.origin.uses_cached_choices() {
        job.check(core, &cancel)?;
        let account = job.original.account().to_owned();
        let me = job.original.origin.self_id().to_owned();
        let read_owner = actual.clone();
        core.ingest().with_ingest(move |ingest| -> Result<_> {
            let _actual = read_owner;
            let mut rows = ingest.db().conn().prepare(
                "SELECT user_id, coalesce(nullif(display_name,''), trim(coalesce(first_name,'') || ' ' || coalesce(last_name,''))) \
                 FROM platform_handle WHERE account_id=?1 AND user_id<>?2 AND is_contact=1 \
                 AND is_bot IS NOT 1 AND is_deleted IS NOT 1 \
                 ORDER BY display_name COLLATE NOCASE, user_id LIMIT 128",
            ).map_err(ch_db::Error::from)?;
            let rows = rows.query_map([account, me], |row| Ok(CreationCandidate {
                user_id: row.get(0)?, label: row.get(1)?, username: None,
            })).map_err(ch_db::Error::from)?;
            let mut items = Vec::new();
            for row in rows {
                let item = row.map_err(ch_db::Error::from)?;
                if positive(&item.user_id) && item.label != item.user_id
                    && item.label.len() <= 256 && safe_label(&item.label)
                {
                    items.push(item);
                }
            }
            Ok(items)
        }).await??
    } else {
        core.host().read_group_creation_choices(
            &job.original.origin, cancel.clone(), actual.clone(), job.expires,
        ).await.map_err(|e| Failure::from(&e))?
    };
    check_db(core, job, &cancel, actual).await?;
    let projected: Vec<Value> = items
        .iter()
        .map(|i| json!({"userId":i.user_id,"label":i.label,"username":i.username}))
        .collect();
    let mut state = svc.state();
    job.check(core, &cancel)?;
    state.prune_group_proofs();
    if state.closed || state.group_proof_count() >= LIMIT {
        return Err(Failure::Conflict);
    }
    let context = fresh_token(&state)?;
    let result =
        json!({"accountId":job.original.account(),"choiceContext":context,"items":projected});
    group_metadata::bounded(&result, 128 * 1024)?;
    state.creation_choices.insert(
        context,
        Choice {
            caller: job.caller.clone(),
            original: job.original.clone(),
            items,
            expires: job.expires,
        },
    );
    Ok(result)
}
async fn review(
    core: &Arc<Core>,
    svc: &Service,
    job: &Job,
    user: String,
    title: String,
    cancel: CancellationToken,
    actual: Arc<Actual>,
) -> Result<Value> {
    let intent = GroupPreviewCreateParams {
        account_id: job.original.account().into(),
        title,
        user_id: user,
    };
    let review = core
        .host()
        .preview_group_creation(
            &job.original.origin,
            intent,
            cancel.clone(),
            actual.clone(),
            job.expires,
        )
        .await
        .map_err(|e| Failure::from(&e))?;
    check_db(core, job, &cancel, actual).await?;
    let native = review.preview();
    let mut state = svc.state();
    job.check(core, &cancel)?;
    state.prune_group_proofs();
    if state.closed {
        return Err(Failure::Unavailable);
    }
    let context = if native.can_create && state.group_proof_count() < LIMIT {
        Some(fresh_token(&state)?)
    } else {
        None
    };
    let result = json!({"accountId":job.original.account(),"context":context,"title":native.title,"userId":native.user_id,"userLabel":native.user_label,"kind":native.kind,"autoDeleteSeconds":native.auto_delete_seconds,"canCreate":context.is_some()});
    group_metadata::bounded(&result, 128 * 1024)?;
    if let Some(context) = context {
        state.creation_reviews.insert(
            context,
            Proof {
                caller: job.caller.clone(),
                original: job.original.clone(),
                expires: job.expires.min(review.expires_at()),
                review,
            },
        );
    }
    Ok(result)
}
#[allow(clippy::too_many_arguments)]
async fn create(
    core: &Arc<Core>,
    svc: &Service,
    job: &Job,
    review: CreationReview,
    id: String,
    open: String,
    cancel: CancellationToken,
    actual: Arc<Actual>,
    locks: ThreadLocks,
) -> Result<Value> {
    check_db(core, job, &cancel, actual.clone()).await?;
    let outcome = core
        .host()
        .create_original_group(review, cancel.clone(), actual.clone(), job.expires)
        .await
        .map_err(|_| Failure::GroupCreateUnknown)?;
    job.check(core, &cancel)
        .map_err(|_| Failure::GroupCreateUnknown)?;
    match outcome {
        CreationOutcome::Refused(refused) => {
            // Only this unforgeable actual original terminal result qualifies.
            if refused.origin().storage() != &job.original.storage
                || refused.origin().account_id() != job.original.account()
                || Instant::now() >= refused.expires_at()
            {
                return Err(Failure::GroupCreateUnknown);
            }
            let failure = match refused.basis() {
                "not_dispatched" => Failure::GroupCreateNotDispatched,
                "telegram_rejected" => Failure::GroupCreateRejected,
                _ => return Err(Failure::GroupCreateUnknown),
            };
            drop(refused);
            check_db(core, job, &cancel, actual)
                .await
                .map_err(|_| Failure::GroupCreateUnknown)?;
            Err(failure)
        }
        CreationOutcome::Acknowledged(ack) => {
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
                .read_created_group(ack, cancel.clone(), thread.clone())
                .await
                .map_err(|_| Failure::GroupCreateUnknown)?;
            job.check(core, &cancel)?;
            let original = job.original.clone();
            let current = core.clone();
            let expiry = job.expires;
            let token = cancel.clone();
            let caller = job.caller.clone();
            #[cfg(test)]
            let hook = svc.creation_adopt.lock().unwrap().clone();
            let row = Arc::new(
                core.ingest_created_group(
                    observed,
                    Arc::new(move || {
                        let live = !token.is_cancelled()
                            && !caller.is_cancelled()
                            && Instant::now() < expiry
                            && original.live(&current).is_ok();
                        #[cfg(test)]
                        let live = live && hook.as_ref().is_none_or(|h| h());
                        live
                    }),
                )
                .await?,
            );
            check_db(core, job, &cancel, actual).await?;
            if !core.created_group_row_is_current(&row).await? {
                return Err(Failure::GroupCreateUnknown);
            }
            job.check(core, &cancel)?;
            let mut state = svc.state();
            if state.closed {
                return Err(Failure::GroupCreateUnknown);
            }
            job.check(core, &cancel)?;
            let receipt = state
                .creation_receipts
                .get_mut(&id)
                .filter(|r| {
                    r.status == "pending"
                        && r.open_context == open
                        && r.original.storage == job.original.storage
                })
                .ok_or(Failure::GroupCreateUnknown)?;
            receipt.row = Some(row.clone());
            // Return routes only; first navigation still calls the pure Open API.
            Ok(
                json!({"thread":{"accountId":row.account_id(),"chatId":row.chat_id(),"topicId":null},"openContext":open}),
            )
        }
    }
}
#[cfg(test)]
#[path = "group_create_tests.rs"]
mod tests;
