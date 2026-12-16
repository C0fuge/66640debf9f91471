//! ADR0077: sealed original current-account sign-out and retained completion.
use super::*;
use ch_core::host::SignOutReview;
use futures_util::FutureExt;
use std::panic::AssertUnwindSafe;

#[derive(Clone)]
pub(super) struct Watch {
    account: String,
    expires: Instant,
    caller: CancellationToken,
    cancel: CancellationToken,
    extra: Vec<CancellationToken>,
}

#[cfg(all(test, target_os = "linux"))]
#[path = "account_sign_out_tests.rs"]
mod tests;
impl Watch {
    fn live(&self) -> bool {
        Instant::now() < self.expires
            && !self.caller.is_cancelled()
            && !self.cancel.is_cancelled()
            && self.extra.iter().all(|token| !token.is_cancelled())
    }
    #[cfg(test)]
    fn diagnostic(&self) -> String {
        format!(
            "unexpired={} caller_cancelled={} admission_cancelled={} extra_cancelled={}/{}",
            Instant::now() < self.expires,
            self.caller.is_cancelled(),
            self.cancel.is_cancelled(),
            self.extra.iter().filter(|token| token.is_cancelled()).count(),
            self.extra.len()
        )
    }
}
pub(super) struct Proof {
    storage: AccountStorageObservation,
    label: String,
    user: ch_protocol::sign_out::SignOutSelf,
    review: SignOutReview,
    watch: Watch,
}
impl Proof {
    fn live(&self) -> bool {
        self.watch.live() && !self.storage.is_revoked() && self.review.can_sign_out()
    }
}
#[derive(Clone, Copy, PartialEq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
enum Status {
    Pending,
    Acknowledged,
    Unknown,
}
pub(super) struct Receipt {
    watch: Watch,
    status: Status,
    _label: String,
    _user: ch_protocol::sign_out::SignOutSelf,
    // Isolated Actions evidence only; never included in the renderer receipt.
    #[cfg(test)]
    diagnostic: String,
}
#[cfg(test)]
impl Receipt {
    fn diagnose(&mut self, phase: &'static str, detail: &str) {
        self.diagnostic = format!("{phase}: {}", detail.chars().take(2048).collect::<String>());
    }
}
#[cfg(test)]
fn diagnose(service: &Service, attempt: &str, phase: &'static str, detail: &str) {
    if let Some(receipt) = service.state().account_sign_out_receipts.get_mut(attempt) {
        receipt.diagnose(phase, detail);
    }
}
struct Actual {
    _account: Arc<AccountGuard>,
    _binding: Option<AccountStorageBinding>,
    _user: Arc<dyn Send + Sync>,
    _folder: Arc<dyn Send + Sync>,
    _directory: crate::DirectoryLifetime,
    // Release the slot only after this same allocation's storage/sibling/root
    // owners have dropped. An available slot must not precede its own drain.
    _permit: tokio::sync::OwnedSemaphorePermit,
}
fn opaque(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}
fn safe_label(label: &str) -> bool {
    !label.trim().is_empty()&&label.len()<=32768&&!label.chars().any(|c|c.is_control()||matches!(c,'\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}
fn fresh(service: &Service, state: &State) -> Result<String> {
    // Nonwrapping per-original service sequence prevents old equal random IDs
    // from ever naming a replacement context after discard/account ABA.
    let sequence = service
        .pinned_sequence
        .try_update(
            std::sync::atomic::Ordering::Relaxed,
            std::sync::atomic::Ordering::Relaxed,
            |value| value.checked_add(1),
        )
        .map_err(|_| Failure::Conflict)?;
    let random = token().map_err(|_| Failure::Internal)?;
    let id = format!("{}{sequence:016x}", &random[..16]);
    if state.proofs.contains_key(&id) || state.group_token_exists(&id) {
        return Err(Failure::Conflict);
    }
    Ok(id)
}
// Native's 128KiB review plus its opaque context must still fit the original
// 132KiB transport frame, including worst-case 128-byte escaped request ID.
fn bounded(value: Value) -> Result<Value> {
    if serde_json::to_vec(&value)
        .map_err(|_| Failure::Internal)?
        .len()
        > 128 * 1024
    {
        return Err(Failure::Unsupported);
    }
    let frame = json!({"id":"\\".repeat(128),"reply":{"ok":true,"value":value}});
    if serde_json::to_vec(&frame)
        .map_err(|_| Failure::Internal)?
        .len()
        > 132 * 1024
    {
        return Err(Failure::Unsupported);
    }
    Ok(frame["reply"]["value"].clone())
}
fn review_value(
    account: &str,
    label: &str,
    user: Option<&ch_protocol::sign_out::SignOutSelf>,
    context: Option<&str>,
) -> Result<Value> {
    if user.is_some() != context.is_some() {
        return Err(Failure::Internal);
    }
    bounded(
        json!({"accountId":account,"accountLabel":label,"userLabel":user.map(|u|&u.display_name),"context":context,"canSignOut":context.is_some()}),
    )
}

fn receipt(state: &State, id: &str) -> Result<Value> {
    let r = state
        .account_sign_out_receipts
        .get(id)
        .ok_or(Failure::Missing)?;
    bounded(json!({"accountId":r.watch.account,"attempt":id,"status":r.status}))
}
impl State {
    pub(super) fn account_sign_out_count(&self) -> usize {
        self.account_sign_out_reviews.len()
            + self.account_sign_out_receipts.len()
            + self.account_sign_out_watches.len()
    }
    pub(super) fn account_sign_out_token(&self, id: &str) -> bool {
        self.account_sign_out_reviews.contains_key(id)
            || self.account_sign_out_receipts.contains_key(id)
            || self.account_sign_out_watches.contains_key(id)
    }
    pub(super) fn invalidate_account_sign_out(
        &mut self,
        account: Option<&str>,
        keep: Option<&str>,
    ) {
        let matches = |id: &str| account.is_none_or(|a| a == id);
        self.account_sign_out_reviews.retain(|id, p| {
            if Some(id.as_str()) != keep && matches(&p.watch.account) {
                p.watch.cancel.cancel();
                false
            } else {
                true
            }
        });
        self.account_sign_out_watches.retain(|id, w| {
            if Some(id.as_str()) != keep && matches(&w.account) {
                w.cancel.cancel();
                false
            } else {
                true
            }
        });
        for (id, r) in &mut self.account_sign_out_receipts {
            if Some(id.as_str()) != keep && matches(&r.watch.account) && r.status == Status::Pending
            {
                #[cfg(test)]
                r.diagnose("external_app_admission", &r.watch.diagnostic());
                r.watch.cancel.cancel();
                r.status = Status::Unknown;
            }
        }
    }
    pub(super) fn prune_account_sign_out(&mut self) {
        self.account_sign_out_reviews.retain(|_, p| {
            let live = p.live();
            if !live {
                p.watch.cancel.cancel();
            }
            live
        });
        self.account_sign_out_watches.retain(|_, w| {
            let live = w.live();
            if !live {
                w.cancel.cancel();
            }
            live
        });
        for r in self.account_sign_out_receipts.values_mut() {
            if r.status == Status::Pending && !r.watch.live() {
                #[cfg(test)]
                r.diagnose("pending_watch_expired_or_revoked", &r.watch.diagnostic());
                r.watch.cancel.cancel();
                r.status = Status::Unknown;
            }
        }
    }
    pub(super) fn account_sign_out_cleanup(&mut self) -> Vec<(Instant, Vec<CancellationToken>)> {
        self.prune_account_sign_out();
        self.account_sign_out_watches
            .values()
            .chain(self.account_sign_out_reviews.values().map(|p| &p.watch))
            .chain(
                self.account_sign_out_receipts
                    .values()
                    .filter(|r| r.status == Status::Pending)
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
impl Service {
    pub(crate) fn invalidate_account_sign_out_internal(&self, core: &Core, account: Option<&str>) {
        let mut state = self.state();
        let owners: Vec<_> = state
            .account_sign_out_reviews
            .values()
            .filter(|p| account.is_none_or(|a| a == p.watch.account))
            .map(|p| (p.storage.owner().plugin_id.clone(), p.watch.account.clone()))
            .collect();
        state.invalidate_account_sign_out(account, None);
        drop(state);
        for (plugin, account) in owners {
            core.host()
                .invalidate_account_sign_out_authority(&plugin, &account);
        }
        self.invite_wake.notify_one();
    }
    pub(crate) fn invalidate_account_sign_out_account(
        &self,
        core: &Core,
        account: Option<&str>,
        keep: Option<&str>,
        admission: &crate::RequestAdmission,
    ) {
        let mut state = self.state();
        let keep = keep
            .filter(|id| {
                state
                    .account_sign_out_reviews
                    .get(*id)
                    .is_some_and(|p| Some(p.watch.account.as_str()) == account && p.live())
            })
            .map(str::to_owned);
        let mut accounts: BTreeSet<_> = state
            .account_sign_out_reviews
            .values()
            .map(|p| p.watch.account.clone())
            .chain(
                state
                    .account_sign_out_watches
                    .values()
                    .map(|w| w.account.clone()),
            )
            .chain(
                state
                    .account_sign_out_receipts
                    .values()
                    .filter(|r| r.status == Status::Pending)
                    .map(|r| r.watch.account.clone()),
            )
            .filter(|id| account.is_none_or(|a| a == id))
            .collect();
        accounts.extend(account.map(str::to_owned));
        let owners: Vec<_> = state
            .account_sign_out_reviews
            .iter()
            .filter(|(id, p)| {
                Some(id.as_str()) != keep.as_deref() && account.is_none_or(|a| a == p.watch.account)
            })
            .map(|(_, p)| (p.storage.owner().plugin_id.clone(), p.watch.account.clone()))
            .collect();
        state.invalidate_account_sign_out(account, keep.as_deref());
        drop(state);
        for (plugin, account) in owners {
            core.host()
                .invalidate_account_sign_out_authority(&plugin, &account);
        }
        for account in accounts {
            admission.notify_account_sign_out(&self.changes, &account);
        }
        self.invite_wake.notify_one();
    }
}
struct Reservation {
    service: Arc<Service>,
    id: String,
    watch: Watch,
    armed: bool,
}
impl Drop for Reservation {
    fn drop(&mut self) {
        if self.armed {
            self.watch.cancel.cancel();
            let mut state = self.service.state();
            state.account_sign_out_watches.remove(&self.id);
            state.account_sign_out_reviews.remove(&self.id);
            self.service.invite_wake.notify_one();
        }
    }
}
impl App {
    pub(crate) async fn review_account_sign_out(
        &self,
        account: String,
        caller: CancellationToken,
        admission: crate::RequestAdmission,
    ) -> Result<Value> {
        let expires = admission.started + TTL;
        let svc = self.chat_flags.clone();
        svc.invalidate_account_sign_out_account(
            &self.core,
            ch_protocol::common::is_valid_id(&account).then_some(account.as_str()),
            None,
            &admission,
        );
        if ch_protocol::common::is_valid_id(&account) {
            admission.notify_account_sign_out(&svc.changes, &account);
        }
        if !ch_protocol::common::is_valid_id(&account)
            || caller.is_cancelled()
            || Instant::now() >= expires
        {
            return Err(Failure::Invalid);
        }
        self.pinned.invalidate_folder_management(Some(&account));
        svc.invalidate_group_account(&account);
        let watch = Watch {
            account: account.clone(),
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
            let id = fresh(&svc, &state)?;
            state
                .account_sign_out_watches
                .insert(id.clone(), watch.clone());
            svc.start_invite_cleaner(&mut state, &self.core);
            id
        };
        let mut reservation = Reservation {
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
        let user = self.pinned.retain_account_sign_out_account(&account)?;
        let folder_lane = self.pinned.retain_folder_rules_lane(&account)?;
        let (guard, ()) = svc.admit_account(&account, |state| {
            state.account_sign_out_reserved = Some(id.clone());
            Ok(())
        })?;
        let core = self.core.clone();
        let service = svc.clone();
        let work_watch = watch.clone();
        let work_id = id.clone();
        let work_account = account.clone();
        let directory = (self._lock.clone(), self._demo.clone());
        let (send, receive) = oneshot::channel();
        {
            let mut state = svc.state();
            if state.closed {
                return Err(Failure::Unavailable);
            }
            state.tasks.retain(|t| !t.handle.is_finished());
            let handle = tokio::spawn(async move {
                let result = AssertUnwindSafe(async {
                    let storage = core
                        .accounts()
                        .storage_observation_for(&work_account)
                        .await?;
                    if !work_watch.live() {
                        return Err(Failure::Conflict);
                    }
                    let observed_label = storage
                        .owner()
                        .label
                        .clone()
                        .filter(|s| safe_label(s) && s != &work_account);
                    let label = observed_label.clone().unwrap_or_else(|| "Account".into());
                    let unavailable = || review_value(&work_account, &label, None, None);
                    if observed_label.is_none() {
                        return unavailable();
                    }
                    let origin = match core
                        .host()
                        .capture_account_sign_out_origin(storage.clone())
                        .await
                    {
                        Ok(v) => v,
                        Err(_) => return unavailable(),
                    };
                    if !work_watch.live() || !origin.is_current() {
                        return Err(Failure::Conflict);
                    }
                    let binding = core
                        .accounts()
                        .storage_binding_for_observation(&storage)
                        .await?;
                    let actual = Arc::new(Actual {
                        _account: guard,
                        _binding: Some(binding),
                        _user: user,
                        _folder: folder_lane,
                        _directory: directory,
                        _permit: permit,
                    });
                    let read = match core
                        .host()
                        .read_original_account_sign_out(
                            &origin,
                            work_watch.cancel.clone(),
                            actual.clone(),
                            expires,
                        )
                        .await
                    {
                        Ok(v) => v,
                        Err(_) => return Err(Failure::Unavailable),
                    };
                    if !work_watch.live() || !read.is_current() {
                        return Err(Failure::Conflict);
                    }
                    if !read.can_sign_out() {
                        return unavailable();
                    }
                    let mut state = service.state();
                    state.prune_group_proofs();
                    if state.closed
                        || !work_watch.live()
                        || !read.is_current()
                        || !state.account_sign_out_watches.contains_key(&work_id)
                    {
                        return Err(Failure::Conflict);
                    }
                    let user = read.self_user().ok_or(Failure::Unsupported)?.clone();
                    if user.validate().is_err() {
                        return Err(Failure::Unsupported);
                    }
                    let result = review_value(&work_account, &label, Some(&user), Some(&work_id))?;
                    let mut watch = work_watch.clone();
                    watch.expires = watch.expires.min(read.expires_at());
                    watch.extra.push(storage.revocation());
                    let run = core
                        .host()
                        .running_account_token(&storage.owner().plugin_id, &work_account)
                        .ok_or(Failure::Unavailable)?;
                    watch.extra.push(run);
                    // No await after this final original check and publication.
                    if !watch.live() || !read.is_current() {
                        return Err(Failure::Conflict);
                    }
                    let review = read.into_review();
                    state.account_sign_out_watches.remove(&work_id);
                    state.account_sign_out_reviews.insert(
                        work_id.clone(),
                        Proof {
                            storage,
                            label: label.clone(),
                            user,
                            review,
                            watch,
                        },
                    );
                    service.invite_wake.notify_one();
                    drop(state);
                    drop(actual);
                    Ok(result)
                })
                .catch_unwind()
                .await
                .unwrap_or(Err(Failure::Internal));
                if send.send(result).is_err() {
                    let mut state = service.state();
                    if let Some(p) = state.account_sign_out_reviews.remove(&work_id) {
                        p.watch.cancel.cancel();
                    }
                }
            });
            state.tasks.push(Task {
                cancel: watch.cancel.clone(),
                handle,
            });
        }
        let result = tokio::select! {biased;_=watch.cancel.cancelled()=>return Err(Failure::Conflict),result=receive=>result.map_err(|_|Failure::Unavailable)??};
        if result["canSignOut"] == true {
            if !watch.live()
                || !svc
                    .state()
                    .account_sign_out_reviews
                    .get(&id)
                    .is_some_and(Proof::live)
            {
                return Err(Failure::Conflict);
            }
            reservation.armed = false;
        }
        Ok(result)
    }
    pub(crate) fn discard_account_sign_out(
        &self,
        account: String,
        context: String,
    ) -> Result<Value> {
        if !ch_protocol::common::is_valid_id(&account) || !opaque(&context) {
            return Err(Failure::Invalid);
        }
        let mut state = self.chat_flags.state();
        if state
            .account_sign_out_reviews
            .get(&context)
            .is_some_and(|p| p.watch.account == account)
            && let Some(p) = state.account_sign_out_reviews.remove(&context)
        {
            p.watch.cancel.cancel();
        }
        self.chat_flags.invite_wake.notify_one();
        Ok(Value::Null)
    }
    pub(crate) fn account_sign_out_status(&self, attempt: String) -> Result<Value> {
        if !opaque(&attempt) {
            return Err(Failure::Invalid);
        }
        // Pure retained lookup: no cleanup, RPC, invalidation, retry or renewal.
        receipt(&self.chat_flags.state(), &attempt)
    }
    pub(crate) async fn sign_out_account(
        &self,
        account: String,
        context: String,
        caller: CancellationToken,
        admission: crate::RequestAdmission,
    ) -> Result<Value> {
        let svc = self.chat_flags.clone();
        svc.invalidate_account_sign_out_account(
            &self.core,
            ch_protocol::common::is_valid_id(&account).then_some(account.as_str()),
            Some(&context),
            &admission,
        );
        if !ch_protocol::common::is_valid_id(&account) || !opaque(&context) || caller.is_cancelled()
        {
            return Err(Failure::Invalid);
        }
        let permit = svc.slots.clone().try_acquire_owned().map_err(|_| {
            svc.invalidate_group_account(&account);
            Failure::Conflict
        })?;
        let user = self
            .pinned
            .retain_account_sign_out_account(&account)
            .inspect_err(|_| svc.invalidate_group_account(&account))?;
        let folder_lane = self
            .pinned
            .retain_folder_rules_lane(&account)
            .inspect_err(|_| svc.invalidate_group_account(&account))?;
        let (guard, (proof, attempt)) = svc.admit_account(&account, |state| {
            state.prune_group_proofs();
            let proof = state
                .account_sign_out_reviews
                .get(&context)
                .filter(|p| p.watch.account == account && p.live())
                .ok_or(Failure::Conflict)?;
            let attempt = fresh(&svc, state)?;
            let mut safe = Receipt {
                watch: proof.watch.clone(),
                status: Status::Pending,
                _label: proof.label.clone(),
                _user: proof.user.clone(),
                #[cfg(test)]
                diagnostic: "reserved".into(),
            };
            // The consumed final retires this exact run itself. Read-only run
            // revocation tokens cannot veto that planned own transition. The
            // sealed Host continuation independently rejects every foreign one.
            safe.watch.extra.clear();
            safe.watch.extra.push(caller.clone());
            bounded(json!({"accountId":account,"attempt":attempt,"status":"pending"}))?;
            // Consume exact original context and reserve receipt synchronously,
            // before any await or final/sibling admission can occur.
            let mut proof = state
                .account_sign_out_reviews
                .remove(&context)
                .ok_or(Failure::Conflict)?;
            proof.watch = safe.watch.clone();
            state
                .account_sign_out_receipts
                .insert(attempt.clone(), safe);
            state.account_sign_out_reserved = Some(attempt.clone());
            Ok((proof, attempt))
        })?;
        let pending = receipt(&svc.state(), &attempt)?;
        // Host's local consume uses the selected sealed review before any Host
        // sibling invalidation; renderer never supplies native IDs or its tuple.
        let watch = proof.watch.clone();
        let update = match self
            .core
            .host()
            .review_original_account_sign_out(proof.review)
        {
            Ok(update) => update,
            Err(error) => {
                #[cfg(not(test))]
                let _ = error;
                let mut state = svc.state();
                if let Some(r) = state.account_sign_out_receipts.get_mut(&attempt) {
                    #[cfg(test)]
                    r.diagnose("review_consume", &format!("{error:?}"));
                    r.status = Status::Unknown;
                    r.watch.cancel.cancel();
                }
                return receipt(&state, &attempt);
            }
        };
        let core = self.core.clone();
        let service = svc.clone();
        let work_id = attempt.clone();
        let work_watch = watch.clone();
        let directory = (self._lock.clone(), self._demo.clone());
        {
            let mut state = svc.state();
            svc.start_invite_cleaner(&mut state, &self.core);
            if state.closed {
                if let Some(r) = state.account_sign_out_receipts.get_mut(&attempt) {
                    #[cfg(test)]
                    r.diagnose("service_closed_before_spawn", "closed=true");
                    r.status = Status::Unknown;
                    r.watch.cancel.cancel();
                }
                return receipt(&state, &attempt);
            }
            // Sibling requests invalidate reviews as well. Media consumers
            // must only fence the original account's admitted sign-out.
            let _ = svc.changes.send(crate::Invalidation::AccountSignOutStarted {
                account_id: account.clone(),
            });
            let handle = tokio::spawn(async move {
                let result = AssertUnwindSafe(async {
                    if !work_watch.live() || !update.is_current() {
                        #[cfg(test)]
                        diagnose(&service, &work_id, "worker_original_precheck", &format!(
                            "{} update_current={}", work_watch.diagnostic(), update.is_current()
                        ));
                        return Err(Failure::Conflict);
                    }
                    // Accounts owns the exclusive original storage/lifecycle
                    // handoff. A consumer read binding here would deadlock or
                    // falsely make the same final look like unrelated live work.
                    let actual: Arc<dyn Send + Sync> = Arc::new(Actual {
                        _account: guard,
                        _binding: None,
                        _user: user,
                        _folder: folder_lane,
                        _directory: directory,
                        _permit: permit,
                    });
                    let continuation = core
                        .accounts()
                        .suspend_original_sign_out(&update, actual.clone())
                        .await
                        .map_err(|error| {
                            #[cfg(test)]
                            diagnose(&service, &work_id, "suspend_original_sign_out", &format!("{error:?}; {}", work_watch.diagnostic()));
                            #[cfg(not(test))]
                            let _ = error;
                            Failure::OutcomeUnknown
                        })?;
                    let ack = core
                        .host()
                        .sign_out_original_account(
                            update,
                            continuation,
                            work_watch.cancel.clone(),
                            actual.clone(),
                        )
                        .await
                        .map_err(|error| {
                            #[cfg(test)]
                            diagnose(&service, &work_id, "host_original_final", &format!("{error:?}; {}", work_watch.diagnostic()));
                            #[cfg(not(test))]
                            let _ = error;
                            Failure::OutcomeUnknown
                        })?;
                    if !work_watch.live() || !ack.is_current() {
                        #[cfg(test)]
                        diagnose(&service, &work_id, "received_ack_not_adoptable", &format!("{} ack_current={}", work_watch.diagnostic(), ack.is_current()));
                        return Err(Failure::OutcomeUnknown);
                    }
                    // Retain original actual allocation until final original ACK
                    // is adopted. App performs no session/key/file/cache deletion.
                    let mut state = service.state();
                    if !state.closed
                        && work_watch.live()
                        && ack.is_current()
                        && let Some(r) = state.account_sign_out_receipts.get_mut(&work_id)
                        && r.status == Status::Pending
                    {
                        r.status = Status::Acknowledged;
                    }
                    drop(state);
                    drop(ack);
                    drop(actual);
                    Ok(())
                })
                .catch_unwind()
                .await;
                #[cfg(test)]
                if result.is_err() {
                    diagnose(&service, &work_id, "worker_panicked", "no panic payload retained");
                }
                let result = result.unwrap_or(Err(Failure::Internal));
                let mut state = service.state();
                if result.is_err()
                    && let Some(r) = state.account_sign_out_receipts.get_mut(&work_id)
                {
                    r.status = Status::Unknown;
                }
                service.invite_wake.notify_one();
            });
            state.tasks.push(Task {
                cancel: watch.cancel.clone(),
                handle,
            });
        }
        admission.notify_account_sign_out(&svc.changes, &account);
        Ok(pending)
    }
}
