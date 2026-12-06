//! ADR0075: detached complete original roster and one retained account attempt.
use super::*;
use ch_core::host::PinnedOrderReview;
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
impl Watch {
    fn live(&self) -> bool {
        Instant::now() < self.expires
            && !self.caller.is_cancelled()
            && !self.cancel.is_cancelled()
            && self.extra.iter().all(|token| !token.is_cancelled())
    }
}
#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct Item {
    item_id: String,
    label: String,
    kind: String,
}
pub(super) struct Proof {
    storage: AccountStorageObservation,
    label: String,
    items: Vec<Item>,
    peers: Vec<String>,
    review: PinnedOrderReview,
    watch: Watch,
}
impl Proof {
    fn live(&self) -> bool {
        self.watch.live() && !self.storage.is_revoked() && self.review.can_reorder()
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
    _original: Vec<Item>,
    _submitted: Vec<Item>,
}
struct Actual {
    _account: Arc<AccountGuard>,
    _permit: tokio::sync::OwnedSemaphorePermit,
    _binding: AccountStorageBinding,
    _user: Arc<dyn Send + Sync>,
    _directory: crate::DirectoryLifetime,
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
// Native's 128KiB review plus opaque item IDs must still fit the original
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
    items: &[Item],
    context: Option<&str>,
) -> Result<Value> {
    bounded(
        json!({"accountId":account,"accountLabel":label,"folder":"inbox","items":items,"context":context,"canReorder":context.is_some()}),
    )
}
fn receipt(state: &State, id: &str) -> Result<Value> {
    let r = state.pinned_receipts.get(id).ok_or(Failure::Missing)?;
    bounded(json!({"accountId":r.watch.account,"attempt":id,"status":r.status}))
}
impl State {
    pub(super) fn pinned_count(&self) -> usize {
        self.pinned_reviews.len() + self.pinned_receipts.len() + self.pinned_watches.len()
    }
    pub(super) fn pinned_token(&self, id: &str) -> bool {
        self.pinned_reviews.contains_key(id)
            || self.pinned_receipts.contains_key(id)
            || self.pinned_watches.contains_key(id)
            || self
                .pinned_reviews
                .values()
                .any(|p| p.items.iter().any(|item| item.item_id == id))
    }
    pub(super) fn invalidate_pinned(&mut self, account: Option<&str>, keep: Option<&str>) {
        let matches = |id: &str| account.is_none_or(|a| a == id);
        self.pinned_reviews.retain(|id, p| {
            if Some(id.as_str()) != keep && matches(&p.watch.account) {
                p.watch.cancel.cancel();
                false
            } else {
                true
            }
        });
        self.pinned_watches.retain(|id, w| {
            if Some(id.as_str()) != keep && matches(&w.account) {
                w.cancel.cancel();
                false
            } else {
                true
            }
        });
        for (id, r) in &mut self.pinned_receipts {
            if Some(id.as_str()) != keep && matches(&r.watch.account) && r.status == Status::Pending
            {
                r.watch.cancel.cancel();
                r.status = Status::Unknown;
            }
        }
    }
    pub(super) fn prune_pinned(&mut self) {
        self.pinned_reviews.retain(|_, p| {
            let live = p.live();
            if !live {
                p.watch.cancel.cancel();
            }
            live
        });
        self.pinned_watches.retain(|_, w| {
            let live = w.live();
            if !live {
                w.cancel.cancel();
            }
            live
        });
        for r in self.pinned_receipts.values_mut() {
            if r.status == Status::Pending && !r.watch.live() {
                r.watch.cancel.cancel();
                r.status = Status::Unknown;
            }
        }
    }
    pub(super) fn pinned_cleanup(&mut self) -> Vec<(Instant, Vec<CancellationToken>)> {
        self.prune_pinned();
        self.pinned_watches
            .values()
            .chain(self.pinned_reviews.values().map(|p| &p.watch))
            .chain(
                self.pinned_receipts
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
    pub(crate) fn invalidate_pinned_account(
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
                    .pinned_reviews
                    .get(*id)
                    .is_some_and(|p| Some(p.watch.account.as_str()) == account && p.live())
            })
            .map(str::to_owned);
        let mut accounts: BTreeSet<_> = state
            .pinned_reviews
            .values()
            .map(|p| p.watch.account.clone())
            .chain(state.pinned_watches.values().map(|w| w.account.clone()))
            .chain(
                state
                    .pinned_receipts
                    .values()
                    .filter(|r| r.status == Status::Pending)
                    .map(|r| r.watch.account.clone()),
            )
            .filter(|id| account.is_none_or(|a| a == id))
            .collect();
        accounts.extend(account.map(str::to_owned));
        let owners: Vec<_> = state
            .pinned_reviews
            .iter()
            .filter(|(id, p)| {
                Some(id.as_str()) != keep.as_deref() && account.is_none_or(|a| a == p.watch.account)
            })
            .map(|(_, p)| (p.storage.owner().plugin_id.clone(), p.watch.account.clone()))
            .collect();
        state.invalidate_pinned(account, keep.as_deref());
        drop(state);
        for (plugin, account) in owners {
            core.host()
                .invalidate_pinned_order_authority(&plugin, &account);
        }
        for account in accounts {
            admission.notify_pinned(&self.changes, &account);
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
            state.pinned_watches.remove(&self.id);
            state.pinned_reviews.remove(&self.id);
            self.service.invite_wake.notify_one();
        }
    }
}
impl App {
    pub(crate) async fn review_pinned_order(
        &self,
        account: String,
        caller: CancellationToken,
        admission: crate::RequestAdmission,
    ) -> Result<Value> {
        self.admit_sign_out_sibling(&account);
        let expires = admission.started + TTL;
        let svc = self.chat_flags.clone();
        if ch_protocol::common::is_valid_id(&account) {
            admission.notify_pinned(&svc.changes, &account);
        }
        if !ch_protocol::common::is_valid_id(&account)
            || caller.is_cancelled()
            || Instant::now() >= expires
        {
            return Err(Failure::Invalid);
        }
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
            state.pinned_watches.insert(id.clone(), watch.clone());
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
        let user = self.pinned.retain_pinned_order_account(&account)?;
        let (guard, ()) = svc.admit_account(&account, |state| {
            state.pinned_reserved = Some(id.clone());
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
                    let unavailable = || review_value(&work_account, &label, &[], None);
                    if observed_label.is_none() {
                        return unavailable();
                    }
                    let origin = match core
                        .host()
                        .capture_pinned_order_origin(storage.clone())
                        .await
                    {
                        Ok(v) => v,
                        Err(_) => return unavailable(),
                    };
                    if !work_watch.live() || !origin.is_current() {
                        return unavailable();
                    }
                    let binding = core
                        .accounts()
                        .storage_binding_for_observation(&storage)
                        .await?;
                    let actual = Arc::new(Actual {
                        _account: guard,
                        _permit: permit,
                        _binding: binding,
                        _user: user,
                        _directory: directory,
                    });
                    let read = match core
                        .host()
                        .read_original_pinned_order(
                            &origin,
                            work_watch.cancel.clone(),
                            actual.clone(),
                            expires,
                        )
                        .await
                    {
                        Ok(v) => v,
                        Err(_) => return unavailable(),
                    };
                    if !work_watch.live() || !read.is_current() {
                        return unavailable();
                    }
                    if !read.can_reorder() {
                        return unavailable();
                    }
                    let mut state = service.state();
                    state.prune_group_proofs();
                    if state.closed
                        || !work_watch.live()
                        || !read.is_current()
                        || !state.pinned_watches.contains_key(&work_id)
                    {
                        return unavailable();
                    }
                    let mut used = BTreeSet::new();
                    let mut items = Vec::new();
                    let mut peers = Vec::new();
                    for item in read.items() {
                        if !safe_label(&item.label) {
                            return Err(Failure::Unsupported);
                        }
                        let item_id = fresh(&service, &state)?;
                        if item_id == work_id || !used.insert(item_id.clone()) {
                            return Err(Failure::Conflict);
                        }
                        items.push(Item {
                            item_id,
                            label: item.label.clone(),
                            kind: item.kind.clone(),
                        });
                        peers.push(item.chat_id.clone());
                    }
                    if !(2..=64).contains(&items.len()) {
                        return Err(Failure::Unsupported);
                    }
                    let result = review_value(&work_account, &label, &items, Some(&work_id))?;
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
                        return unavailable();
                    }
                    let review = read.into_review();
                    state.pinned_watches.remove(&work_id);
                    state.pinned_reviews.insert(
                        work_id.clone(),
                        Proof {
                            storage,
                            label: label.clone(),
                            items,
                            peers,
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
                    if let Some(p) = state.pinned_reviews.remove(&work_id) {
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
        if result["canReorder"] == true {
            if !watch.live() || !svc.state().pinned_reviews.get(&id).is_some_and(Proof::live) {
                return Err(Failure::Conflict);
            }
            reservation.armed = false;
        }
        Ok(result)
    }
    pub(crate) fn discard_pinned_order(&self, account: String, context: String) -> Result<Value> {
        if !ch_protocol::common::is_valid_id(&account) || !opaque(&context) {
            return Err(Failure::Invalid);
        }
        let mut state = self.chat_flags.state();
        if state
            .pinned_reviews
            .get(&context)
            .is_some_and(|p| p.watch.account == account)
            && let Some(p) = state.pinned_reviews.remove(&context)
        {
            p.watch.cancel.cancel();
        }
        self.chat_flags.invite_wake.notify_one();
        Ok(Value::Null)
    }
    pub(crate) fn pinned_order_status(&self, attempt: String) -> Result<Value> {
        if !opaque(&attempt) {
            return Err(Failure::Invalid);
        }
        // Pure retained lookup: no cleanup, RPC, invalidation, retry or renewal.
        receipt(&self.chat_flags.state(), &attempt)
    }
    pub(crate) async fn reorder_pinned_chats(
        &self,
        account: String,
        context: String,
        item_ids: Vec<String>,
        caller: CancellationToken,
        admission: crate::RequestAdmission,
    ) -> Result<Value> {
        self.admit_sign_out_sibling(&account);
        let svc = self.chat_flags.clone();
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
            .retain_pinned_order_account(&account)
            .inspect_err(|_| svc.invalidate_group_account(&account))?;
        let (guard, (proof, order, attempt)) = svc.admit_account(&account, |state| {
            state.prune_group_proofs();
            let proof = state
                .pinned_reviews
                .get(&context)
                .filter(|p| p.watch.account == account && p.live())
                .ok_or(Failure::Conflict)?;
            if !(2..=64).contains(&item_ids.len())
                || item_ids.len() != proof.items.len()
                || item_ids.iter().any(|id| !opaque(id))
            {
                return Err(Failure::Invalid);
            }
            let mut seen = BTreeSet::new();
            let mut order = Vec::new();
            let mut submitted = Vec::new();
            for id in &item_ids {
                if !seen.insert(id) {
                    return Err(Failure::Invalid);
                }
                let index = proof
                    .items
                    .iter()
                    .position(|item| &item.item_id == id)
                    .ok_or(Failure::Invalid)?;
                order.push(proof.peers[index].clone());
                submitted.push(proof.items[index].clone());
            }
            if order == proof.peers {
                return Err(Failure::Invalid);
            }
            let attempt = fresh(&svc, state)?;
            let mut safe = Receipt {
                watch: proof.watch.clone(),
                status: Status::Pending,
                _label: proof.label.clone(),
                _original: proof.items.clone(),
                _submitted: submitted,
            };
            safe.watch.extra.push(caller.clone());
            bounded(json!({"accountId":account,"attempt":attempt,"status":"pending"}))?;
            // Consume exact original context and reserve receipt synchronously,
            // before any await or final/sibling admission can occur.
            let mut proof = state
                .pinned_reviews
                .remove(&context)
                .ok_or(Failure::Conflict)?;
            proof.watch = safe.watch.clone();
            state.pinned_receipts.insert(attempt.clone(), safe);
            state.pinned_reserved = Some(attempt.clone());
            Ok((proof, order, attempt))
        })?;
        let pending = receipt(&svc.state(), &attempt)?;
        // Host's local consume uses the selected sealed review before any Host
        // sibling invalidation; renderer never supplies native IDs or its tuple.
        let watch = proof.watch.clone();
        let storage = proof.storage.clone();
        let update = match self
            .core
            .host()
            .review_original_pinned_order(proof.review, order)
        {
            Ok(update) => update,
            Err(_) => {
                let mut state = svc.state();
                if let Some(r) = state.pinned_receipts.get_mut(&attempt) {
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
                if let Some(r) = state.pinned_receipts.get_mut(&attempt) {
                    r.status = Status::Unknown;
                    r.watch.cancel.cancel();
                }
                return receipt(&state, &attempt);
            }
            let handle = tokio::spawn(async move {
                let result = AssertUnwindSafe(async {
                    if !work_watch.live() || !update.is_current() {
                        return Err(Failure::Conflict);
                    }
                    let binding = core
                        .accounts()
                        .storage_binding_for_observation(&storage)
                        .await?;
                    let actual = Arc::new(Actual {
                        _account: guard,
                        _permit: permit,
                        _binding: binding,
                        _user: user,
                        _directory: directory,
                    });
                    if !work_watch.live() || !update.is_current() {
                        return Err(Failure::Conflict);
                    }
                    let ack = core
                        .host()
                        .reorder_original_pinned_chats(
                            update,
                            work_watch.cancel.clone(),
                            actual.clone(),
                        )
                        .await
                        .map_err(|_| Failure::OutcomeUnknown)?;
                    if !work_watch.live() || !ack.is_current() {
                        return Err(Failure::OutcomeUnknown);
                    }
                    // Retain original actual allocation until final original ACK
                    // is adopted. No DB rank/order/cache or thread effects.
                    let mut state = service.state();
                    if !state.closed
                        && work_watch.live()
                        && ack.is_current()
                        && let Some(r) = state.pinned_receipts.get_mut(&work_id)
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
                .await
                .unwrap_or(Err(Failure::Internal));
                let mut state = service.state();
                if result.is_err()
                    && let Some(r) = state.pinned_receipts.get_mut(&work_id)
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
        admission.notify_pinned(&svc.changes, &account);
        Ok(pending)
    }
}
#[cfg(all(test, target_os = "linux"))]
#[path = "pinned_order_tests.rs"]
mod tests;
