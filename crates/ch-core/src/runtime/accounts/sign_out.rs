//! Accounts-issued durable suspension of one original enabled run.
//! No generic disable, by-ID cleanup or matching DTO constructs this continuation.
use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::sync::{OwnedMutexGuard, OwnedRwLockWriteGuard};
use tokio_util::sync::CancellationToken;

/// One consumed original lifecycle interval. Public callers cannot clone or construct it.
/// Its actual allocation remains owned through Host queue, callbacks and native teardown.
pub struct AccountSignOutContinuation {
    inner: Arc<Original>,
}
struct Original {
    accounts: Accounts,
    observed: AccountStorageObservation,
    logical: LogicalOwnerObservation,
    metadata: owner::MetadataRetirement,
    retiring: crate::host::sign_out_fence::Retirement,
    durable: AtomicBool,
    authenticated: AtomicBool,
    completed: AtomicBool,
    _lifecycle: OwnedMutexGuard<()>,
    _storage: OwnedRwLockWriteGuard<()>,
    _actual: Arc<dyn Send + Sync>,
    _reservation: Arc<dyn Send + Sync>,
}
impl Drop for Original {
    fn drop(&mut self) {
        // The same old logical epoch cannot persist a queued status after retirement.
        if self.durable.load(Ordering::Acquire) {
            self.accounts.0.logical_owners.finish_retired(&self.logical);
        }
        self.observed.gate.retiring.store(false, Ordering::Release);
    }
}
fn unavailable() -> RuntimeError {
    RuntimeError::SourceInUse
}
// Fixed stage names only, through the existing downstream test diagnostic feature.
// Never include account IDs, paths, request tuples, payloads or error Display/Debug.
fn suspension_error(_stage: &'static str, error: RuntimeError) -> RuntimeError {
    #[cfg(any(test, feature = "test-diagnostics"))]
    eprintln!("original sign-out suspension refused: stage={_stage}");
    error
}
fn suspension_refusal(stage: &'static str) -> RuntimeError {
    suspension_error(stage, unavailable())
}
#[cfg(any(test, feature = "test-diagnostics"))]
fn diagnose_owner_row(stage: &'static str, current: &AccountRow, expected: &AccountRow) {
    // Field names only: never format the row, settings, labels or user/account IDs.
    let fields = [
        ("account_id", current.account_id != expected.account_id),
        ("plugin_id", current.plugin_id != expected.plugin_id),
        ("label", current.label != expected.label),
        ("position", current.position != expected.position),
        ("enabled", current.enabled != expected.enabled),
        ("settings", current.settings != expected.settings),
        ("state", current.state != expected.state),
        ("state_detail", current.state_detail != expected.state_detail),
        ("reconnecting", current.reconnecting != expected.reconnecting),
        ("state_at", current.state_at != expected.state_at),
        ("me_user_id", current.me_user_id != expected.me_user_id),
        ("created_at", current.created_at != expected.created_at),
        ("updated_at", current.updated_at != expected.updated_at),
    ];
    let changed = fields.into_iter().filter_map(|(name, differs)| differs.then_some(name))
        .collect::<Vec<_>>();
    eprintln!("original sign-out owner row differs: stage={stage} fields={changed:?}");
}
impl AccountSignOutContinuation {
    /// Whether this original retiring interval still owns the same namespace.
    /// Deliberate durable false/auth_required transitions do not revoke themselves.
    pub(crate) fn current(&self) -> bool {
        self.inner.durable.load(Ordering::Acquire)
            && self.inner.retiring.plugin() == self.inner.logical.plugin_id()
            && self.inner.retiring.account() == self.inner.logical.account_id()
            && self.inner.retiring.current()
            && self.inner.metadata.current()
            && !self.inner.logical.is_revoked()
            && self
                .inner
                .accounts
                .owns_storage_observation(&self.inner.observed)
    }
    pub(crate) fn is_replaced(&self) -> bool {
        self.inner.observed.is_revoked()
            || self.inner.logical.is_revoked()
            || !self
                .inner
                .accounts
                .owns_storage_observation(&self.inner.observed)
    }
    pub(crate) fn completed(&self) -> bool {
        self.inner.completed.load(Ordering::Acquire) && self.current()
    }
    pub(crate) fn publish_state(&self, info: crate::host::AccountInfo) {
        self.inner
            .accounts
            .0
            .bus
            .publish(CoreChange::Host(StateChange::Account(info)));
    }
    pub(crate) fn authentication_committed(&self) -> bool {
        self.inner.authenticated.load(Ordering::Acquire)
    }
    pub(crate) fn mark_completed(&self) -> bool {
        if !self.current() || !self.authentication_committed() {
            return false;
        }
        self.inner.completed.store(true, Ordering::Release);
        true
    }
    pub(crate) fn retains(&self, actual: &Arc<dyn Send + Sync>) -> bool {
        Arc::ptr_eq(&self.inner._actual, actual)
    }
    pub(crate) fn matches(&self, observed: &AccountStorageObservation) -> bool {
        self.inner.observed == *observed && self.current()
    }
    pub(crate) async fn commit_auth_required(
        self: &Arc<Self>,
        source: Arc<dyn Fn() -> bool + Send + Sync>,
    ) -> Result<()> {
        if !source() || !self.current() || self.authentication_committed() {
            return Err(unavailable());
        }
        let original = self.clone();
        let db = self.inner.accounts.0.db.clone();
        let jobs = self
            .inner
            .accounts
            .0
            .owner_jobs
            .clone()
            .ok_or_else(unavailable)?;
        let stopped = CancellationToken::new();
        jobs.run_wait_until(&stopped, move || {
            if !source() || !original.current() || original.authentication_committed() {
                return Err(unavailable());
            }
            let db = db.lock().unwrap_or_else(PoisonError::into_inner);
            let tx = db.transaction()?;
            original.check_disabled(&tx)?;
            ch_db::set_account_state(
                &tx,
                original.inner.logical.account_id(),
                "auth_required",
                None,
                false,
                now_millis(),
            )?;
            if !source() || !original.current() {
                return Err(unavailable());
            }
            tx.commit().map_err(ch_db::Error::from)?;
            original.inner.authenticated.store(true, Ordering::Release);
            Ok(())
        })
        .await
        .map_err(|_| unavailable())?
    }
    fn check_disabled(&self, conn: &rusqlite::Connection) -> Result<()> {
        if !self.current() {
            return Err(unavailable());
        }
        self.inner.observed.check(conn)?;
        let row =
            ch_db::get_account(conn, self.inner.logical.account_id())?.ok_or_else(unavailable)?;
        if row.enabled || row.plugin_id != self.inner.logical.plugin_id() {
            return Err(unavailable());
        }
        if !storage::exclusive(
            conn,
            self.inner.accounts.0.host.config(),
            &self.inner.observed.owner,
            &self.inner.observed.root,
        )? {
            return Err(unavailable());
        }
        Ok(())
    }
}
impl Accounts {
    #[cfg(test)]
    pub(crate) fn sign_out_lifecycle_available_for_test(&self, account: &str) -> bool {
        self.lock_for(account).try_lock_owned().is_ok()
    }

