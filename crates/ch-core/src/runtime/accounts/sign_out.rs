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
            return Err(unavailable());
        }
        let suspension_check = update.suspension_check();
        let observed = update.origin().storage().clone();
        if !self.owns_storage_observation(&observed) || !observed.owner.enabled {
            return Err(unavailable());
        }
        let lifecycle = self
            .lock_for(&observed.owner.account_id)
            .try_lock_owned()
            .map_err(|_| unavailable())?;
        let retiring = self
            .0
            .host
            .retire_original_account(&observed.owner.plugin_id, &observed.owner.account_id)
            .map_err(|_| unavailable())?;
        let logical = {
            let db = self.0.db.lock().unwrap_or_else(PoisonError::into_inner);
            observed.check(db.conn())?;
            let row = ch_db::get_account(db.conn(), &observed.owner.account_id)?
                .ok_or_else(unavailable)?;
            if row != observed.owner
                || !storage::exclusive(db.conn(), self.0.host.config(), &row, &observed.root)?
            {
                return Err(unavailable());
            }
            self.0
                .logical_owners
                .capture(&row)
                .ok_or_else(unavailable)?
        };
        let metadata = self
            .0
            .logical_owners
            .retire_metadata(&logical)
            .map_err(|_| unavailable())?;
        {
            let count = observed
                .gate
                .original_work
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if *count != 0 || observed.gate.retiring.swap(true, Ordering::AcqRel) {
                return Err(unavailable());
            }
        }
        let storage = match observed.gate.drain.clone().try_write_owned() {
            Ok(guard) => guard,
            Err(_) => {
                observed.gate.retiring.store(false, Ordering::Release);
                return Err(unavailable());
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
        let jobs = self.0.owner_jobs.clone().ok_or_else(unavailable)?;
        let stopped = CancellationToken::new();
        jobs.run_wait_until(&stopped, move || {
            if !suspension_check()
                || !original.retiring.current()
                || !original.metadata.current()
                || !original
                    .accounts
                    .owns_storage_observation(&original.observed)
            {
                return Err(unavailable());
            }
            let db = original
                .accounts
                .0
                .db
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let tx = db.transaction()?;
            let row =
                ch_db::get_account(&tx, original.logical.account_id())?.ok_or_else(unavailable)?;
            if row != original.observed.owner || !row.enabled {
                return Err(unavailable());
            }
            original.observed.check(&tx)?;
            ch_db::update_account_meta(
                &tx,
                &row.account_id,
                row.label.as_deref(),
                row.position,
                false,
            )?;
            if !suspension_check() || !original.retiring.current() || !original.metadata.current() {
                return Err(unavailable());
            }
            // Clear only the replay wish before an uncertain commit can escape.
            // This preserves the same original run and does not send account.stop.
            original
                .accounts
                .0
                .host
                .suspend_original_run(&original.observed)?;
            tx.commit().map_err(ch_db::Error::from)?;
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
        .map_err(|_| unavailable())??;
        if !continuation.current() {
            return Err(unavailable());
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
