//! ADR0071: original A0, lease-free human review and one owned destructive job.
use super::*;
use ch_core::{clear_history::ClearHistoryConversation, host::ClearHistoryReview};
use futures_util::FutureExt;
use std::panic::AssertUnwindSafe;

#[derive(Clone)]
pub(super) struct Watch {
    pub(super) account: String,
    pub(super) thread: Thread,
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
pub(super) struct Proof {
    thread: Thread,
    account_label: String,
    storage: AccountStorageObservation,
    observation: ClearHistoryConversation,
    review: ClearHistoryReview,
    watch: Watch,
}
impl Proof {
    pub(super) fn thread(&self)->&Thread {&self.thread}
    pub(super) fn live(&self) -> bool {
        self.watch.live() && !self.storage.is_revoked() && self.review.can_clear()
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
    boundary_id: Option<&'a str>,
    context: Option<&'a str>,
    can_clear: bool,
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
    let r = state.clear_receipts.get(id).ok_or(Failure::Missing)?;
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
    pub(super) fn invalidate_clear(&mut self, account: Option<&str>) {
        let matches = |a: &str| account.is_none_or(|account| account == a);
        let protected = self.clear_admission_reserved.clone();
        self.clear_reviews.retain(|_, p| {
            if matches(&p.watch.account) {
                p.watch.cancel.cancel();
                false
            } else {
                true
            }
        });
        self.clear_watches.retain(|id, watch| {
            if protected.as_ref()!=Some(id)&&matches(&watch.account) {
                watch.cancel.cancel();
                false
            } else {
                true
            }
        });
        for (id, receipt) in self
            .clear_receipts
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
    pub(super) fn prune_clear(&mut self) {
        self.clear_reviews.retain(|_, p| {
            let live = p.live();
            if !live {
                p.watch.cancel.cancel();
            }
            live
        });
        self.clear_watches.retain(|_, w| {
            let live = w.live();
            if !live {
                w.cancel.cancel();
            }
            live
        });
        self.clear_receipts
            .retain(|_, r| r.status != Status::Acknowledged || Instant::now() < r.watch.expires);
        for receipt in self.clear_receipts.values_mut() {
            if !receipt.watch.live() {
                receipt.watch.cancel.cancel();
                if receipt.status == Status::Pending {
                    receipt.status = Status::Unknown;
                }
            }
        }
    }
    pub(super) fn clear_cleanup(&mut self) -> Vec<(Instant, Vec<CancellationToken>)> {
        self.prune_clear();
        self.clear_watches
            .values()
            .chain(self.clear_reviews.values().map(|p| &p.watch))
            .chain(
                self.clear_receipts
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
            self.service.state().clear_watches.remove(&self.id);
            self.service.invite_wake.notify_one();
        }
    }
}
impl App {
    pub(crate) async fn review_clear_history(
        &self,
        thread: Thread,
        caller: CancellationToken,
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
            state.clear_watches.insert(id.clone(), watch.clone());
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
        let (account_guard, ()) = svc.admit_account(&thread.account_id, |state| {
            state.clear_admission_reserved=Some(id.clone());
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
                            boundary_id: None,
                            context: None,
                            can_clear: false,
                        })
                    };
                    if !work_watch.live() || observed_label.is_none() {
                        return unavailable();
                    }
                    let observation = match core
                        .capture_clear_history_conversation(&storage, &work_thread.chat_id)
                        .await
                    {
                        Ok(v) => v,
                        Err(_) => return unavailable(),
                    };
                    let origin = match core
                        .host()
                        .capture_clear_history_origin(observation.clone())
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
                    let actual = Arc::new(Actual {
                        _account: account_guard,
                        _guard: None,
                        _permit: permit,
                        _binding: binding,
                    });
                    let review = match core
                        .host()
                        .review_clear_history(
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
                        || !review.can_clear()
                        || !core.clear_history_is_ready(&observation).await?
                    {
                        return unavailable();
                    }
                    if !matches!(review.kind(), Some("dm" | "basicGroup"))
                        || !review.peer_label().is_some_and(safe_label)
                        || review.boundary_id().is_none()
                    {
                        return unavailable();
                    }
                    let result = value(ReviewResult {
                        thread: &work_thread,
                        account_label: &account_label,
                        peer_label: review.peer_label(),
                        kind: review.kind(),
                        boundary_id: review.boundary_id(),
                        context: Some(&work_id),
                        can_clear: true,
                    })?;
                    let mut state = service.state();
                    if state.closed
                        || !work_watch.live()
                        || !review.can_clear()
                        || !state.clear_watches.contains_key(&work_id)
                    {
                        return unavailable();
                    }
                    state.clear_watches.remove(&work_id);
                    state.clear_reviews.insert(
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
                let _ = send.send(result);
            });
            state.tasks.push(Task { cancel, handle });
        }
        let result = tokio::select! {biased;
            _=watch.cancel.cancelled()=>value(ReviewResult {thread:&thread,account_label:"Account",peer_label:None,kind:None,boundary_id:None,context:None,can_clear:false})?,
            result=receive=>result.map_err(|_|Failure::Unavailable)??,
        };
        if result["canClear"] == true {
            if !watch.live() || !svc.state().clear_reviews.get(&id).is_some_and(Proof::live) {
                return value(ReviewResult {
                    thread: &thread,
                    account_label: result["accountLabel"].as_str().unwrap_or("Account"),
                    peer_label: None,
                    kind: None,
                    boundary_id: None,
                    context: None,
                    can_clear: false,
                });
            }
            reservation.armed = false;
        }
        Ok(result)
    }
    pub(crate) fn clear_history_status(&self, attempt: String) -> Result<Value> {
        if !valid_context(&attempt) {
            return Err(Failure::Invalid);
        }
        // Pure retained lookup: no cleanup, expiry renewal, refresh or remote call.
        receipt(&self.chat_flags.state(), &attempt)
    }
    pub(crate) async fn clear_history(
        &self,
        thread: Thread,
        context: String,
        caller: CancellationToken,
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
        let admitted = svc.admit_account(&thread.account_id, |state| {
            state.prune_group_proofs();
            let proof = state
                .clear_reviews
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
                .clear_reviews
                .remove(&context)
                .ok_or(Failure::Conflict)?;
            proof.watch.extra.push(caller.clone());
            let mut safe = safe;
            safe.watch = proof.watch.clone();
            state
                .proofs
                .retain(|_, p| p.target.thread.account_id != thread.account_id);
            state.clear_admission_reserved = Some(attempt.clone());
            state.clear_receipts.insert(attempt.clone(), safe);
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
                if let Some(r) = state.clear_receipts.get_mut(&attempt) {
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
                    let actual = Arc::new(Actual {
                        _account: account_guard,
                        _guard: None,
                        _permit: permit,
                        _binding: binding,
                    });
                    // Real existing whole-thread coordinator SECOND, exact Core fence THIRD.
                    let thread = Arc::new(crate::actions::thread_lock(
                        &locks,
                        &proof.thread.account_id,
                        &proof.thread.chat_id,
                        None,
                    )?);
                    let guard = core.admit_clear_history(&proof.observation).await?;
                    if !proof.live() || worker_caller.is_cancelled() {
                        return Err(Failure::Unavailable);
                    }
                    let watch = proof.watch.clone();
                    let adoption_caller = worker_caller.clone();
                    let storage = proof.storage.clone();
                    #[cfg(test)]
                    let hook = service.clear_adopt.lock().unwrap().clone();
                    let adopt: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move || {
                        #[cfg(test)]
                        if hook.as_ref().is_some_and(|h| !h()) {
                            return false;
                        }
                        watch.live() && !storage.is_revoked() && !adoption_caller.is_cancelled()
                    });
                    let ack = core
                        .host()
                        .clear_original_history(
                            proof.review,
                            worker_cancel.clone(),
                            actual.clone(),
                            thread.clone(),
                            guard,
                        )
                        .await
                        .map_err(|e| Failure::from(&e))?;
                    core.apply_clear_history_ack(ack, adopt).await?;
                    Ok(())
                })
                .catch_unwind()
                .await
                .unwrap_or(Err(Failure::Internal));
                let mut state = service.state();
                if let Some(r) = state.clear_receipts.get_mut(&worker_id) {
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
#[path = "clear_history_tests.rs"]
mod tests;
