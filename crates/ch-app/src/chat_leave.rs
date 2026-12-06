//! ADR0074: exact original leave review and one owned non-destructive attempt.
use super::*;
use ch_core::{chat_leave::ChatLeaveConversation, host::ChatLeaveReview};
use futures_util::FutureExt;
use std::panic::AssertUnwindSafe;

#[derive(Clone)]
pub(super) struct Watch {
    pub(super) account: String,
    pub(super) thread: Thread,
    pub(super) admission: crate::RequestAdmission,
    pub(super) expires: Instant,
    pub(super) caller: CancellationToken,
    pub(super) cancel: CancellationToken,
    pub(super) extra: Vec<CancellationToken>,
}
impl Watch {
    fn live(&self) -> bool {
        Instant::now() < self.expires
            && !self.caller.is_cancelled()
            && !self.cancel.is_cancelled()
            && self.extra.iter().all(|token| !token.is_cancelled())
    }
}
struct LeaveActual {
    _account: Arc<AccountGuard>,
    _permit: tokio::sync::OwnedSemaphorePermit,
    _binding: AccountStorageBinding,
    _user: Arc<dyn Send + Sync>,
}
pub(super) struct Proof {
    thread: Thread,
    account_label: String,
    storage: AccountStorageObservation,
    observation: ChatLeaveConversation,
    review: ChatLeaveReview,
    watch: Watch,
}
impl Proof {
    pub(super) fn live(&self) -> bool {
        self.watch.live() && !self.storage.is_revoked() && self.review.can_leave()
    }
}
// Retained safe receipts carry no native tuple, proof, message or raw error.
// A pending/unknown receipt is never evicted, even after its actual work settles.
pub(super) struct Receipt {
    thread: Thread,
    status: Status,
    watch: Watch,
    _account_label: String,
    _peer_label: String,
}
#[derive(Clone, Copy, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Status {
    Pending,
    Acknowledged,
    Unknown,
}
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct ReviewResult<'a> {
    thread: &'a Thread,
    account_label: &'a str,
    peer_label: Option<&'a str>,
    kind: Option<&'a str>,
    context: Option<&'a str>,
    can_leave: bool,
}
#[derive(serde::Serialize)]
struct AttemptResult<'a> {
    thread: &'a Thread,
    attempt: &'a str,
    status: Status,
}
fn value(value: impl serde::Serialize) -> Result<Value> {
    let value = serde_json::to_value(value).map_err(|_| Failure::Internal)?;
    if serde_json::to_vec(&value)
        .map_err(|_| Failure::Internal)?
        .len()
        > 128 * 1024
    {
        return Err(Failure::Unsupported);
    }
    Ok(value)
}
fn receipt(state: &State, id: &str) -> Result<Value> {
    let r = state.leave_receipts.get(id).ok_or(Failure::Missing)?;
    value(AttemptResult {
        thread: &r.thread,
        attempt: id,
        status: r.status,
    })
}
fn safe_label(label: &str) -> bool {
    !label.trim().is_empty()&&label.len()<=32768&&!label.chars().any(|c|c.is_control()||matches!(c,'\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}
fn valid_context(value: &str) -> bool {
    value.len() == 32
        && value
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}
fn fresh(state: &State) -> Result<String> {
    let id = token().map_err(|_| Failure::Internal)?;
    if state.proofs.contains_key(&id) || state.group_token_exists(&id) {
        return Err(Failure::Conflict);
    }
    Ok(id)
}
impl State {
    pub(super) fn leave_keep(&self, keep: Option<&str>, thread: Option<&Thread>) -> Option<String> {
        keep.filter(|id| {
            self.leave_reviews
                .get(*id)
                .is_some_and(|p| Some(&p.thread) == thread && p.live())
        })
        .map(str::to_owned)
    }
    pub(super) fn leave_scopes(&self, account: Option<&str>, settings: bool) -> Vec<Thread> {
        let mut scopes = BTreeSet::new();
        for watch in self
            .leave_watches
            .values()
            .chain(self.leave_reviews.values().map(|p| &p.watch))
            .chain(
                self.leave_receipts
                    .values()
                    .filter(|r| r.status == Status::Pending && !r.watch.cancel.is_cancelled())
                    .map(|r| &r.watch),
            )
        {
            if account.is_none_or(|a| a == watch.account) {
                scopes.insert((
                    watch.thread.account_id.clone(),
                    watch.thread.chat_id.clone(),
                ));
            }
        }
        if settings {
            let threads = self
                .proofs
                .values()
                .map(|p| &p.target.thread)
                .chain(self.metadata.values().map(|p| p.thread()))
                .chain(self.photo.values().map(|p| p.thread()))
                .chain(self.photo_upload.values().map(|p| p.thread()))
                .chain(self.slow_mode.values().map(|p| p.thread()))
                .chain(self.invite.values().map(|p| p.thread()))
                .chain(self.permissions.values().map(|p| p.thread()))
                .chain(self.member_choices.values().map(|p| p.thread()))
                .chain(self.member_invites.values().map(|p| p.thread()))
                .chain(self.member_bans.values().map(|p| p.thread()))
                .chain(self.member_admins.values().map(|p| p.thread()))
                .chain(self.join_requests.values().map(|p| p.thread()))
                .chain(self.clear_reviews.values().map(|p| p.thread()))
                .chain(self.clear_watches.values().map(|w| &w.thread));
            for thread in threads {
                if account.is_none_or(|a| a == thread.account_id) {
                    scopes.insert((thread.account_id.clone(), thread.chat_id.clone()));
                }
            }
        }
        scopes
            .into_iter()
            .map(|(account_id, chat_id)| Thread {
                account_id,
                chat_id,
                topic_id: None,
            })
            .collect()
    }
    pub(super) fn invalidate_leave(&mut self, account: Option<&str>, keep: Option<&str>) {
        let matches = |a: &str| account.is_none_or(|account| account == a);
        let protected = keep.map(str::to_owned);
        self.leave_reviews.retain(|id, p| {
            if protected.as_deref() != Some(id.as_str()) && matches(&p.watch.account) {
                p.watch.cancel.cancel();
                false
            } else {
                true
            }
        });
        self.leave_watches.retain(|id, watch| {
            if protected.as_ref() != Some(id) && matches(&watch.account) {
                watch.cancel.cancel();
                false
            } else {
                true
            }
        });
        for (id, receipt) in self
            .leave_receipts
            .iter_mut()
            .filter(|(id, r)| protected.as_ref() != Some(*id) && matches(&r.watch.account))
        {
            let _ = id;
            receipt.watch.cancel.cancel();
            if receipt.status == Status::Pending {
                receipt.status = Status::Unknown;
            }
        }
    }
    pub(super) fn prune_leave(&mut self) {
        self.leave_reviews.retain(|_, p| {
            let live = p.live();
            if !live {
                p.watch.cancel.cancel();
            }
            live
        });
        self.leave_watches.retain(|_, w| {
            let live = w.live();
            if !live {
                w.cancel.cancel();
            }
            live
        });
        for receipt in self.leave_receipts.values_mut() {
            if !receipt.watch.live() {
                receipt.watch.cancel.cancel();
                if receipt.status == Status::Pending {
                    receipt.status = Status::Unknown;
                }
            }
        }
    }
    pub(super) fn leave_cleanup(&mut self) -> Vec<(Instant, Vec<CancellationToken>)> {
        self.prune_leave();
        self.leave_watches
            .values()
            .chain(self.leave_reviews.values().map(|p| &p.watch))
            .chain(
                self.leave_receipts
                    .values()
                    .filter(|r| !r.watch.cancel.is_cancelled())
                    .map(|r| &r.watch),
            )
            .map(|w| {
                let mut tokens = vec![w.caller.clone(), w.cancel.clone()];
                tokens.extend(w.extra.clone());
                (w.expires, tokens)
            })
            .collect()
    }
}
struct ReadReservation {
    service: Arc<Service>,
    id: String,
    watch: Watch,
    armed: bool,
}
impl Drop for ReadReservation {
    fn drop(&mut self) {
        if self.armed {
            self.watch.cancel.cancel();
            self.service.state().leave_watches.remove(&self.id);
            self.service.invite_wake.notify_one();
        }
    }
}
impl App {
    pub(crate) async fn review_chat_leave(
        &self,
        thread: Thread,
        caller: CancellationToken,
        admission: crate::RequestAdmission,
    ) -> Result<Value> {
        self.admit_sign_out_sibling(&thread.account_id);
        // Independent original admission and timer registration precede ANY await.
        let expires = Instant::now() + TTL;
        let svc = self.chat_flags.clone();
        svc.invalidate_group_account(&thread.account_id);
        if thread.topic_id.is_some()
            || !ch_protocol::common::is_valid_id(&thread.account_id)
            || !ch_protocol::common::is_valid_id(&thread.chat_id)
            || caller.is_cancelled()
        {
            return Err(Failure::Invalid);
        }
        let watch = Watch {
            account: thread.account_id.clone(),
            thread: thread.clone(),
            admission: admission.clone(),
            expires,
            caller: caller.clone(),
            cancel: CancellationToken::new(),
            extra: Vec::new(),
        };
        let id = {
            let mut state = svc.state();
            state.prune_group_proofs();
            if state.closed || state.group_proof_count() >= LIMIT {
                return Err(Failure::Conflict);
            }
            let id = fresh(&state)?;
            state.leave_watches.insert(id.clone(), watch.clone());
            svc.start_invite_cleaner(&mut state, &self.core);
            id
        };
        let mut reservation = ReadReservation {
            service: svc.clone(),
            id: id.clone(),
            watch: watch.clone(),
            armed: true,
        };
        let permit = svc
            .slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| Failure::Conflict)?;
        // Every external admission revokes older proof BEFORE capture/validation/await.
        // Preserve this same charged provisional watch through sibling invalidation.
        let user_guard = self.pinned.retain_chat_leave_account(&thread.account_id)?;
        let (account_guard, ()) = svc.admit_account(&thread.account_id, |state| {
            state.leave_admission_reserved = Some(id.clone());
            Ok(())
        })?;
        let cancel = watch.cancel.clone();
        let core = self.core.clone();
        let service = svc.clone();
        let work_watch = watch.clone();
        let work_id = id.clone();
        let work_thread = thread.clone();
        let (send, receive) = oneshot::channel();
        {
            let mut state = svc.state();
            if state.closed {
                return Err(Failure::Unavailable);
            }
            state.tasks.retain(|t| !t.handle.is_finished());
            // Every capture/read/DB await is inside this owned task. Lost callers
            // cancel authority while the SAME account lane/slot remains charged.
            let handle = tokio::spawn(async move {
                let result = AssertUnwindSafe(async {
                    let storage = core
                        .accounts()
                        .storage_observation_for(&work_thread.account_id)
                        .await?;
                    let observed_label = storage
                        .owner()
                        .label
                        .clone()
                        .or_else(|| {
                            core.host()
                                .account(&storage.owner().plugin_id, &work_thread.account_id)
                                .and_then(|a| a.me)
                                .and_then(|me| me.display_name)
                        })
                        .filter(|v| safe_label(v) && v != &work_thread.account_id);
                    let account_label = observed_label.clone().unwrap_or_else(|| "Account".into());
                    let unavailable = || {
                        value(ReviewResult {
                            thread: &work_thread,
                            account_label: &account_label,
                            peer_label: None,
                            kind: None,
                            context: None,
                            can_leave: false,
                        })
                    };
                    if !work_watch.live() || observed_label.is_none() {
                        return unavailable();
                    }
                    let observation = match core
                        .capture_chat_leave_conversation(&storage, &work_thread.chat_id)
                        .await
                    {
                        Ok(v) => v,
                        Err(_) => return unavailable(),
                    };
                    let origin = match core
                        .host()
                        .capture_chat_leave_origin(observation.clone())
                        .await
                    {
                        Ok(v) => v,
                        Err(_) => return unavailable(),
                    };
                    if !work_watch.live() {
                        return unavailable();
                    }
                    let binding = core
                        .accounts()
                        .storage_binding_for_observation(&storage)
                        .await?;
                    let actual = Arc::new(LeaveActual {
                        _account: account_guard,
                        _permit: permit,
                        _binding: binding,
                        _user: user_guard,
                    });
                    let review = match core
                        .host()
                        .review_chat_leave(
                            &origin,
                            work_watch.cancel.clone(),
                            actual.clone(),
                            work_watch.expires,
                        )
                        .await
                    {
                        Ok(v) => v,
                        Err(_) => return unavailable(),
                    };
                    if !work_watch.live()
                        || !review.can_leave()
                        || !core.chat_leave_is_ready(&observation).await?
                    {
                        return unavailable();
                    }
                    if !matches!(
                        review.kind(),
                        Some("basicGroup" | "supergroup" | "broadcast")
                    ) || !review.peer_label().is_some_and(safe_label)
                    {
                        return unavailable();
                    }
                    work_watch.admission.notify(&service.changes, &work_thread);
                    let result = value(ReviewResult {
                        thread: &work_thread,
                        account_label: &account_label,
                        peer_label: review.peer_label(),
                        kind: review.kind(),
                        context: Some(&work_id),
                        can_leave: true,
                    })?;
                    let mut state = service.state();
                    if state.closed
                        || !work_watch.live()
                        || !review.can_leave()
                        || !state.leave_watches.contains_key(&work_id)
                    {
                        return unavailable();
                    }
                    state.leave_watches.remove(&work_id);
                    state.leave_reviews.insert(
                        work_id.clone(),
                        Proof {
                            thread: work_thread.clone(),
                            account_label,
                            storage,
                            observation,
                            review,
                            watch: work_watch.clone(),
                        },
                    );
                    service.invite_wake.notify_one();
                    // AccountGuard::drop reacquires this same service mutex.
                    drop(state);
                    // Read actual holder drains before human receives metadata.
                    drop(actual);
                    Ok(result)
                })
                .catch_unwind()
                .await
                .unwrap_or(Err(Failure::Internal));
                if send.send(result).is_err() {
                    let mut state = service.state();
                    if let Some(proof) = state.leave_reviews.remove(&work_id) {
                        proof.watch.cancel.cancel();
                    }
                }
            });
            state.tasks.push(Task { cancel, handle });
        }
        let result = tokio::select! {biased;
            _=watch.cancel.cancelled()=>value(ReviewResult {thread:&thread,account_label:"Account",peer_label:None,kind:None,context:None,can_leave:false})?,
            result=receive=>result.map_err(|_|Failure::Unavailable)??,
        };
        if result["canLeave"] == true {
            if !watch.live() || !svc.state().leave_reviews.get(&id).is_some_and(Proof::live) {
                return value(ReviewResult {
                    thread: &thread,
                    account_label: result["accountLabel"].as_str().unwrap_or("Account"),
                    peer_label: None,
                    kind: None,
                    context: None,
                    can_leave: false,
                });
            }
            reservation.armed = false;
        }
        Ok(result)
    }
    pub(crate) fn discard_chat_leave(&self, thread: Thread, context: String) -> Result<Value> {
        if thread.topic_id.is_some() || !valid_context(&context) {
            return Err(Failure::Invalid);
        }
        let mut state = self.chat_flags.state();
        if state
            .leave_reviews
            .get(&context)
            .is_some_and(|p| p.thread == thread)
            && let Some(proof) = state.leave_reviews.remove(&context)
        {
            proof.watch.cancel.cancel();
        }
        self.chat_flags.invite_wake.notify_one();
        Ok(Value::Null)
    }
    pub(crate) fn chat_leave_status(&self, attempt: String) -> Result<Value> {
        if !valid_context(&attempt) {
            return Err(Failure::Invalid);
        }
        // Pure retained lookup: no cleanup, expiry renewal, refresh or remote call.
        receipt(&self.chat_flags.state(), &attempt)
    }
    pub(crate) async fn leave_chat(
        &self,
        thread: Thread,
        context: String,
        caller: CancellationToken,
        admission: crate::RequestAdmission,
    ) -> Result<Value> {
        self.admit_sign_out_sibling(&thread.account_id);
        if thread.topic_id.is_some() || !valid_context(&context) || caller.is_cancelled() {
            self.chat_flags.invalidate_group_account(&thread.account_id);
            return Err(Failure::Invalid);
        }
        let svc = self.chat_flags.clone();
        let permit = svc.slots.clone().try_acquire_owned().map_err(|_| {
            svc.invalidate_group_account(&thread.account_id);
            Failure::Conflict
        })?;
        // Account lane FIRST. Consume sole original proof before sibling invalidation.
        let user_guard = match self.pinned.retain_chat_leave_account(&thread.account_id) {
            Ok(guard) => guard,
            Err(error) => {
                svc.invalidate_group_account(&thread.account_id);
                return Err(error);
            }
        };
        let admitted = svc.admit_account(&thread.account_id, |state| {
            state.prune_group_proofs();
            let proof = state
                .leave_reviews
                .get(&context)
                .filter(|p| p.thread == thread && p.live())
                .ok_or(Failure::Conflict)?;
            let attempt = fresh(state)?;
            let safe = Receipt {
                thread: thread.clone(),
                status: Status::Pending,
                watch: proof.watch.clone(),
                _account_label: proof.account_label.clone(),
                _peer_label: proof.review.peer_label().ok_or(Failure::Conflict)?.into(),
            };
            // Validate and serialize the complete safe receipt before remote admission.
            value(AttemptResult {
                thread: &safe.thread,
                attempt: &attempt,
                status: safe.status,
            })?;
            let mut proof = state
                .leave_reviews
                .remove(&context)
                .ok_or(Failure::Conflict)?;
            proof.watch.extra.push(caller.clone());
            proof.watch.admission = admission.clone();
            let mut safe = safe;
            safe.watch = proof.watch.clone();
            state
                .proofs
                .retain(|_, p| p.target.thread.account_id != thread.account_id);
            state.leave_admission_reserved = Some(attempt.clone());
            state.leave_receipts.insert(attempt.clone(), safe);
            Ok((proof, attempt))
        });
        let (account_guard, (proof, attempt)) = match admitted {
            Ok(v) => v,
            Err(e) => {
                svc.invalidate_group_account(&thread.account_id);
                return Err(e);
            }
        };
        {
            let mut state = svc.state();
            svc.start_invite_cleaner(&mut state, &self.core);
        }
        let pending = receipt(&svc.state(), &attempt)?;
        let cancel = proof.watch.cancel.clone();
        let core = self.core.clone();
        let service = svc.clone();
        let locks = self.action_locks.clone();
        let worker_id = attempt.clone();
        let worker_cancel = cancel.clone();
        let worker_caller = caller.clone();
        {
            let mut state = svc.state();
            if state.closed {
                if let Some(r) = state.leave_receipts.get_mut(&attempt) {
                    r.status = Status::Unknown;
                    r.watch.cancel.cancel();
                }
                return receipt(&state, &attempt);
            }
            let handle = tokio::spawn(async move {
                let result = AssertUnwindSafe(async {
                    if !proof.live() || worker_caller.is_cancelled() {
                        return Err(Failure::Unavailable);
                    }
                    let binding = core
                        .accounts()
                        .storage_binding_for_observation(&proof.storage)
                        .await?;
                    let actual = Arc::new(LeaveActual {
                        _account: account_guard,
                        _permit: permit,
                        _binding: binding,
                        _user: user_guard,
                    });
                    // Real existing whole-thread coordinator SECOND, exact Core fence THIRD.
                    let thread = Arc::new(crate::actions::thread_lock(
                        &locks,
                        &proof.thread.account_id,
                        &proof.thread.chat_id,
                        None,
                    )?);
                    let guard = core.admit_chat_leave(&proof.observation).await?;
                    if !proof.live() || worker_caller.is_cancelled() {
                        return Err(Failure::Unavailable);
                    }
                    let watch = proof.watch.clone();
                    let adoption_caller = worker_caller.clone();
                    let storage = proof.storage.clone();
                    #[cfg(test)]
                    let hook = service.leave_adopt.lock().unwrap().clone();
                    let adopt: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move || {
                        #[cfg(test)]
                        if hook.as_ref().is_some_and(|h| !h()) {
                            return false;
                        }
                        watch.live() && !storage.is_revoked() && !adoption_caller.is_cancelled()
                    });
                    let ack = core
                        .host()
                        .leave_original_chat(
                            proof.review,
                            worker_cancel.clone(),
                            actual.clone(),
                            thread.clone(),
                            guard,
                        )
                        .await
                        .map_err(|e| Failure::from(&e))?;
                    core.complete_chat_leave_ack(ack, adopt).await?;
                    Ok(())
                })
                .catch_unwind()
                .await
                .unwrap_or(Err(Failure::Internal));
                let mut state = service.state();
                if let Some(r) = state.leave_receipts.get_mut(&worker_id) {
                    r.status = if result.is_ok() && r.status == Status::Pending {
                        Status::Acknowledged
                    } else {
                        Status::Unknown
                    };
                }
                service.invite_wake.notify_one();
            });
            state.tasks.push(Task {
                cancel: cancel.clone(),
                handle,
            });
        }
        // The safe original pending receipt is available before completion. The
        // tracked task owns all actual work; status never repeats this dispatch.
        Ok(pending)
    }
}
#[cfg(test)]
#[path = "chat_leave_tests.rs"]
mod tests;
