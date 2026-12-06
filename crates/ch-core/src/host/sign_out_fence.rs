//! Original account work and one retiring lifecycle interval. No DTO or file authority.
use super::HostError;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, PoisonError, Weak},
};
use tokio_util::sync::CancellationToken;
type Key = (String, String);
#[derive(Default)]
struct State {
    entries: BTreeMap<Key, Entry>,
    stopped: bool,
}
struct Entry {
    active: usize,
    retiring: Option<Weak<RetirementInner>>,
}
#[derive(Clone, Default)]
pub(crate) struct Lanes(Arc<Mutex<State>>);
/// Clones retain the same actual operation through writer/callback settlement.
pub(crate) struct Work {
    lanes: Lanes,
    key: Key,
}
impl Drop for Work {
    fn drop(&mut self) {
        let mut state = self.lanes.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(entry) = state.entries.get_mut(&self.key) {
            entry.active = entry
                .active
                .checked_sub(1)
                .expect("original work releases once");
        }
        prune(&mut state);
    }
}
struct RetirementInner {
    lanes: Lanes,
    key: Key,
    veto: CancellationToken,
}
// Deliberately no Drop which locks Lanes: a Weak upgrade can become the last owner
// while its reservation mutex is held. Dead weak entries are pruned on admission.
/// Noncloneable lifecycle issuer. Internal owned work can retain its original interval.
pub(crate) struct Retirement(Arc<RetirementInner>);
fn unavailable() -> HostError {
    HostError::code(
        ch_protocol::ErrorCode::Unavailable,
        "account work is retiring",
    )
}
fn prune(state: &mut State) {
    state.entries.retain(|_, entry| {
        entry.active != 0
            || entry
                .retiring
                .as_ref()
                .is_some_and(|v| v.strong_count() != 0)
    });
}
fn check_retirement_scope(state: &State, plugin: &str, account: Option<&str>) -> Result<(), HostError> {
    let mut denied = false;
    for ((pid, aid), entry) in &state.entries {
        if pid == plugin
            && account.is_none_or(|account| account == aid)
            && let Some(original) = entry.retiring.as_ref().and_then(Weak::upgrade)
        {
            original.veto.cancel();
            denied = true;
        }
    }
    if denied { Err(unavailable()) } else { Ok(()) }
}
impl Lanes {
    pub(crate) fn admit(&self, plugin: &str, account: &str) -> Result<Arc<Work>, HostError> {
        let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if state.stopped {
            return Err(unavailable());
        }
        prune(&mut state);
        let key = (plugin.to_owned(), account.to_owned());
        let mut denied = false;
        for ((pid, aid), entry) in &state.entries {
            if pid == plugin
                && (account.is_empty() || aid == account)
                && let Some(original) = entry.retiring.as_ref().and_then(Weak::upgrade)
            {
                original.veto.cancel();
                denied = true;
            }
        }
        if denied {
            return Err(unavailable());
        }
        if state.entries.len() >= 4096 && !state.entries.contains_key(&key) {
            return Err(unavailable());
        }
        let entry = state.entries.entry(key.clone()).or_insert(Entry {
            active: 0,
            retiring: None,
        });
        entry.active = entry.active.checked_add(1).ok_or_else(unavailable)?;
        Ok(Arc::new(Work {
            lanes: self.clone(),
            key,
        }))
    }
    /// Failed/unresolved external admissions cannot evade an existing retirement.
    pub(crate) fn check_scope(&self, plugin: &str, account: Option<&str>) -> Result<(), HostError> {
        let state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if state.stopped {
            return Err(unavailable());
        }
        check_retirement_scope(&state, plugin, account)
    }
    /// Local removal may proceed after shutdown only after actual same-scope work
    /// and retirement owners have drained. This never reopens ordinary admissions.
    pub(crate) fn check_removal_scope(&self, plugin: &str, account: &str) -> Result<(), HostError> {
        let state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        check_retirement_scope(&state, plugin, Some(account))?;
        if state.stopped
            && state.entries.iter().any(|((pid, aid), entry)| {
                pid == plugin && (aid.is_empty() || aid == account) && entry.active != 0
            })
        {
            return Err(unavailable());
        }
        Ok(())
    }
    /// Requires real prior allocation closure, never a pending-map census.
    pub(crate) fn try_retire(&self, plugin: &str, account: &str) -> Result<Retirement, HostError> {
        let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        prune(&mut state);
        let key = (plugin.to_owned(), account.to_owned());
        if state.stopped
            || state
                .entries
                .get(&(plugin.to_owned(), String::new()))
                .is_some_and(|v| v.active != 0)
            || state.entries.get(&key).is_some_and(|entry| {
                entry.active != 0
                    || entry
                        .retiring
                        .as_ref()
                        .is_some_and(|v| v.strong_count() != 0)
            })
        {
            #[cfg(any(test, feature = "test-diagnostics"))]
            {
                // Fixed reasons only; no plugin/account names or owner contents.
                let reason = if state.stopped {
                    "stopped"
                } else if state.entries.get(&(plugin.to_owned(), String::new()))
                    .is_some_and(|entry| entry.active != 0)
                {
                    "unresolved_work"
                } else if state.entries.get(&key).is_some_and(|entry| entry.active != 0) {
                    "account_work"
                } else {
                    "account_retirement"
                };
                eprintln!("original sign-out retirement refused: reason={reason}");
            }
            return Err(unavailable());
        }
        if state.entries.len() >= 4096 && !state.entries.contains_key(&key) {
            #[cfg(any(test, feature = "test-diagnostics"))]
            eprintln!("original sign-out retirement refused: reason=capacity");
            return Err(unavailable());
        }
        let original = Arc::new(RetirementInner {
            lanes: self.clone(),
            key: key.clone(),
            veto: CancellationToken::new(),
        });
        state.entries.insert(
            key,
            Entry {
                active: 0,
                retiring: Some(Arc::downgrade(&original)),
            },
        );
        Ok(Retirement(original))
    }
    #[cfg(test)]
    pub(crate) fn idle_for_test(&self, plugin: &str, account: &str) -> bool {
        let state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        state.entries.iter().all(|((pid, aid), entry)| {
            pid != plugin || (!aid.is_empty() && aid != account) || entry.active == 0
        })
    }
    pub(crate) fn close(&self) {
        let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        state.stopped = true;
        for entry in state.entries.values() {
            if let Some(original) = entry.retiring.as_ref().and_then(Weak::upgrade) {
                original.veto.cancel();
            }
        }
    }
}
impl Retirement {
    pub(crate) fn current(&self) -> bool {
        if self.0.veto.is_cancelled() {
            return false;
        }
        let state = self
            .0
            .lanes
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        !state.stopped
            && state
                .entries
                .get(&self.0.key)
                .and_then(|v| v.retiring.as_ref())
                .is_some_and(|old| std::ptr::eq(old.as_ptr(), self.0.as_ref()))
            && !self.0.veto.is_cancelled()
    }
    pub(crate) fn plugin(&self) -> &str {
        &self.0.key.0
    }
    pub(crate) fn account(&self) -> &str {
        &self.0.key.1
    }
    /// Keeps the same retirement closed even after logical veto/caller loss.
    pub(crate) fn retain_owned(&self) -> Arc<dyn Send + Sync> {
        self.0.clone()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn actual_shared_operation_blocks_until_last_writer_owner_drops() {
        let lanes = Lanes::default();
        let work = lanes.admit("telegram", "owner").unwrap();
        let writer = work.clone();
        drop(work);
        assert!(lanes.try_retire("telegram", "owner").is_err());
        drop(writer);
        let retiring = lanes.try_retire("telegram", "owner").unwrap();
        assert!(retiring.current());
        let actual = retiring.retain_owned();
        drop(retiring);
        assert!(lanes.admit("telegram", "owner").is_err());
        drop(actual);
        assert!(lanes.admit("telegram", "owner").is_ok());
    }
    #[test]
    fn same_scope_attempt_vetoes_without_releasing_original_owner() {
        let lanes = Lanes::default();
        let retiring = lanes.try_retire("telegram", "owner").unwrap();
        assert!(lanes.admit("telegram", "other").is_ok());
        assert!(retiring.current());
        assert!(lanes.admit("telegram", "owner").is_err());
        assert!(!retiring.current());
        assert!(lanes.try_retire("telegram", "owner").is_err());
        drop(retiring);
        assert!(lanes.try_retire("telegram", "owner").is_ok());
    }
    #[test]
    fn unresolved_actual_work_blocks_original_plugin_and_scope_veto_is_permanent() {
        let lanes = Lanes::default();
        let work = lanes.admit("telegram", "").unwrap();
        assert!(lanes.try_retire("telegram", "a").is_err());
        drop(work);
        let a = lanes.try_retire("telegram", "a").unwrap();
        let b = lanes.try_retire("telegram", "b").unwrap();
        let other = lanes.try_retire("other", "a").unwrap();
        assert!(lanes.check_scope("telegram", None).is_err());
        assert!(!a.current() && !b.current() && other.current());
        lanes.close();
        assert!(!other.current());
    }
    #[test]
    fn shutdown_allows_only_local_removal_after_original_writer_and_retirement_owners_drain() {
        let lanes = Lanes::default();
        let work = lanes.admit("telegram", "owner").unwrap();
        let writer = work.clone();
        let retirement = lanes.try_retire("telegram", "retiring").unwrap();
        let final_writer = retirement.retain_owned();
        lanes.close();
        assert!(!retirement.current());
        drop(work);
        assert!(lanes.check_removal_scope("telegram", "owner").is_err());
        drop(writer);
        assert!(lanes.check_removal_scope("telegram", "owner").is_ok());
        drop(retirement);
        assert!(lanes.check_removal_scope("telegram", "retiring").is_err());
        drop(final_writer);
        assert!(lanes.check_removal_scope("telegram", "retiring").is_ok());
        // A cleanup admission cannot reopen the closed work/authority lanes.
        assert!(lanes.check_scope("telegram", Some("owner")).is_err());
        assert!(lanes.admit("telegram", "owner").is_err());
        assert!(lanes.try_retire("telegram", "owner").is_err());

        let unresolved = Lanes::default();
        let writer = unresolved.admit("telegram", "").unwrap();
        unresolved.close();
        assert!(unresolved.check_removal_scope("telegram", "owner").is_err());
        assert!(unresolved.check_removal_scope("other", "owner").is_ok());
        drop(writer);
        assert!(unresolved.check_removal_scope("telegram", "owner").is_ok());
    }
}