    /// Atomically suspend the original enabled row before final logout publication.
    /// Existing actual work refuses immediately; it is never cancelled or queued behind.
    /// `actual` must be the same consumer four-job allocation retained by the final.
    pub async fn suspend_original_sign_out(
        &self,
        update: &crate::host::SignOutUpdate,
        actual: Arc<dyn Send + Sync>,
    ) -> Result<AccountSignOutContinuation> {
        if !update.is_current() {
            return Err(suspension_refusal("update_current"));
        }
        let suspension_check = update.suspension_check();
        let observed = update.origin().storage().clone();
        if !self.owns_storage_observation(&observed) || !observed.owner.enabled {
            return Err(suspension_refusal("storage_owner"));
        }
        let lifecycle = self
            .lock_for(&observed.owner.account_id)
            .try_lock_owned()
            .map_err(|_| suspension_refusal("lifecycle_lock"))?;
        let retiring = self
            .0
            .host
            .retire_original_account(&observed.owner.plugin_id, &observed.owner.account_id)
            .map_err(|_| suspension_refusal("host_retirement"))?;
        let logical = {
            let db = self.0.db.lock().unwrap_or_else(PoisonError::into_inner);
            observed.check(db.conn()).map_err(|error| suspension_error("storage_observation", error))?;
            let row = ch_db::get_account(db.conn(), &observed.owner.account_id)
                .map_err(|error| suspension_error("owner_row_read", error.into()))?
                .ok_or_else(|| suspension_refusal("owner_row_missing"))?;
            if row != observed.owner {
                #[cfg(any(test, feature = "test-diagnostics"))]
                diagnose_owner_row("owner_row", &row, &observed.owner);
                return Err(suspension_refusal("owner_row"));
            }
            if !storage::exclusive(db.conn(), self.0.host.config(), &row, &observed.root)
                    .map_err(|error| suspension_error("storage_exclusive", error))?
            {
                return Err(suspension_refusal("namespace_exclusive"));
            }
            self.0
                .logical_owners
                .capture(&row)
                .ok_or_else(|| suspension_refusal("logical_owner_capture"))?
        };
        let metadata = self
            .0
            .logical_owners
            .retire_metadata(&logical)
            .map_err(|_| suspension_refusal("metadata_retirement"))?;
        {
            let count = observed
                .gate
                .original_work
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if *count != 0 || observed.gate.retiring.swap(true, Ordering::AcqRel) {
                return Err(suspension_refusal("original_work_or_storage_retiring"));
            }
        }
        let storage = match observed.gate.drain.clone().try_write_owned() {
            Ok(guard) => guard,
            Err(_) => {
                observed.gate.retiring.store(false, Ordering::Release);
                return Err(suspension_refusal("storage_writer"));
            }
        };
        let reservation = retiring.retain_owned();
        let continuation = AccountSignOutContinuation {
            inner: Arc::new(Original {
                accounts: self.clone(),
                observed,
                logical,
                metadata,
                retiring,
                durable: AtomicBool::new(false),
                authenticated: AtomicBool::new(false),
                completed: AtomicBool::new(false),
                _lifecycle: lifecycle,
                _storage: storage,
                _actual: actual,
                _reservation: reservation,
            }),
        };
        let original = continuation.inner.clone();
        let jobs = self.0.owner_jobs.clone().ok_or_else(|| suspension_refusal("owner_job_domain"))?;
        let stopped = CancellationToken::new();
        jobs.run_wait_until(&stopped, move || {
            if !suspension_check()
                || !original.retiring.current()
                || !original.metadata.current()
                || !original
                    .accounts
                    .owns_storage_observation(&original.observed)
            {
                return Err(suspension_refusal("worker_original_current"));
            }
            let db = original
                .accounts
                .0
                .db
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let tx = db.transaction().map_err(|error| suspension_error("worker_transaction", error.into()))?;
            let row = ch_db::get_account(&tx, original.logical.account_id())
                .map_err(|error| suspension_error("worker_row_read", error.into()))?
                .ok_or_else(|| suspension_refusal("worker_row_missing"))?;
            if row != original.observed.owner || !row.enabled {
                #[cfg(any(test, feature = "test-diagnostics"))]
                diagnose_owner_row("worker_row_current", &row, &original.observed.owner);
                return Err(suspension_refusal("worker_row_current"));
            }
            original.observed.check(&tx).map_err(|error| suspension_error("worker_storage_observation", error))?;
            ch_db::update_account_meta(
                &tx,
                &row.account_id,
                row.label.as_deref(),
                row.position,
                false,
            ).map_err(|error| suspension_error("worker_disable_row", error.into()))?;
            if !suspension_check() || !original.retiring.current() || !original.metadata.current() {
                return Err(suspension_refusal("worker_before_publication"));
            }
            // Clear only the replay wish before an uncertain commit can escape.
            // This preserves the same original run and does not send account.stop.
            original
                .accounts
                .0
                .host
                .suspend_original_run(&original.observed)
                .map_err(|error| suspension_error("host_suspend_run", error.into()))?;
            tx.commit().map_err(ch_db::Error::from)
                .map_err(|error| suspension_error("worker_commit", error.into()))?;
            original.durable.store(true, Ordering::Release);
            original
                .accounts
                .0
                .bus
                .publish(CoreChange::Account(AccountChange::Enabled {
                    account_id: row.account_id,
                    enabled: false,
                }));
            Ok(())
        })
        .await
        .map_err(|_| suspension_refusal("worker_join"))??;
        if !continuation.current() {
            return Err(suspension_refusal("continuation_current"));
        }
        Ok(continuation)
    }
    // Admission before every lifecycle await; failed attempts still permanently
    // veto an existing original retirement without taking its lifecycle guard.
    pub(super) fn sign_out_external(&self, account: &str) -> Result<()> {
        self.sign_out_admission(account, false)
    }
    // Removing a drained, stopped Host remains a local lifecycle operation.
    // Ordinary lifecycle/source admissions retain their unconditional stop fence.
    pub(super) fn sign_out_removal_external(&self, account: &str) -> Result<()> {
        self.sign_out_admission(account, true)
    }
    fn sign_out_admission(&self, account: &str, removal: bool) -> Result<()> {
        for original in self
            .0
            .host
            .accounts()
            .into_iter()
            .filter(|info| info.account_id == account)
        {
            if removal {
                self.0
                    .host
                    .check_original_account_removal_admission(&original.plugin_id, account)
                    .map_err(|_| unavailable())?;
            } else {
                self.0
                    .host
                    .check_original_account_admission(&original.plugin_id, Some(account))?;
            }
        }
        Ok(())
    }
}
