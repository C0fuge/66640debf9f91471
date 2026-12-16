//! One task per plugin: spawn, `initialize`, ping, outgoing requests with timeouts and
//! cancellation, incoming events and requests, crash detection, restart with backoff and the
//! crash-loop cap, graceful `shutdown` (spec §4, §12, §16).
//!
//! Structure while a process is up:
//! - the **supervisor loop** (this task) serves commands from the [`super::HostHandle`],
//!   sends pings, sweeps request deadlines and watches the child;
//! - a **reader task** parses stdout frames: it resolves pending requests (and applies the
//!   account transitions that ride on lifecycle replies, in stream order), answers plugin
//!   requests, and pushes events into a bounded queue — stalling on stdout when it is full;
//! - a **writer task** owns stdin;
//! - a **delivery task** (one per plugin, outliving restarts so order is kept) feeds the
//!   [`EventSink`] and acknowledges events that were sent as requests;
//! - a **stderr task** forwards the plugin's log lines.

use std::collections::{BTreeMap, HashMap};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ch_protocol::events::{AccountState, Event};
use ch_protocol::jsonrpc::{CANCEL_METHOD, CancelParams, Envelope, Request, RequestId, Response};
use ch_protocol::methods::{AccountStartParams, InitializeParams, InitializeResult};
use ch_protocol::{Empty, ErrorCode, ErrorObject};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Child;
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tracing::{debug, error, info, trace, warn};

use super::config::HostConfig;
use super::error::HostError;
use super::settings::fill_defaults;
use super::sink::{EventSink, SecretStore};
use super::state::{AccountInfo, AccountPhase, AccountSpec, PluginInfo, PluginState, StateChange};
use super::transport::{Frame, FrameError, FrameReader, encode};
use super::start_scope::StartScope;
use super::removal::{Decision, Evidence, RemovalStop, Request as LifecycleRequest};
#[cfg(target_os = "linux")]
use super::{OwnedAccountSnapshot, OwnedStateChange, OwnedEventSink};
#[cfg(target_os = "linux")]
use crate::runtime::LogicalOwnerObservation;

#[cfg(target_os="linux")]
#[path="photo.rs"]
pub(super) mod photo;
#[cfg(target_os="linux")]
#[path="creation.rs"]
pub(super) mod creation;
#[cfg(target_os="linux")]
#[path="join.rs"]
pub(super) mod join;
#[cfg(target_os="linux")]
#[path="clear_history.rs"]
pub(super) mod clear_history;
#[cfg(target_os="linux")]
#[path="ordinary_send.rs"]
mod ordinary_send;
#[cfg(target_os="linux")]
#[path="profile_photos.rs"]
pub(super) mod profile_photos;
#[cfg(target_os="linux")]
#[path="own_profile.rs"]
pub(super) mod own_profile;
#[cfg(target_os="linux")]
#[path="pinned_order.rs"]
pub(super) mod pinned_order;
#[cfg(target_os="linux")]
#[path="folder_rules.rs"]
pub(super) mod folder_rules;
#[cfg(target_os="linux")]
#[path="sign_out.rs"]
pub(super) mod sign_out;
#[cfg(target_os="linux")]
#[path="chat_leave.rs"]
pub(super) mod chat_leave;
#[path="photo_raw.rs"]
mod photo_raw;

// ---------------------------------------------------------------------------------------
// Host-wide registry (shared by the handle, the supervisors and their readers)
// ---------------------------------------------------------------------------------------

#[cfg_attr(test, derive(Clone))]
pub(crate) struct AccountRecord {
    pub info: AccountInfo,
    pub spec: AccountSpec,
    start: Option<StartScope>,
    removal: Evidence,
    // One interval of successful account.start on this process. Status events
    // and duplicate starts preserve it; callers only receive child tokens.
    run: Option<CancellationToken>,
    #[cfg(target_os="linux")]
    runtime_secrets:Option<super::OriginalRuntimeSecrets>,
}

impl AccountRecord {
    #[cfg(target_os="linux")]
    pub(super) fn same_storage(&self,storage:&crate::runtime::AccountStorageObservation)->bool {
        self.start.as_ref().and_then(|start|start.owner.as_ref()).is_some_and(|start|&start.observed==storage)
    }
    #[cfg(target_os = "linux")]
    pub(super) fn logical_origin(&self) -> Option<&LogicalOwnerObservation> { self.start.as_ref()?.origin() }
    #[cfg(target_os = "linux")]
    pub(super) fn owned_snapshot(&self) -> Option<OwnedAccountSnapshot> {
        let origin = self.logical_origin()?;
        (!origin.is_revoked()).then(|| OwnedAccountSnapshot::new(self.info.clone(), origin.clone()))
    }
    #[cfg(test)]
    pub(super) fn same_stopped_record(&self, other: &Self) -> bool {
        self.info == other.info && self.info.phase == AccountPhase::Stopped
            && self.removal.same(&other.removal)
            && self.run.is_none() && other.run.is_none()
            && self.spec.settings == other.spec.settings && self.spec.ghost == other.spec.ghost
            && serde_json::to_value(&self.spec.auto_download).unwrap() == serde_json::to_value(&other.spec.auto_download).unwrap()
            && match (&self.start, &other.start) {
                (None, None) => true,
                (Some(a), Some(b)) => a.same(b),
                _ => false,
            }
    }
    fn revoke_run(&mut self) {
        if let Some(run) = self.run.take() {
            run.cancel();
        }
    }
}

pub(crate) struct PluginEntry {
    pub info: PluginInfo,
    // Source of the executable and directory captured for the supervisor.
    // Live rescan may discover a different candidate without changing either.
    #[cfg(target_os = "linux")]
    pub(super) launch_builtin: bool,
    pub state: PluginState,
    pub accounts: BTreeMap<String, AccountRecord>,
    /// Present while a supervisor task runs for this plugin.
    pub cmd: Option<mpsc::Sender<Command>>,
}

// Permanent vetoes close A–B–A changes even between periodic/read checkpoints.
// Entries retain only one cancellation token per observed original account.
#[derive(Default)]
struct Epochs(Mutex<HashMap<(String, String), CancellationToken>>);
impl Epochs {
    fn capture(&self, plugin: &str, account: &str) -> CancellationToken {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .entry((plugin.into(), account.into()))
            .or_default()
            .clone()
    }
    fn invalidate(&self, plugin: &str, account: Option<&str>) {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .retain(|(p, a), token| {
                let keep = p != plugin || account.is_some_and(|account| a != account);
                if !keep {
                    token.cancel();
                }
                keep
            });
    }
}
fn same_negotiation(a: &PluginState, b: &PluginState) -> bool {
    a == b
        && match (a, b) {
            (
                PluginState::Running {
                    capabilities: a, ..
                },
                PluginState::Running {
                    capabilities: b, ..
                },
            ) => Arc::ptr_eq(a, b),
            _ => true,
        }
}
fn identity_changed(a: &AccountInfo, b: &AccountInfo) -> bool {
    a.me.as_ref().map(|m| &m.id) != b.me.as_ref().map(|m| &m.id)
        || a.wanted != b.wanted
        || a.phase != b.phase
        || a.reconnecting != b.reconnecting
        || a.state != b.state
}

pub(crate) struct Registry {
    pub(super) ghost: Mutex<Option<bool>>,
    #[cfg(target_os = "linux")]
    pub(super) auto_download_epoch: Mutex<CancellationToken>,
    #[cfg(target_os="linux")]
    pub(crate) sign_out_lanes:super::sign_out_fence::Lanes,
    account_identity_epochs: Epochs,
    #[cfg(target_os="linux")]
    own_profile_epochs:Epochs,
    #[cfg(target_os="linux")]
    pinned_order_epochs:Epochs,
    #[cfg(target_os="linux")]
    folder_rules_epochs:Epochs,
    #[cfg(target_os="linux")]
    sign_out_epochs:Epochs,
    #[cfg(target_os="linux")]
    pub(super) own_profile_admissions:clear_history::Admissions,
    #[cfg(target_os="linux")]
    pub(super) pinned_order_admissions:clear_history::Admissions,
    #[cfg(target_os="linux")]
    pub(super) folder_rules_admissions:clear_history::Admissions,
    #[cfg(target_os="linux")]
    pub(super) sign_out_admissions:clear_history::Admissions,
    #[cfg(target_os="linux")]
    pub(super) clear_admissions: clear_history::Admissions,
    #[cfg(target_os="linux")]
    pub(super) leave_admissions: clear_history::Admissions,
    #[cfg(target_os="linux")]
    leave_epochs: Epochs,
    pub plugins: Mutex<BTreeMap<String, PluginEntry>>,
    pub changes: broadcast::Sender<StateChange>,
    #[cfg(target_os = "linux")]
    pub(super) owned_changes: broadcast::Sender<OwnedStateChange>,
}

impl Registry {
    fn suppresses_activity(&self, mode: Option<bool>, plugin: &str, account: Option<&str>) -> bool {
        mode.unwrap_or_else(|| account.is_some_and(|account| {
            self.lock().get(plugin).and_then(|plugin| plugin.accounts.get(account))
                .is_some_and(|record| record.spec.ghost)
        }))
    }

    pub fn new() -> Self {
        Self {
            ghost: Mutex::new(None),
            #[cfg(target_os = "linux")]
            auto_download_epoch: Mutex::default(),
            #[cfg(target_os="linux")]
            sign_out_lanes:super::sign_out_fence::Lanes::default(),
            #[cfg(target_os="linux")]
            clear_admissions: clear_history::Admissions::default(),
            #[cfg(target_os="linux")]
            leave_admissions: clear_history::Admissions::default(),
            #[cfg(target_os="linux")]
            leave_epochs: Epochs::default(),
            account_identity_epochs: Epochs::default(),
            #[cfg(target_os="linux")]
            own_profile_epochs:Epochs::default(),
            #[cfg(target_os="linux")]
            pinned_order_epochs:Epochs::default(),
            #[cfg(target_os="linux")]
            folder_rules_epochs:Epochs::default(),
            #[cfg(target_os="linux")] sign_out_epochs:Epochs::default(),
            #[cfg(target_os="linux")]
            own_profile_admissions:clear_history::Admissions::default(),
            #[cfg(target_os="linux")]
            pinned_order_admissions:clear_history::Admissions::default(),
            #[cfg(target_os="linux")]
            folder_rules_admissions:clear_history::Admissions::default(),
            #[cfg(target_os="linux")] sign_out_admissions:clear_history::Admissions::default(),
            plugins: Mutex::new(BTreeMap::new()),
            changes: broadcast::channel(1024).0,
            #[cfg(target_os = "linux")]
            owned_changes: broadcast::channel(1024).0,
        }
    }

    pub fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, PluginEntry>> {
        self.plugins
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(super) fn publish_other(&self, change: StateChange) {
        #[cfg(target_os = "linux")]
        if !matches!(change, StateChange::Account(_)) {
            let _ = self.owned_changes.send(OwnedStateChange::Other(Box::new(change.clone())));
        }
        let _ = self.changes.send(change);
    }

    #[cfg(target_os = "linux")]
    fn publish_account(&self, info: AccountInfo, origin: Option<LogicalOwnerObservation>) {
        if let Some(origin) = origin.filter(|origin| !origin.is_revoked()) {
            let _ = self.owned_changes.send(OwnedStateChange::Account(OwnedAccountSnapshot::queued(info.clone(), origin)));
        }
        let _ = self.changes.send(StateChange::Account(info));
    }

    pub fn set_plugin_state(&self, plugin_id: &str, state: PluginState) {
        {
            let mut g = self.lock();
            let Some(e) = g.get_mut(plugin_id) else {
                return;
            };
            if !same_negotiation(&e.state, &state) {
                self.invalidate_account_identity(plugin_id, None);
            }
            if e.state == state {
                return;
            }
            if !state.is_running() {
                for record in e.accounts.values_mut() {
                    record.revoke_run();
                }
            }
            e.state = state.clone();
        }
        self.publish_other(StateChange::Plugin {
            plugin_id: plugin_id.to_owned(),
            state,
        });
    }

    pub fn plugin_state(&self, plugin_id: &str) -> Option<PluginState> {
        self.lock().get(plugin_id).map(|e| e.state.clone())
    }

    fn invalidate_account_identity(&self, plugin: &str, account: Option<&str>) {
        self.account_identity_epochs.invalidate(plugin, account);
        #[cfg(target_os = "linux")]
        {
            self.own_profile_epochs.invalidate(plugin, account);
            self.pinned_order_epochs.invalidate(plugin, account);
            self.folder_rules_epochs.invalidate(plugin, account);
            self.sign_out_epochs.invalidate(plugin, account);
            self.sign_out_admissions.invalidate(plugin, account);
            self.pinned_order_admissions.invalidate(plugin, account);
            self.folder_rules_admissions.invalidate(plugin, account);
            self.own_profile_admissions.invalidate(plugin, account);
            self.leave_admissions.invalidate(plugin, account);
            self.leave_epochs.invalidate(plugin, account);
        }
    }

    pub(super) fn connected_account_token(
        &self,
        plugin: &str,
        account: &str,
        visible: impl FnOnce(&AccountRecord) -> bool,
    ) -> Option<CancellationToken> {
        let registry = self.lock();
        let entry = registry.get(plugin)?;
        let record = entry.accounts.get(account)?;
        if !entry.state.is_running()
            || !record.info.wanted
            || record.info.phase != AccountPhase::Running
            || record.info.state != AccountState::Connected
            || record.info.reconnecting
            || record.run.as_ref().is_none_or(CancellationToken::is_cancelled)
            || !visible(record)
        {
            return None;
        }
        // Observe the state and attach to its exact epoch under one registry
        // guard. A caller can cancel only its own child, not the shared epoch.
        Some(self.account_identity_epochs.capture(plugin, account).child_token())
    }

    pub fn running_account_token(
        &self,
        plugin_id: &str,
        account_id: &str,
    ) -> Option<CancellationToken> {
        let g = self.lock();
        let entry = g.get(plugin_id)?;
        if !entry.state.is_running() {
            return None;
        }
        let record = entry.accounts.get(account_id)?;
        if !record.info.wanted || record.info.phase != AccountPhase::Running {
            return None;
        }
        record.run.as_ref().map(CancellationToken::child_token)
    }

    #[cfg(target_os = "linux")]
    pub(super) fn bundled_cache_run(
        &self, plugin: &str, account: &str, visible: impl FnOnce(&AccountRecord) -> bool,
    ) -> Option<CancellationToken> {
        let state = self.lock();
        let entry = state.get(plugin)?;
        if !entry.launch_builtin || !entry.info.builtin || !entry.state.is_running() {
            return None;
        }
        let record = entry.accounts.get(account)?;
        if !record.info.wanted || record.info.phase != AccountPhase::Running || !visible(record) {
            return None;
        }
        record.run.as_ref().map(CancellationToken::child_token)
    }

    #[cfg(target_os = "linux")]
    fn supports_bounded_max_http(&self, plugin: &str, observed: &Arc<ch_protocol::Capabilities>) -> bool {
        if plugin != "max" || !super::handle::stable_minor_api(ch_protocol::API_VERSION, 20)
            || !matches!(observed.get("media.download_bounded_http"), Some(ch_protocol::Flag::Bool(true)))
        {
            return false;
        }
        let state = self.lock();
        let Some(entry) = state.get(plugin) else { return false; };
        let PluginState::Running { api_version, capabilities, .. } = &entry.state else { return false; };
        entry.launch_builtin && entry.info.builtin && Arc::ptr_eq(observed, capabilities)
            && super::handle::stable_minor_api(api_version, 20)
            && entry.info.manifest.as_ref().is_some_and(|manifest| manifest.api_version.as_str() == api_version.as_str())
    }

    pub fn revoke_account_run(&self, plugin_id: &str, account_id: &str) {
        if let Some(record) = self
            .lock()
            .get_mut(plugin_id)
            .and_then(|e| e.accounts.get_mut(account_id))
        {
            self.account_identity_epochs.invalidate(plugin_id, Some(account_id));
            record.revoke_run();
        }
    }

    /// Mutate (creating if needed) one account record and broadcast the result.
    pub fn update_account(
        &self,
        plugin_id: &str,
        account_id: &str,
        f: impl FnOnce(&mut AccountRecord),
    ) -> Option<AccountInfo> {
        #[cfg(target_os = "linux")]
        let origin;
        let info = {
            let mut g = self.lock();
            let e = g.get_mut(plugin_id)?;
            let rec = e
                .accounts
                .entry(account_id.to_owned())
                .or_insert_with(|| AccountRecord {
                    info: AccountInfo::new(plugin_id, account_id),
                    spec: AccountSpec::default(),
                    run: None, #[cfg(target_os="linux")] runtime_secrets:None,
                    start: None,
                    removal: Evidence::default(),
                });
            let before = rec.info.clone();
            #[cfg(target_os = "linux")]
            { origin = rec.logical_origin().cloned(); }
            f(rec);
            if identity_changed(&before, &rec.info) {
                self.invalidate_account_identity(plugin_id, Some(account_id));
            }
            if !rec.info.wanted || rec.info.phase != AccountPhase::Running {
                rec.revoke_run();
            } else if e.state.is_running()
                && (!before.wanted || before.phase != AccountPhase::Running)
            {
                rec.run = Some(CancellationToken::new());
            }
            if rec.info == before {
                return Some(before);
            }
            rec.info.clone()
        };
        #[cfg(target_os = "linux")]
        self.publish_account(info.clone(), origin);
        #[cfg(not(target_os = "linux"))]
        let _ = self.changes.send(StateChange::Account(info.clone()));
        Some(info)
    }

    #[cfg(target_os = "linux")]
    fn update_from_origin(&self, plugin: &str, account: &str, origin: &LogicalOwnerObservation,
        change: impl FnOnce(&mut AccountRecord)) -> Option<AccountInfo> {
        let info = {
            let mut state = self.lock(); let entry = state.get_mut(plugin)?;
            let running = entry.state.is_running(); let record = entry.accounts.get_mut(account)?;
            if origin.is_revoked() || origin.plugin_id() != plugin || origin.account_id() != account
                || !record.logical_origin().is_some_and(|current| current.same(origin)) { return None; }
            let before = record.info.clone();
            change(record);
            if identity_changed(&before, &record.info) {
                self.invalidate_account_identity(plugin, Some(account));
            }
            if !record.info.wanted || record.info.phase != AccountPhase::Running { record.revoke_run(); }
            else if running && record.run.is_none() { record.run = Some(CancellationToken::new()); }
            record.info.clone()
        };
        self.publish_account(info.clone(), Some(origin.clone()));
        Some(info)
    }

    fn update_pending(&self, conn: &Conn, account: &str, pending: &PendingOwner,
        change: impl FnOnce(&mut AccountRecord)) -> Option<AccountInfo> {
        #[cfg(target_os = "linux")]
        if conn.origins.is_some() {
            return self.update_from_origin(&conn.plugin_id, account, pending.origin.as_ref()?, change);
        }
        let _ = pending;
        self.update_account(&conn.plugin_id, account, change)
    }

    pub fn account_phase(&self, plugin_id: &str, account_id: &str) -> Option<AccountPhase> {
        self.lock()
            .get(plugin_id)?
            .accounts
            .get(account_id)
            .map(|r| r.info.phase)
    }

    /// Every account on the plugin: `(id, wanted, phase)`.
    fn accounts_of(&self, plugin_id: &str) -> Vec<(String, bool, AccountPhase)> {
        self.lock()
            .get(plugin_id)
            .map(|e| {
                e.accounts
                    .values()
                    .map(|r| (r.info.account_id.clone(), r.info.wanted, r.info.phase))
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(super) fn account_start(&self, plugin_id: &str, account_id: &str) -> Option<(AccountSpec, StartScope)> {
        let mut state = self.lock();
        let record = state.get_mut(plugin_id)?
            .accounts
            .get_mut(account_id)?;
        let scope = record.start.as_ref()?.replay();
        record.start = Some(scope.clone());
        Some((record.spec.clone(), scope))
    }
    fn account_scope(&self, plugin: &str, account: &str) -> Option<StartScope> {
        self.lock().get(plugin)?.accounts.get(account)?.start.clone()
    }

    fn set_start(&self, plugin: &str, account: &str, spec: AccountSpec, scope: &StartScope) -> bool {
        let mut state = self.lock(); let Some(entry) = state.get_mut(plugin) else { return false; };
        // The original-owner veto is checked inside this reservation, BEFORE
        // even creating a local record. No unscoped helper can resurrect it.
        if !scope.live() { return false; }
        let record = entry.accounts.entry(account.to_owned()).or_insert_with(|| AccountRecord {
            info: AccountInfo::new(plugin, account), spec: AccountSpec::default(), run: None, #[cfg(target_os="linux")] runtime_secrets:None, start: None, removal: Evidence::default(),
        });
        if record.info.phase == AccountPhase::Stopped
            && !record.start.as_ref().is_some_and(|old| old.same_owner(scope)) {
            record.info = AccountInfo::new(plugin, account);
        }
        record.start = Some(scope.clone()); record.spec = spec;
        // Metadata-only reservation never broadcasts an event. All lifecycle
        // adoption uses update_start's original-scope + nonce check instead.
        true
    }

    // Stale failures may explain the old local wish, but must never publish an
    // Account event that could be persisted onto a replacement DB owner.
    fn update_start(&self, plugin: &str, account: &str, scope: &StartScope, require_live: bool,
        change: impl FnOnce(&mut AccountRecord)) -> Option<AccountInfo> {
        let (info, publish) = {
            let mut state = self.lock(); let entry = state.get_mut(plugin)?;
            let running = entry.state.is_running(); let record = entry.accounts.get_mut(account)?;
            if !record.start.as_ref().is_some_and(|current| current.same(scope)) { return None; }
            let live = scope.metadata_live();
            if require_live && !scope.live() { return None; }
            let before = record.info.clone();
            change(record);
            if identity_changed(&before, &record.info) {
                self.invalidate_account_identity(plugin, Some(account));
            }
            if !record.info.wanted || record.info.phase != AccountPhase::Running { record.revoke_run(); }
            else if running && record.run.is_none() { record.run = Some(CancellationToken::new()); }
            (record.info.clone(), live)
        };
        if publish && scope.metadata_live() {
            #[cfg(target_os = "linux")]
            self.publish_account(info.clone(), scope.origin().cloned());
            #[cfg(not(target_os = "linux"))]
            let _ = self.changes.send(StateChange::Account(info.clone()));
        }
        Some(info)
    }

    fn update_start_metadata(&self, plugin: &str, account: &str, scope: &StartScope,
        change: impl FnOnce(&mut AccountRecord)) -> Option<AccountInfo> {
        if !scope.metadata_live() { return None; }
        self.update_start(plugin, account, scope, false, change)
    }

    fn current_start(&self, plugin: &str, account: &str, scope: &StartScope) -> bool {
        scope.live() && self.lock().get(plugin).and_then(|entry| entry.accounts.get(account))
            .is_some_and(|record| record.start.as_ref().is_some_and(|current| current.same(scope)))
    }

    // This latch is independent of live-scope event adoption and local phase.
    fn begin_lifecycle(&self, plugin: &str, account: &str, request: LifecycleRequest, start: bool) -> bool {
        let mut state = self.lock();
        let Some(record) = state.get_mut(plugin).and_then(|entry| entry.accounts.get_mut(account)) else { return false; };
        if start { record.removal.start(request); } else { record.removal.stop(request); }
        true
    }

    fn finish_lifecycle(&self, plugin: &str, account: &str, request: &LifecycleRequest, success: bool) {
        let mut state = self.lock();
        if let Some(record) = state.get_mut(plugin).and_then(|entry| entry.accounts.get_mut(account)) {
            record.removal.finish(request, success);
        }
    }

    pub(super) fn removal_decision(&self, plugin: &str, account: &str, connection: Option<&Arc<()>>) -> Decision {
        let state = self.lock();
        let Some(record) = state.get(plugin).and_then(|entry| entry.accounts.get(account)) else { return Decision::Local; };
        match record.removal.decision(connection) {
            Decision::Local if matches!(record.info.phase, AccountPhase::Starting | AccountPhase::Stopping | AccountPhase::Running) => Decision::Refuse,
            decision => decision,
        }
    }

    fn can_stop_accepted_start(&self, plugin: &str, account: &str, connection: &Arc<()>) -> bool {
        self.lock().get(plugin).and_then(|entry| entry.accounts.get(account))
            .is_some_and(|record| record.removal.can_stop_current_peer(connection))
    }

    pub(super) fn forget_unexposed_wish(&self, plugin: &str, account: &str) {
        let mut state = self.lock();
        if let Some(record) = state.get_mut(plugin).and_then(|entry| entry.accounts.get_mut(account)) {
            record.info.wanted = false;
            record.revoke_run();
        }
    }

    fn shutdown_confirmed(&self, plugin: &str, connection: &Arc<()>) {
        let mut state = self.lock();
        if let Some(entry) = state.get_mut(plugin) {
            for record in entry.accounts.values_mut() {
                record.removal.shutdown_confirmed(connection);
            }
        }
    }

    fn refuse_unexposed_start(&self, plugin: &str, account: &str, scope: &StartScope) {
        self.update_start(plugin, account, scope, false, |record| {
            record.info.phase = AccountPhase::Stopped;
            record.info.state = AccountState::Error;
            record.info.detail = Some("Account start was cancelled; start the account again".into());
        });
    }
}

// ---------------------------------------------------------------------------------------
// Commands from the handle
// ---------------------------------------------------------------------------------------

pub(crate) enum Command {
    #[cfg(target_os="linux")]
    Photo(Box<photo::Call>),
    #[cfg(target_os="linux")]
    Creation(Box<creation::Call>),
    #[cfg(target_os="linux")]
    Join(Box<join::Call>),
    #[cfg(target_os="linux")]
    ClearHistory(Box<clear_history::Call>),
    #[cfg(target_os="linux")]
    ProfilePhotos(Box<profile_photos::Call>),
    #[cfg(target_os="linux")]
    OwnProfile(Box<own_profile::Call>),
    #[cfg(target_os="linux")]
    PinnedOrder(Box<pinned_order::Call>),
    #[cfg(target_os="linux")]
    FolderRules(Box<folder_rules::Call>),
    #[cfg(target_os="linux")]
    SignOut(Box<sign_out::Call>),
    #[cfg(target_os="linux")]
    ChatLeave(Box<chat_leave::Call>),
    #[cfg(target_os = "linux")]
    SourceProducer { account:String, reply:oneshot::Sender<Result<super::NativeProducer,HostError>> },
    #[cfg(target_os="linux")]
    ManagedFile {permit:Box<crate::outbox::ManagedPermit>,cancel:CancellationToken,
        request_id:Arc<std::sync::OnceLock<i64>>,reply:oneshot::Sender<Result<Value,HostError>>},
    StartAccount {
        account_id: String,
        spec: AccountSpec,
        scope: StartScope,
        reply: oneshot::Sender<Result<(), HostError>>,
    },
    StopAccount {
        account_id: String,
        reply: oneshot::Sender<Result<(), HostError>>,
    },
    StopAccountForRemoval {
        account_id: String,
        queued: super::removal::Command,
        reply: oneshot::Sender<RemovalStop>,
    },
    Call {
        #[cfg(target_os="linux")]
        sign_out_work:Option<Arc<super::sign_out_fence::Work>>,
        #[cfg(target_os="linux")]
        ordinary:Option<Arc<crate::clear_history::SendLease>>,
        #[cfg(target_os="linux")]
        album: Option<Arc<crate::album_sends::Frame>>,
        #[cfg(target_os="linux")]
        receipt: Option<Arc<crate::runtime::read_receipts::ReadFrame>>,
        #[cfg(target_os = "linux")]
        forward: Option<Arc<crate::runtime::forward_publication::ForwardPublication>>,
        #[cfg(target_os = "linux")]
        scheduled: Option<Arc<crate::outbox::ScheduledTextFrame>>,
        #[cfg(target_os = "linux")]
        attention: Option<Arc<crate::runtime::unread_attention::AttentionFrame>>,
        #[cfg(target_os = "linux")]
        auto_download: Option<Arc<crate::runtime::auto_download::AutoDownloadFrame>>,
        sticker: Option<Box<crate::sticker_sends::StickerFramePermit>>,
        #[cfg(target_os = "linux")]
        input: Option<super::inputs::InputScope>,
        request_id: Option<Arc<std::sync::OnceLock<i64>>>,
        method: String,
        params: Value,
        cancel: Option<CancellationToken>,
        queued_silent_text: bool,
        reply: oneshot::Sender<Result<Value, HostError>>,
    },
    /// Graceful stop; the supervisor task ends afterwards.
    Shutdown { reply: oneshot::Sender<()> },
    /// From `Failed`/`Incompatible`/`Restarting`: try again now with a fresh failure count.
    /// From `Running`: graceful stop, then start again.
    Restart { reply: oneshot::Sender<()> },
}

// ---------------------------------------------------------------------------------------
// Connection state shared by the supervisor loop and the reader task
// ---------------------------------------------------------------------------------------

enum PendingKind {
    #[cfg(target_os="linux")]
    Photo(Arc<photo::Record>),
    #[cfg(target_os="linux")]
    Creation(Arc<creation::Record>),
    #[cfg(target_os="linux")]
    Join(Arc<join::Record>),
    #[cfg(target_os="linux")]
    ClearHistory(Arc<clear_history::Record>),
    #[cfg(target_os="linux")]
    ProfilePhotos(Arc<profile_photos::Record>),
    #[cfg(target_os="linux")]
    OwnProfile(Arc<own_profile::Record>),
    #[cfg(target_os="linux")]
    PinnedOrder(Arc<pinned_order::Record>),
    #[cfg(target_os="linux")]
    FolderRules(Arc<folder_rules::Record>),
    #[cfg(target_os="linux")]
    SignOut(Arc<sign_out::Record>),
    #[cfg(target_os="linux")]
    SignOutStop(Arc<sign_out::Record>),
    #[cfg(target_os="linux")]
    ChatLeave(Arc<chat_leave::Record>),
    #[cfg(target_os="linux")]
    OrdinarySend(Arc<ordinary_send::Record>),
    #[cfg(target_os="linux")]
    ManagedFile(Box<crate::outbox::ManagedCompletion>),
    Initialize,
    Ping,
    Shutdown,
    AccountStart(String, StartScope, bool),
    AccountStop(String),
    RemovalStop(String),
    Call,
}

#[derive(Default)]
struct PendingOwner {
    #[cfg(target_os = "linux")]
    origin: Option<Arc<LogicalOwnerObservation>>,
    #[cfg(target_os = "linux")]
    managed: Option<Arc<ManagedPublication>>,
}
struct Pending {
    owner: PendingOwner,
    kind: PendingKind,
    method: &'static str,
    deadline: Instant,
    timeout: Duration,
    reply: oneshot::Sender<Result<Value, ErrorObject>>,
    /// Dropped with the entry; a cancel watcher ends when it sees the drop.
    _done: Option<oneshot::Sender<()>>,
}

/// Authority for byte zero belongs to the original record. A Pending write has
/// published nothing, so admission must be repeatable until a positive write.
#[cfg(target_os="linux")]
trait FramePublication: Send + Sync {
    // Optional original-record gate: a peer may answer after poll_write exposes
    // bytes but before its positive return is recorded. Never held over await.
    fn publication_gate(&self)->Option<&Mutex<()>> {None}
    fn admit(&self)->bool;
    fn published(&self);
    fn read_receipt(&self) -> Option<(&crate::runtime::read_receipts::ReadFrame, &Registry)> {
        None
    }
    fn forward_publication(&self) -> Option<&crate::runtime::forward_publication::ForwardPublication> {
        None
    }
    fn scheduled_album_publication(&self) -> Option<&crate::album_sends::Frame> { None }
    fn scheduled_publication(&self) -> Option<&crate::outbox::ScheduledTextFrame> {
        None
    }
    fn scheduled_file_publication(&self) -> Option<&crate::outbox::ScheduledFileFrame> { None }
    fn unread_attention(&self) -> Option<(&crate::runtime::unread_attention::AttentionFrame, &Registry)> {
        None
    }
    fn auto_download(&self) -> Option<(&crate::runtime::auto_download::AutoDownloadFrame, Arc<Registry>)> {
        None
    }
    fn refuse_publication(&self) {}
}

#[cfg(target_os = "linux")]
struct ManagedPublication {
    kind: Option<crate::managed_stage::RecordingKind>,
    scheduled: Option<Arc<crate::outbox::ScheduledFileFrame>>,
    connection: std::sync::Weak<Conn>,
    producer: super::NativeProducer,
    cancel: CancellationToken,
    id: i64,
    publication: Mutex<()>,
    published: AtomicBool,
}

#[cfg(target_os = "linux")]
struct LateManagedFile {
    completion: Box<crate::outbox::ManagedCompletion>,
    managed: Option<Arc<ManagedPublication>>,
}

#[cfg(target_os = "linux")]
impl FramePublication for ManagedPublication {
    fn publication_gate(&self) -> Option<&Mutex<()>> { Some(&self.publication) }

    fn admit(&self) -> bool {
        let Some(conn) = self.connection.upgrade() else { return false; };
        let eligible = conn.pending().get(&self.id).is_some_and(|record| {
            record.owner.managed.as_ref().is_some_and(|publication| std::ptr::eq(publication.as_ref(), self))
                && !self.cancel.is_cancelled() && Instant::now() < record.deadline
                && self.kind.is_none_or(|kind| self.producer.supports_recording(kind))
                && (self.scheduled.is_none() || self.producer.supports_file_schedule())
                && self.producer.same_connection(&conn.producer)
        });
        if !eligible { self.refuse_publication(); }
        eligible
    }

    fn scheduled_file_publication(&self) -> Option<&crate::outbox::ScheduledFileFrame> {
        self.scheduled.as_deref()
    }

    fn refuse_publication(&self) {
        let Some(conn) = self.connection.upgrade() else { return; };
        let mut pending = conn.pending();
        if !pending.get(&self.id).is_some_and(|record|
            record.owner.managed.as_ref().is_some_and(|publication| std::ptr::eq(publication.as_ref(), self)))
        {
            return;
        }
        let original = pending.remove(&self.id).expect("same original pending managed request");
        drop(pending);
        if let PendingKind::ManagedFile(completion) = original.kind {
            completion.no_wire();
        }
        let _ = original.reply.send(Err(ErrorObject::new(ErrorCode::Cancelled, "managed frame was not published")));
    }

    fn published(&self) { self.published.store(true, Ordering::Release); }
}

enum Out {
    Frame(Vec<u8>),
    #[cfg(target_os="linux")]
    TrackedFrame(Vec<u8>,Arc<dyn Send+Sync>),
    /// Original work guard outlives queueing, write_all and flush. Never Debug.
    #[cfg(target_os="linux")]
    OwnedFrame(Vec<u8>, Arc<dyn Send + Sync>, Arc<dyn FramePublication>),
    /// Close stdin and end the writer.
    Close,
}

// Delayed transfer events can survive a plugin restart in the delivery queue.
static NEXT_REQUEST_ID: AtomicI64 = AtomicI64::new(1);

struct Conn {
    #[cfg(target_os="linux")]
    leave_work:Mutex<HashMap<i64,Arc<chat_leave::Record>>>,
    #[cfg(target_os="linux")]
    leave_read_ids:Mutex<HashMap<i64,std::sync::Weak<chat_leave::ReadLineage>>>,
    #[cfg(target_os="linux")]
    leave_support_raw:AtomicBool,
    #[cfg(target_os="linux")]
    own_profile_work:Mutex<HashMap<i64,Arc<own_profile::Record>>>,
    #[cfg(target_os="linux")]
    pinned_order_work:Mutex<HashMap<i64,Arc<pinned_order::Record>>>,
    #[cfg(target_os="linux")]
    folder_rules_work:Mutex<HashMap<i64,Arc<folder_rules::Record>>>,
    #[cfg(target_os="linux")]
    sign_out_work:Mutex<HashMap<i64,Arc<sign_out::Record>>>,
    #[cfg(target_os="linux")]
    sign_out_calls:Mutex<HashMap<i64,Arc<sign_out::OrdinaryCall>>>,
    #[cfg(target_os="linux")]
    own_profile_read_ids:Mutex<HashMap<i64,std::sync::Weak<own_profile::ReadLineage>>>,
    #[cfg(target_os="linux")]
    pinned_order_read_ids:Mutex<HashMap<i64,std::sync::Weak<pinned_order::ReadLineage>>>,
    #[cfg(target_os="linux")]
    folder_rules_read_ids:Mutex<HashMap<i64,std::sync::Weak<folder_rules::ReadLineage>>>,
    #[cfg(target_os="linux")]
    sign_out_read_ids:Mutex<HashMap<i64,std::sync::Weak<sign_out::ReadLineage>>>,
    #[cfg(target_os="linux")]
    own_profile_support_raw:AtomicBool,
    #[cfg(target_os="linux")]
    pinned_order_support_raw:AtomicBool,
    #[cfg(target_os="linux")]
    folder_rules_support_raw:AtomicBool,
    #[cfg(target_os="linux")]
    sign_out_support_raw:AtomicBool,
    #[cfg(target_os="linux")]
    profile_photo_work:Mutex<HashMap<i64,Arc<profile_photos::Record>>>,
    #[cfg(target_os="linux")]
    profile_photo_reads:Mutex<HashMap<i64,std::sync::Weak<profile_photos::ReadLineage>>>,
    #[cfg(target_os="linux")]
    profile_photo_support_raw:AtomicBool,
    #[cfg(target_os="linux")]
    ordinary_send_work:Mutex<HashMap<i64,Arc<ordinary_send::Record>>>,
    #[cfg(target_os="linux")]
    clear_work:Mutex<HashMap<i64,Arc<clear_history::Record>>>,
    #[cfg(target_os="linux")]
    clear_read_ids:Mutex<HashMap<i64,std::sync::Weak<clear_history::ReadLineage>>>,
    #[cfg(target_os="linux")]
    clear_support_raw:AtomicBool,
    #[cfg(target_os="linux")]
    photo_work:Mutex<HashMap<i64,Arc<photo::Record>>>,
    #[cfg(target_os="linux")]
    creation_work:Mutex<HashMap<i64,Arc<creation::Record>>>,
    #[cfg(target_os="linux")]
    creation_support_raw:AtomicBool,
    #[cfg(target_os="linux")]
    join_work:Mutex<HashMap<i64,Arc<join::Record>>>,
    #[cfg(target_os="linux")]
    join_support_raw:AtomicBool,
    #[cfg(target_os="linux")]
    photo_support_raw:AtomicBool,
    #[cfg(target_os="linux")]
    photo_jobs:Option<Arc<crate::managed_sources::OwnedJobs>>,
    #[cfg(target_os="linux")]
    photo_callback_timeout:Duration,
    #[cfg(target_os="linux")]
    late:Mutex<HashMap<i64,LateManagedFile>>,
    #[cfg(target_os = "linux")]
    producer:Option<Arc<super::managed::Instance>>,
    #[cfg(target_os = "linux")]
    origins: Option<super::origins::Origins>,
    plugin_id: String,
    identity: Arc<()>,
    registry: std::sync::Weak<Registry>,
    pending: Mutex<HashMap<i64, Pending>>,
    writer: mpsc::Sender<Out>,
    /// Pings missed in a row (reset by every pong).
    ping_misses: AtomicU32,
    /// The reader is blocked on the full event queue; pings are not counted meanwhile.
    stalled: AtomicBool,
    /// Set once the handshake succeeded; events before it are a protocol slip, logged.
    initialized: AtomicBool,
}

impl Conn {
    #[cfg(target_os="linux")]
    fn leaves(&self)->std::sync::MutexGuard<'_,HashMap<i64,Arc<chat_leave::Record>>> {self.leave_work.lock().unwrap_or_else(std::sync::PoisonError::into_inner)}
    #[cfg(target_os="linux")]
    fn leave_reads(&self)->std::sync::MutexGuard<'_,HashMap<i64,std::sync::Weak<chat_leave::ReadLineage>>> {self.leave_read_ids.lock().unwrap_or_else(std::sync::PoisonError::into_inner)}
    #[cfg(target_os="linux")]
    fn own_profiles(&self)->std::sync::MutexGuard<'_,HashMap<i64,Arc<own_profile::Record>>> {self.own_profile_work.lock().unwrap_or_else(std::sync::PoisonError::into_inner)}
    #[cfg(target_os="linux")]
    fn pinned_orders(&self)->std::sync::MutexGuard<'_,HashMap<i64,Arc<pinned_order::Record>>> {self.pinned_order_work.lock().unwrap_or_else(std::sync::PoisonError::into_inner)}
    #[cfg(target_os="linux")]
    fn original_calls(&self)->std::sync::MutexGuard<'_,HashMap<i64,Arc<sign_out::OrdinaryCall>>> {self.sign_out_calls.lock().unwrap_or_else(std::sync::PoisonError::into_inner)}
    #[cfg(target_os="linux")]
    fn sign_out_jobs(&self)->std::sync::MutexGuard<'_,HashMap<i64,Arc<sign_out::Record>>> {self.sign_out_work.lock().unwrap_or_else(std::sync::PoisonError::into_inner)}
    #[cfg(target_os="linux")]
    fn sign_out_reads(&self)->std::sync::MutexGuard<'_,HashMap<i64,std::sync::Weak<sign_out::ReadLineage>>> {self.sign_out_read_ids.lock().unwrap_or_else(std::sync::PoisonError::into_inner)}
    #[cfg(target_os="linux")]
    fn folder_rule_jobs(&self)->std::sync::MutexGuard<'_,HashMap<i64,Arc<folder_rules::Record>>> {self.folder_rules_work.lock().unwrap_or_else(std::sync::PoisonError::into_inner)}
    #[cfg(target_os="linux")]
    fn own_profile_reads(&self)->std::sync::MutexGuard<'_,HashMap<i64,std::sync::Weak<own_profile::ReadLineage>>> {self.own_profile_read_ids.lock().unwrap_or_else(std::sync::PoisonError::into_inner)}
    #[cfg(target_os="linux")]
    fn pinned_order_reads(&self)->std::sync::MutexGuard<'_,HashMap<i64,std::sync::Weak<pinned_order::ReadLineage>>> {self.pinned_order_read_ids.lock().unwrap_or_else(std::sync::PoisonError::into_inner)}
    #[cfg(target_os="linux")]
    fn folder_rules_reads(&self)->std::sync::MutexGuard<'_,HashMap<i64,std::sync::Weak<folder_rules::ReadLineage>>> {self.folder_rules_read_ids.lock().unwrap_or_else(std::sync::PoisonError::into_inner)}
    #[cfg(target_os="linux")]
    fn profile_photos(&self)->std::sync::MutexGuard<'_,HashMap<i64,Arc<profile_photos::Record>>> {self.profile_photo_work.lock().unwrap_or_else(std::sync::PoisonError::into_inner)}
    #[cfg(target_os="linux")]
    fn profile_photo_reads(&self)->std::sync::MutexGuard<'_,HashMap<i64,std::sync::Weak<profile_photos::ReadLineage>>> {self.profile_photo_reads.lock().unwrap_or_else(std::sync::PoisonError::into_inner)}
    #[cfg(target_os="linux")]
    fn ordinary_sends(&self)->std::sync::MutexGuard<'_,HashMap<i64,Arc<ordinary_send::Record>>> {self.ordinary_send_work.lock().unwrap_or_else(std::sync::PoisonError::into_inner)}
    #[cfg(target_os="linux")]
    fn clears(&self)->std::sync::MutexGuard<'_,HashMap<i64,Arc<clear_history::Record>>> {self.clear_work.lock().unwrap_or_else(std::sync::PoisonError::into_inner)}
    #[cfg(target_os="linux")]
    fn clear_reads(&self)->std::sync::MutexGuard<'_,HashMap<i64,std::sync::Weak<clear_history::ReadLineage>>> {self.clear_read_ids.lock().unwrap_or_else(std::sync::PoisonError::into_inner)}
    #[cfg(target_os="linux")]
    fn joins(&self)->std::sync::MutexGuard<'_,HashMap<i64,Arc<join::Record>>> {
        self.join_work.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
    #[cfg(target_os="linux")]
    fn creations(&self)->std::sync::MutexGuard<'_,HashMap<i64,Arc<creation::Record>>> {
        self.creation_work.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
    #[cfg(target_os="linux")]
    fn photos(&self)->std::sync::MutexGuard<'_,HashMap<i64,Arc<photo::Record>>> {
        self.photo_work.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
    fn photo_phase(&self,id:i64)->Option<photo_raw::Phase> {
        #[cfg(target_os="linux")]
        {self.photos().get(&id).map(|record|record.phase())}
        #[cfg(not(target_os="linux"))]
        {let _=id;None}
    }
    #[cfg(target_os="linux")]
    fn late(&self)->std::sync::MutexGuard<'_,HashMap<i64,LateManagedFile>> {
        self.late.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
    #[cfg(target_os = "linux")]
    fn with_response_owner<T>(&self, id: i64,
        response: impl FnOnce(&mut HashMap<i64, Pending>, &mut HashMap<i64, LateManagedFile>) -> T,
    ) -> Option<T> {
        let publication = {
            let pending = self.pending();
            match pending.get(&id) {
                Some(record) => record.owner.managed.clone(),
                None => self.late().get(&id).and_then(|record| record.managed.clone()),
            }
        };
        // Same lock order as actual byte zero and timeout hand-off. A match from
        // the first lookup alone cannot grant authority over a newer entry.
        let _publication = publication.as_ref().map(|publication| publication.publication.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner));
        if publication.as_ref().is_some_and(|publication| !publication.published.load(Ordering::Acquire)) {
            return None;
        }
        let mut pending = self.pending();
        let mut late = self.late();
        let current = match pending.get(&id) {
            Some(record) => record.owner.managed.as_ref(),
            None => late.get(&id).and_then(|record| record.managed.as_ref()),
        };
        let same = match (publication.as_ref(), current) {
            (None, None) => true,
            (Some(original), Some(current)) => Arc::ptr_eq(original, current),
            _ => false,
        };
        same.then(|| response(&mut pending, &mut late))
    }

    #[cfg(target_os = "linux")]
    fn collide_managed_response(&self, id: i64) -> bool {
        let mut notify = None;
        let handled = self.with_response_owner(id, |pending, late| {
            if matches!(pending.get(&id).map(|p| &p.kind), Some(PendingKind::ManagedFile(_)))
                && let Some(p) = pending.remove(&id)
                && let PendingKind::ManagedFile(completion) = p.kind
            {
                completion.timeout();
                let publication = p.owner.managed;
                if publication.is_none() || late.len() < 4 {
                    late.insert(id, LateManagedFile { completion, managed: publication });
                }
                notify = Some(p.reply);
                true
            } else if let Some(record) = late.get(&id) {
                record.completion.timeout();
                true
            } else {
                false
            }
        }).unwrap_or(true);
        if let Some(reply) = notify {
            let _ = reply.send(Err(ErrorObject::new(ErrorCode::Unavailable,
                "original managed response unavailable")));
            self.send_cancel(id);
        }
        handled
    }

    #[cfg(target_os = "linux")]
    async fn watch_managed_cancel(self: Arc<Self>, id: i64, cancel: CancellationToken,
        done: oneshot::Receiver<()>, publication: Option<Arc<ManagedPublication>>) {
        tokio::select! {
            _ = cancel.cancelled() => {
                let allowed = if let Some(publication) = publication {
                    let _publication = publication.publication.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                    publication.published.load(Ordering::Acquire) && self.pending().get(&id).is_some_and(|p|
                        p.owner.managed.as_ref().is_some_and(|current| Arc::ptr_eq(&publication, current)))
                } else {
                    self.pending().contains_key(&id)
                };
                if allowed { self.send_cancel(id); }
            },
            _ = done => {},
        }
    }

    #[cfg(target_os = "linux")]
    fn expire_guarded_managed(&self, now: Instant) {
        let overdue = self.pending().values().filter(|p| p.deadline <= now)
            .filter_map(|p| p.owner.managed.clone()).collect::<Vec<_>>();
        for publication in overdue {
            // Same order as writer and reader. Keep Pending locked until the
            // positively published observer is inserted in the bounded late map.
            let _publication = publication.publication.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut pending = self.pending();
            let Some(p) = pending.remove(&publication.id) else { continue; };
            let published = publication.published.load(Ordering::Acquire);
            if let PendingKind::ManagedFile(completion) = p.kind {
                if published {
                    completion.timeout();
                    let mut late = self.late();
                    if late.len() < 4 {
                        late.insert(publication.id, LateManagedFile { completion, managed: Some(publication.clone()) });
                    }
                } else {
                    completion.no_wire();
                }
            }
            drop(pending);
            if published {
                self.send_cancel(publication.id);
            }
            let _ = p.reply.send(Err(timeout_error(p.method)));
        }
    }

    fn pending(&self) -> std::sync::MutexGuard<'_, HashMap<i64, Pending>> {
        self.pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Queue a frame. `false` when the writer is gone or its queue is full (the plugin has
    /// stopped reading stdin, §2.4).
    fn send_frame(&self, frame: Vec<u8>) -> bool {
        #[cfg(target_os="linux")]
        if let Some(record)=serde_json::from_slice::<Value>(&frame).ok()
            .and_then(|value|value.get("id").and_then(Value::as_i64)).and_then(|id|self.original_calls().get(&id).cloned()) {
            return self.writer.try_send(Out::OwnedFrame(frame,record.clone(),record)).is_ok();
        }
        #[cfg(target_os="linux")]
        let output=match self.frame_work(&frame) {
            Ok(Some(actual))=>Out::TrackedFrame(frame,actual),
            Ok(None)=>Out::Frame(frame),Err(_)=>return false,
        };
        #[cfg(not(target_os="linux"))]
        let output=Out::Frame(frame);
        match self.writer.try_send(output) {
            Ok(()) => true,
            Err(mpsc::error::TrySendError::Full(_)) => {
                warn!(plugin = %self.plugin_id, "write queue full: plugin is not reading stdin");
                false
            }
            Err(mpsc::error::TrySendError::Closed(_)) => false,
        }
    }

    #[cfg(target_os="linux")]
    fn frame_work(&self,frame:&[u8])->Result<Option<Arc<super::sign_out_fence::Work>>,HostError> {
        let value:Value=serde_json::from_slice(frame).map_err(HostError::Json)?;
        let Some(method)=value.get("method").and_then(Value::as_str) else {return Ok(None);};
        if matches!(method,"initialize"|"shutdown"|"ping"|CANCEL_METHOD) {return Ok(None);}
        let registry=self.registry.upgrade().ok_or(HostError::ShuttingDown)?;
        registry.sign_out_lanes.admit(&self.plugin_id,value.get("params").and_then(|v|v.get("account_id")).and_then(Value::as_str).unwrap_or("")).map(Some)
    }
    #[cfg(target_os="linux")]
    fn respond_owned(&self,id:Option<RequestId>,result:Result<Value,ErrorObject>,actual:Arc<dyn Send+Sync>) {
        let Some(id)=id else {return;};
        let response=match result {Ok(value)=>Response::ok(id,value),Err(error)=>Response::err(id,error)};
        if let Ok(frame)=encode(&response) {let _=self.writer.try_send(Out::TrackedFrame(frame,actual));}
    }
    #[cfg(target_os="linux")]
    fn send_owned_frame(&self,frame:Vec<u8>,actual:Arc<dyn Send+Sync>,publication:Arc<dyn FramePublication>)->bool {
        struct Both { _actual:Arc<dyn Send+Sync>, _work:Arc<super::sign_out_fence::Work> }
        let actual:Arc<dyn Send+Sync>=match self.frame_work(&frame) {
            Ok(Some(work))=>Arc::new(Both {_actual:actual,_work:work}),
            Ok(None)=>actual,Err(_)=>return false,
        };
        self.writer.try_send(Out::OwnedFrame(frame,actual,publication)).is_ok()
    }

    fn send_json<T: serde::Serialize>(&self, msg: &T) -> bool {
        match encode(msg) {
            Ok(f) => self.send_frame(f),
            Err(e) => {
                error!(plugin = %self.plugin_id, "cannot encode frame: {e}");
                false
            }
        }
    }

    /// Answer a plugin request. Notifications (`id` = `None`) get nothing (§2.3); use
    /// [`Conn::reject_frame`] for frames whose id could not be read.
    fn respond(&self, id: Option<RequestId>, result: Result<Value, ErrorObject>) {
        let Some(id) = id else { return };
        let resp = match result {
            Ok(v) => Response::ok(id, v),
            Err(e) => Response::err(id, e),
        };
        self.send_json(&resp);
    }

    /// `INVALID_REQUEST` for a frame that is not a JSON-RPC message, with `id: null` when
    /// no id could be read (§2.2).
    fn reject_frame(&self, id: Option<RequestId>, reason: String) {
        self.send_json(&Response::<Value>::err(
            id,
            ErrorObject::new(ErrorCode::InvalidRequest, reason),
        ));
    }

    fn send_cancel(&self, id: i64) {
        self.send_json(&CancelParams::notification(id));
    }

    /// Register and send a request. Returns the id and the reply receiver, or `None` when
    /// the frame could not be queued (the caller treats the connection as dead).
    fn request(
        &self,
        kind: PendingKind,
        method: &'static str,
        params: Value,
        timeout: Duration,
        cancel: Option<CancellationToken>,
        conn: &Arc<Conn>,
    ) -> Option<(i64, oneshot::Receiver<Result<Value, ErrorObject>>)> {
        let id = NEXT_REQUEST_ID.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        let (done_tx, done_rx) = oneshot::channel::<()>();
        let frame = encode(&Request::new(id, method, params)).ok()?;
        let lifecycle = match &kind {
            PendingKind::AccountStart(account, _, _) => Some((account.clone(), true)),
            PendingKind::AccountStop(account) | PendingKind::RemovalStop(account) => Some((account.clone(), false)),
            #[cfg(target_os="linux")] PendingKind::SignOutStop(record)=>Some((record.account().into(),false)),
            _ => None,
        };
        #[cfg(target_os = "linux")]
        let origin_reservation = if let Some(origins) = &self.origins {
            match &kind {
                PendingKind::AccountStart(account, scope, _) => Some(origins.start(account, scope.origin()?)?),
                PendingKind::AccountStop(account) | PendingKind::RemovalStop(account) =>
                    Some(origins.stop(account, LifecycleRequest::new(&self.identity, id))?),
                PendingKind::SignOutStop(record)=>Some(origins.stop(record.account(),LifecycleRequest::new(&self.identity,id))?),
                _ => None,
            }
        } else { None };
        let registry = if let Some((account, start)) = &lifecycle {
            let registry = self.registry.upgrade()?;
            if !registry.begin_lifecycle(&self.plugin_id, account, LifecycleRequest::new(&self.identity, id), *start) { return None; }
            Some(registry)
        } else { None };
        #[cfg(target_os="linux")]
        let retiring=match &kind {PendingKind::SignOutStop(record)=>{record.stop_id(id);Some(record.clone())},_=>None};
        self.pending().insert(
            id,
            Pending {
                owner: PendingOwner { #[cfg(target_os = "linux")]
                    origin: origin_reservation.as_ref().map(|reservation| Arc::new(reservation.origin().clone())),
                    ..PendingOwner::default() },
                kind,
                method,
                deadline: Instant::now() + timeout,
                timeout,
                reply: tx,
                _done: Some(done_tx),
            },
        );
        #[cfg(target_os="linux")]
        let sent=match retiring {Some(record)=>record.stop_frame(frame).is_some_and(|out|self.writer.try_send(out).is_ok()),None=>self.send_frame(frame)};
        #[cfg(not(target_os="linux"))]
        let sent=self.send_frame(frame);
        if !sent {
            self.pending().remove(&id);
            if let (Some(registry), Some((account, _))) = (&registry, &lifecycle) {
                registry.finish_lifecycle(&self.plugin_id, account, &LifecycleRequest::new(&self.identity, id), false);
            }
            return None;
        }
        #[cfg(target_os = "linux")]
        if let Some(reservation) = origin_reservation { reservation.commit(); }
        if let Some(token) = cancel {
            let conn = Arc::clone(conn);
            tokio::spawn(async move {
                tokio::select! {
                    _ = token.cancelled() => {
                        if conn.pending().contains_key(&id) {
                            debug!(plugin = %conn.plugin_id, id, "caller cancelled; sending $/cancelRequest");
                            conn.send_cancel(id);
                        }
                    }
                    _ = done_rx => {}
                }
            });
        }
        Some((id, rx))
    }

    /// Fail every pending request (process died).
    fn fail_all(&self, registry: &Registry, reason: &str) {
        #[cfg(target_os="linux")]
        for (_,late) in self.late().drain() {
            late.completion.observe(Err(ErrorObject::new(ErrorCode::Internal,"native process ended; holders remain unknown")));
        }
        let drained: Vec<(i64, Pending)> = self.pending().drain().collect();
        for (id, p) in drained {
            fail_lifecycle(self, registry, id, &p.kind);
            match &p.kind {
                PendingKind::AccountStart(acc, scope, _) => {
                    registry.update_start_metadata(&self.plugin_id, acc, scope, |r| {
                        r.info.phase = AccountPhase::Stopped;
                        r.info.state = AccountState::Disconnected;
                        r.info.detail = Some(reason.to_owned());
                    });
                }
                PendingKind::AccountStop(acc) | PendingKind::RemovalStop(acc) => {
                    registry.update_pending(self, acc, &p.owner, |r| {
                        r.info.phase = AccountPhase::Stopped;
                        r.info.state = AccountState::Disconnected;
                        r.info.wanted = false;
                    });
                }
                _ => {}
            }
            #[cfg(target_os="linux")]
            if let PendingKind::Photo(record)=&p.kind {record.cancel();}
            #[cfg(target_os="linux")]
            if let PendingKind::Creation(record)=&p.kind {record.cancel();}
            #[cfg(target_os="linux")]
            if let PendingKind::Join(record)=&p.kind {record.retain();}
            #[cfg(target_os="linux")]
            if let PendingKind::ClearHistory(record)=&p.kind {record.retain();}
            #[cfg(target_os="linux")]
            if let PendingKind::ProfilePhotos(record)=&p.kind {record.retain();}
            #[cfg(target_os="linux")]
            if let PendingKind::OwnProfile(record)=&p.kind {record.retain();}
            #[cfg(target_os="linux")]
            if let PendingKind::PinnedOrder(record)=&p.kind {record.retain();}
            #[cfg(target_os="linux")]
            if let PendingKind::FolderRules(record)=&p.kind {record.retain();}
            #[cfg(target_os="linux")]
            if let PendingKind::SignOut(record)|PendingKind::SignOutStop(record)=&p.kind {record.retain();}
            #[cfg(target_os="linux")]
            if let PendingKind::ChatLeave(record)=&p.kind {record.retain();}
            #[cfg(target_os="linux")]
            if let PendingKind::OrdinarySend(record)=&p.kind {record.retain();}
            #[cfg(target_os="linux")]
            if let PendingKind::ManagedFile(completion)=p.kind {
                completion.observe(Err(ErrorObject::new(ErrorCode::Internal,"native process ended; holders remain unknown")));
            }
            let _ = p
                .reply
                .send(Err(ErrorObject::new(ErrorCode::Internal, reason)));
        }
    }
}

/// One queued event on its way to the sink.
struct Delivery {
    #[cfg(target_os="linux")]
    actual:Option<Arc<super::sign_out_fence::Work>>,
    #[cfg(target_os = "linux")]
    origin: Option<LogicalOwnerObservation>,
    event: Event,
    #[cfg(target_os = "linux")]
    receipt_echo: Option<ordinary_send::InboxEcho>,
    #[cfg(target_os = "linux")]
    source: Option<super::OwnedEventSource>,
    /// Answer this id after delivery (the event was sent as a request).
    ack: Option<(RequestId, Arc<Conn>)>,
}

struct DeliveryTarget {
    raw: Arc<dyn EventSink>,
    #[cfg(target_os = "linux")]
    owned: Option<Arc<dyn OwnedEventSink>>,
}

// ---------------------------------------------------------------------------------------
// The supervisor
// ---------------------------------------------------------------------------------------

pub(crate) struct Supervisor {
    #[cfg(target_os = "linux")]
    pub(super) source_inputs: Option<crate::managed_sources::OwnerBarriers>,
    #[cfg(target_os="linux")]
    pub(super) photo_jobs:Option<Arc<crate::managed_sources::OwnedJobs>>,
    #[cfg(target_os = "linux")]
    pub(super) directories: Option<Arc<super::directories::AccountDirectories>>,
    #[cfg(target_os = "linux")]
    pub(super) owned_sink: Option<Arc<dyn OwnedEventSink>>,
    pub plugin_id: String,
    pub info: PluginInfo,
    pub config: Arc<HostConfig>,
    pub registry: Arc<Registry>,
    pub sink: Arc<dyn EventSink>,
    pub secrets: Arc<dyn SecretStore>,
    pub rx: mpsc::Receiver<Command>,
    pub failures: u32,
    /// The last failure, for `Restarting`/`Failed`.
    pub last_failure: String,
}

type QueuedStart = (String, AccountSpec, StartScope, oneshot::Sender<Result<(), HostError>>);

enum Outcome {
    /// `shutdown`/disable finished; the task ends and then answers the caller.
    Shutdown(Option<oneshot::Sender<()>>),
    /// Manual restart requested; try again with a fresh counter.
    Restart,
    /// Another major version.
    Incompatible(String),
    /// Crash, hang or protocol error.
    Failed(String),
}

/// What the loop decided to do with a command received while no process can serve it.
enum Idle {
    Shutdown(oneshot::Sender<()>),
    /// Manual restart: fresh failure count.
    Restart(oneshot::Sender<()>),
    /// The backoff elapsed: next attempt, count kept.
    Timer,
}

impl Supervisor {
    #[cfg(target_os="linux")]
    fn managed_file(&self,conn:&Arc<Conn>,permit:crate::outbox::ManagedPermit,cancel:CancellationToken,
        request_id:Arc<std::sync::OnceLock<i64>>,reply:oneshot::Sender<Result<Value,HostError>>) {
        if cancel.is_cancelled() || !permit.producer().same_connection(&conn.producer) {
            permit.split().1.no_wire();let _=reply.send(Err(HostError::ShuttingDown));return;
        }
        let id=NEXT_REQUEST_ID.fetch_add(1,Ordering::Relaxed);
        let permit_producer = permit.producer().clone();
        let (grant,completion)=permit.split();
        if request_id.set(id).is_err() {
            completion.no_wire();let _=reply.send(Err(HostError::ShuttingDown));return;
        }
        let kind = grant.params()["kind"].as_str().and_then(crate::managed_stage::RecordingKind::from_wire);
        let scheduled = grant.scheduled();
        let publication = (kind.is_some() || scheduled.is_some()).then(|| Arc::new(ManagedPublication {
            kind, scheduled, connection: Arc::downgrade(conn), producer: permit_producer,
            cancel: cancel.clone(), id, publication: Mutex::new(()), published: AtomicBool::new(false),
        }));
        let frame=match encode(&Request::new(id,"messages.send_file",grant.params())) {
            Ok(frame)=>frame,Err(error)=>{completion.no_wire();let _=reply.send(Err(HostError::Json(error)));return;}
        };
        let (tx,rx)=oneshot::channel();let (done_tx,done_rx)=oneshot::channel();
        let timeout=self.config.request_timeout("messages.send_file");
        conn.pending().insert(id,Pending {owner:PendingOwner { managed: publication.clone(), ..Default::default() },
            kind:PendingKind::ManagedFile(Box::new(completion)),
            method:"messages.send_file",deadline:Instant::now()+timeout,timeout,reply:tx,_done:Some(done_tx)});
        if !grant.publish(|producer| {
            if cancel.is_cancelled() || !producer.same_connection(&conn.producer) {
                return false;
            }
            if let Some(gate) = &publication {
                conn.send_owned_frame(frame, gate.clone(), gate.clone())
            } else {
                conn.send_frame(frame)
            }
        }) {
            if let Some(pending)=conn.pending().remove(&id)
                && let PendingKind::ManagedFile(completion)=pending.kind {completion.no_wire();}
            let _=reply.send(Err(HostError::code(ErrorCode::Internal,"managed frame was not queued")));return;
        }
        tokio::spawn(conn.clone().watch_managed_cancel(id, cancel, done_rx, publication));
        tokio::spawn(async move {
            let result=match rx.await {Ok(Ok(value))=>Ok(value),Ok(Err(error))=>Err(HostError::rpc(error)),Err(_)=>Err(HostError::ShuttingDown)};
            let _=reply.send(result);
        });
    }
    // The ordinary raw/typed/tracked Call paths converge here at the actual
    // writer queue. A local refusal leaves this connection healthy and sends no
    // request/cancellation. Managed admission takes the same short reservation.
    #[cfg(test)]
    fn queue_call(&self, conn: &Conn, method: &str, params: &Value, frame: Vec<u8>,
        #[cfg(target_os = "linux")] input:Option<&super::inputs::InputScope>)
        -> Result<bool, HostError> {
        self.queue_call_retained(conn,method,params,frame,#[cfg(target_os="linux")] input,#[cfg(target_os="linux")] None)
    }
    fn queue_call_retained(&self, conn: &Conn, method: &str, params: &Value, frame: Vec<u8>,
        #[cfg(target_os = "linux")] input:Option<&super::inputs::InputScope>,
        #[cfg(target_os="linux")] ordinary:Option<&Arc<ordinary_send::Record>>)
        -> Result<bool, HostError> {
        let send=|| {
            #[cfg(target_os="linux")]
            if let Some(record)=ordinary {return record.queue(frame);}
            conn.send_frame(frame)
        };
        #[cfg(target_os = "linux")]
        if let Some(inputs) = &self.source_inputs {
            if input.is_some_and(|input|!input.live()) { return Err(HostError::ShuttingDown); }
            return inputs.generic_frame(method, params,input.map(|input|input.observed()),send)
                .map_err(|_| HostError::code(ErrorCode::NotSupported,
                    "generic file inputs are unavailable while managed sources are retained"));
        }
        let _ = (method, params);
        Ok(send())
    }

    pub async fn run(mut self) {
        let (deliver_tx, deliver_rx) = mpsc::channel::<Delivery>(self.config.event_queue);
        let delivery = tokio::spawn(delivery_loop(
            self.plugin_id.clone(),
            DeliveryTarget { raw: Arc::clone(&self.sink), #[cfg(target_os = "linux")] owned: self.owned_sink.clone() },
            deliver_rx,
        ));
        let shutdown_reply: Option<oneshot::Sender<()>> = loop {
            self.registry
                .set_plugin_state(&self.plugin_id, PluginState::Starting);
            let idle = match self.run_process(&deliver_tx).await {
                Outcome::Shutdown(reply) => break reply,
                Outcome::Restart => {
                    // A requested restart must start each wanted account on the
                    // replacement process just like recovery from a process exit.
                    self.park_accounts("plugin restarting");
                    self.failures = 0;
                    continue;
                }
                Outcome::Incompatible(api_version) => {
                    warn!(plugin = %self.plugin_id, %api_version, "incompatible API major version");
                    self.park_accounts("plugin speaks an incompatible API version");
                    self.registry.set_plugin_state(
                        &self.plugin_id,
                        PluginState::Incompatible { api_version },
                    );
                    self.wait_idle(None).await
                }
                Outcome::Failed(reason) => {
                    self.failures += 1;
                    self.last_failure = reason.clone();
                    self.park_accounts(&format!("plugin restarting: {reason}"));
                    if self.failures >= self.config.max_failures {
                        error!(plugin = %self.plugin_id, failures = self.failures, "giving up: {reason}");
                        self.registry
                            .set_plugin_state(&self.plugin_id, PluginState::Failed { reason });
                        self.wait_idle(None).await
                    } else {
                        let delay = self.config.backoff(self.failures);
                        warn!(plugin = %self.plugin_id, failures = self.failures, ?delay, "restarting: {reason}");
                        self.registry.set_plugin_state(
                            &self.plugin_id,
                            PluginState::Restarting {
                                failures: self.failures,
                                delay,
                                reason,
                            },
                        );
                        self.wait_idle(Some(delay)).await
                    }
                }
            };
            match idle {
                Idle::Shutdown(reply) => break Some(reply),
                Idle::Restart(reply) => {
                    self.failures = 0;
                    let _ = reply.send(());
                }
                Idle::Timer => {}
            }
        };
        self.park_accounts("plugin stopped");
        {
            let mut g = self.registry.lock();
            if let Some(e) = g.get_mut(&self.plugin_id) {
                e.cmd = None;
                for r in e.accounts.values_mut() {
                    r.info.wanted = false;
                }
            }
        }
        self.registry
            .set_plugin_state(&self.plugin_id, PluginState::Stopped);
        drop(deliver_tx);
        let _ = delivery.await;
        info!(plugin = %self.plugin_id, "supervisor ended");
        if let Some(reply) = shutdown_reply {
            let _ = reply.send(());
        }
    }

    /// Every account to `Stopped`/`disconnected`; `wanted` is kept so a restart resumes them.
    fn park_accounts(&self, detail: &str) {
        for (id, _, phase) in self.registry.accounts_of(&self.plugin_id) {
            if phase != AccountPhase::Stopped {
                self.registry.update_account(&self.plugin_id, &id, |r| {
                    r.info.phase = AccountPhase::Stopped;
                    r.info.state = AccountState::Disconnected;
                    r.info.reconnecting = false;
                    r.info.detail = Some(detail.to_owned());
                });
            }
        }
    }

    /// Serve commands while no process runs. With a delay, returns `Restart` (no reply) when
    /// the delay elapses; without one, waits for `Shutdown`/`Restart`.
    async fn wait_idle(&mut self, delay: Option<Duration>) -> Idle {
        let sleep = tokio::time::sleep(delay.unwrap_or(Duration::from_secs(1 << 30)));
        tokio::pin!(sleep);
        loop {
            tokio::select! {
                () = &mut sleep, if delay.is_some() => return Idle::Timer,
                cmd = self.rx.recv() => {
                    let Some(cmd) = cmd else {
                        let (tx, _rx) = oneshot::channel();
                        return Idle::Shutdown(tx);
                    };
                    match cmd {
                        #[cfg(target_os = "linux")]
                        Command::ClearHistory(call) => {
                            // No frame from this queued call was published. Revoke
                            // only its authority; retained records drain separately.
                            call.cancel.cancel();
                            let _ = call.reply.send(Err(self.not_running()));
                        },
                        #[cfg(target_os = "linux")]
                        Command::ProfilePhotos(call)=>{call.cancel.cancel();let _=call.reply.send(Err(self.not_running()));},
                        #[cfg(target_os="linux")]
                        Command::OwnProfile(call)=>{call.cancel.cancel();let _=call.reply.send(Err(self.not_running()));},
                        #[cfg(target_os="linux")]
                        Command::PinnedOrder(call)=>{call.cancel.cancel();let _=call.reply.send(Err(self.not_running()));},
                        #[cfg(target_os="linux")]
                        Command::FolderRules(call)=>{call.cancel.cancel();let _=call.reply.send(Err(self.not_running()));},
                    #[cfg(target_os="linux")]
                        Command::SignOut(call)=>{call.cancel.cancel();let _=call.reply.send(Err(self.not_running()));},
                        #[cfg(target_os="linux")]
                        Command::ChatLeave(call)=>{call.cancel.cancel();let _=call.reply.send(Err(self.not_running()));},
                        #[cfg(target_os="linux")]
                        Command::Creation(call)=>{let _=call.reply.send(Err(self.not_running()));},
                        #[cfg(target_os="linux")]
                        Command::Join(call)=>{let _=call.reply.send(Err(self.not_running()));},
                        #[cfg(target_os = "linux")]
                        Command::Photo(call)=>{let _=call.reply.send(Err(self.not_running()));},
                        #[cfg(target_os="linux")]
                        Command::SourceProducer {reply,..} => {let _=reply.send(Err(self.not_running()));},
                        #[cfg(target_os="linux")]
                        Command::ManagedFile {permit,reply,..} => {
                            permit.split().1.no_wire();let _=reply.send(Err(self.not_running()));
                        },
                        Command::Shutdown { reply } => return Idle::Shutdown(reply),
                        Command::Restart { reply } => return Idle::Restart(reply),
                        Command::StartAccount { account_id, spec, scope, reply } => {
                            // Remember the wish; the account starts after the restart.
                            let r = self.remember_start(&account_id, spec, scope, delay.is_some());
                            let _ = reply.send(r);
                        }
                        Command::StopAccount { account_id, reply } => {
                            self.registry.update_account(&self.plugin_id, &account_id, |r| {
                                r.info.wanted = false;
                                r.info.phase = AccountPhase::Stopped;
                                r.info.state = AccountState::Disconnected;
                            });
                            let _ = reply.send(Ok(()));
                        }
                        Command::StopAccountForRemoval { account_id, queued, reply } => {
                            let _ = reply.send(self.local_removal_stop(&account_id, &queued));
                        }
                        Command::Call { reply, .. } => {
                            let _ = reply.send(Err(self.not_running()));
                        }
                    }
                }
            }
        }
    }

    fn not_running(&self) -> HostError {
        HostError::PluginNotRunning {
            plugin_id: self.plugin_id.clone(),
            state: self
                .registry
                .plugin_state(&self.plugin_id)
                .unwrap_or(PluginState::Stopped),
        }
    }

    /// Record a start wish while the process is down. Accepted while a restart is pending
    /// (the account resumes with the plugin); refused when the plugin has given up.
    fn remember_start(
        &self,
        account_id: &str,
        spec: AccountSpec,
        scope: StartScope,
        will_restart: bool,
    ) -> Result<(), HostError> {
        if !will_restart {
            return Err(self.not_running());
        }
        self.check_single_account(account_id)?;
        if !self.registry.set_start(&self.plugin_id, account_id, spec.clone(), &scope) { return Err(HostError::ShuttingDown); }
        if self.registry
            .update_start(&self.plugin_id, account_id, &scope, true, |r| {
                r.spec = spec;
                r.info.wanted = true;
                r.info.detail = Some("waiting for the plugin to restart".to_owned());
            }).is_none() { return Err(HostError::ShuttingDown); }
        Ok(())
    }

    fn check_single_account(&self, account_id: &str) -> Result<(), HostError> {
        let multi = self.info.manifest.as_ref().is_some_and(|m| m.multi_account);
        if multi {
            return Ok(());
        }
        let other =
            self.registry
                .accounts_of(&self.plugin_id)
                .into_iter()
                .any(|(id, wanted, phase)| {
                    id != account_id && (wanted || phase != AccountPhase::Stopped)
                });
        if other {
            Err(HostError::SingleAccount(self.plugin_id.clone()))
        } else {
            Ok(())
        }
    }

    // -----------------------------------------------------------------------------------
    // One process lifetime
    // -----------------------------------------------------------------------------------

    async fn run_process(&mut self, deliver_tx: &mpsc::Sender<Delivery>) -> Outcome {
        let Some(exe) = self.info.executable.clone() else {
            return Outcome::Failed("entry[0] is not installed".into());
        };
        let Some(manifest) = self.info.manifest.clone() else {
            return Outcome::Failed("manifest is invalid".into());
        };

        let mut cmd = tokio::process::Command::new(&exe);
        cmd.args(&manifest.entry[1..])
            .current_dir(&self.info.dir)
            .envs(&self.config.env)
            .envs(manifest.env.clone().unwrap_or_default())
            .env(ch_protocol::env::PLUGIN_ID, &self.plugin_id)
            .env(ch_protocol::env::API_VERSION, ch_protocol::API_VERSION)
            .env(ch_protocol::env::LOG_LEVEL, self.config.log_level.as_str())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => return Outcome::Failed(format!("spawn {}: {e}", exe.display())),
        };
        info!(plugin = %self.plugin_id, pid = child.id(), "spawned {}", exe.display());
        let stdin = child.stdin.take().expect("piped stdin");
        let stdout = child.stdout.take().expect("piped stdout");
        let stderr = child.stderr.take().expect("piped stderr");

        let (writer_tx, writer_rx) = mpsc::channel::<Out>(self.config.write_queue);
        let writer = tokio::spawn(writer_loop(stdin, writer_rx));
        let stderr_task = tokio::spawn(stderr_loop(
            self.plugin_id.clone(),
            stderr,
            self.config.plugin_log_path(&self.plugin_id),
            self.config.stderr_lines_per_sec,
        ));
        let conn = Arc::new(Conn {
            #[cfg(target_os="linux")]
            leave_work:Mutex::default(),
            #[cfg(target_os="linux")]
            leave_read_ids:Mutex::default(),
            #[cfg(target_os="linux")]
            leave_support_raw:AtomicBool::new(false),
            #[cfg(target_os="linux")]
            own_profile_work:Mutex::default(),
            #[cfg(target_os="linux")]
            pinned_order_work:Mutex::default(),
            #[cfg(target_os="linux")]
            folder_rules_work:Mutex::default(),
            #[cfg(target_os="linux")] sign_out_work:Mutex::default(),
            #[cfg(target_os="linux")] sign_out_calls:Mutex::default(),
            #[cfg(target_os="linux")]
            own_profile_read_ids:Mutex::default(),
            #[cfg(target_os="linux")]
            pinned_order_read_ids:Mutex::default(),
            #[cfg(target_os="linux")]
            folder_rules_read_ids:Mutex::default(),
            #[cfg(target_os="linux")] sign_out_read_ids:Mutex::default(),
            #[cfg(target_os="linux")]
            own_profile_support_raw:AtomicBool::new(false),
            #[cfg(target_os="linux")]
            pinned_order_support_raw:AtomicBool::new(false),
            #[cfg(target_os="linux")]
            folder_rules_support_raw:AtomicBool::new(false),
            #[cfg(target_os="linux")] sign_out_support_raw:AtomicBool::new(false),
            #[cfg(target_os="linux")]
            profile_photo_work:Mutex::default(),
            #[cfg(target_os="linux")]
            profile_photo_reads:Mutex::default(),
            #[cfg(target_os="linux")]
            profile_photo_support_raw:AtomicBool::new(false),
            #[cfg(target_os="linux")]
            ordinary_send_work:Mutex::default(),
            #[cfg(target_os="linux")]
            photo_work:Mutex::default(),
            #[cfg(target_os="linux")]
            clear_work:Mutex::default(),
            #[cfg(target_os="linux")]
            clear_read_ids:Mutex::default(),
            #[cfg(target_os="linux")]
            clear_support_raw:AtomicBool::new(false),
            #[cfg(target_os="linux")]
            join_work:Mutex::default(),
            #[cfg(target_os="linux")]
            join_support_raw:AtomicBool::new(false),
            #[cfg(target_os="linux")]
            creation_work:Mutex::default(),
            #[cfg(target_os="linux")]
            creation_support_raw:AtomicBool::new(false),
            #[cfg(target_os="linux")]
            photo_support_raw:AtomicBool::new(false),
            #[cfg(target_os="linux")]
            photo_jobs:self.photo_jobs.clone(),
            #[cfg(target_os="linux")]
            photo_callback_timeout:self.config.request_timeout("sources.group_photo"),
            #[cfg(target_os="linux")]
            late:Mutex::default(),
            #[cfg(target_os = "linux")]
            producer:super::managed::Instance::spawned(child.id()),
            #[cfg(target_os = "linux")]
            origins: self.owned_sink.as_ref().map(|_| super::origins::Origins::new()),
            plugin_id: self.plugin_id.clone(),
            identity: Arc::new(()),
            registry: Arc::downgrade(&self.registry),
            pending: Mutex::new(HashMap::new()),
            writer: writer_tx,
            ping_misses: AtomicU32::new(0),
            stalled: AtomicBool::new(false),
            initialized: AtomicBool::new(false),
        });
        let reader = tokio::spawn(reader_loop(
            Arc::clone(&conn),
            stdout,
            Arc::clone(&self.registry),
            Arc::clone(&self.secrets),
            deliver_tx.clone(),
        ));

        let mut proc = Process {
            child,
            conn: Arc::clone(&conn),
            reader: Some(reader),
            writer,
            stderr_task,
        };

        let outcome = self.serve(&mut proc).await;

        // Whatever happened, make sure the process is gone and the tasks are over.
        proc.finish(&self.config, &self.registry, &self.plugin_id)
            .await;
        outcome
    }

    async fn serve(&mut self, proc: &mut Process) -> Outcome {
        let conn = Arc::clone(&proc.conn);
        // ---- handshake ----
        let init_params = InitializeParams {
            api_version: ch_protocol::API_VERSION.to_owned(),
            core_version: self.config.core_version.clone(),
            plugin_dir: self.info.dir.to_string_lossy().into_owned(),
            locale: self.config.locale.clone(),
            log_level: self.config.log_level.clone(),
        };
        let Some((_, init_rx)) = conn.request(
            PendingKind::Initialize,
            "initialize",
            serde_json::to_value(&init_params).expect("serialise"),
            self.config.request_timeout("initialize"),
            None,
            &conn,
        ) else {
            return Outcome::Failed("could not write initialize".into());
        };
        let mut queued_starts: Vec<QueuedStart> = Vec::new();
        let init = {
            tokio::pin!(init_rx);
            loop {
                tokio::select! {
                    r = &mut init_rx => break r,
                    ended = proc.wait_ended() => return ended,
                    cmd = self.rx.recv() => match cmd {
                        None | Some(Command::Shutdown { .. }) => {
                            let reply = match cmd { Some(Command::Shutdown { reply }) => Some(reply), _ => None };
                            self.registry.set_plugin_state(&self.plugin_id, PluginState::ShuttingDown);
                            proc.stop_without_handshake(&self.config).await;
                            return Outcome::Shutdown(reply);
                        }
                        Some(Command::Restart { reply }) => {
                            proc.stop_without_handshake(&self.config).await;
                            let _ = reply.send(());
                            return Outcome::Restart;
                        }
                        Some(Command::StartAccount { account_id, spec, scope, reply }) => {
                            queued_starts.push((account_id, spec, scope, reply));
                        }
                        Some(Command::StopAccount { account_id, reply }) => {
                            self.registry.update_account(&self.plugin_id, &account_id, |r| {
                                r.info.wanted = false;
                            });
                            queued_starts.retain(|(id, _, _, _)| id != &account_id);
                            let _ = reply.send(Ok(()));
                        }
                        Some(Command::StopAccountForRemoval { account_id, queued, reply }) => {
                            let outcome = self.local_removal_stop(&account_id, &queued);
                            if outcome == RemovalStop::Confirmed {
                                queued_starts.retain(|(id, _, _, _)| id != &account_id);
                            }
                            let _ = reply.send(outcome);
                        }
                        #[cfg(target_os = "linux")]
                        Some(Command::ClearHistory(call)) => {
                            call.cancel.cancel();
                            let _ = call.reply.send(Err(self.not_running()));
                        },
                        #[cfg(target_os = "linux")]
                        Some(Command::ProfilePhotos(call))=>{call.cancel.cancel();let _=call.reply.send(Err(self.not_running()));},
                        #[cfg(target_os="linux")]
                        Some(Command::OwnProfile(call))=>{call.cancel.cancel();let _=call.reply.send(Err(self.not_running()));},
                        #[cfg(target_os="linux")]
                        Some(Command::PinnedOrder(call))=>{call.cancel.cancel();let _=call.reply.send(Err(self.not_running()));},
                        #[cfg(target_os="linux")]
                        Some(Command::FolderRules(call))=>{call.cancel.cancel();let _=call.reply.send(Err(self.not_running()));},
                    #[cfg(target_os="linux")]
                        Some(Command::SignOut(call))=>{call.cancel.cancel();let _=call.reply.send(Err(self.not_running()));},
                        #[cfg(target_os="linux")]
                        Some(Command::ChatLeave(call))=>{call.cancel.cancel();let _=call.reply.send(Err(self.not_running()));},
                        #[cfg(target_os="linux")]
                        Some(Command::Creation(call))=>{let _=call.reply.send(Err(self.not_running()));},
                        #[cfg(target_os="linux")]
                        Some(Command::Join(call))=>{let _=call.reply.send(Err(self.not_running()));},
                        #[cfg(target_os = "linux")]
                        Some(Command::Photo(call))=>{let _=call.reply.send(Err(self.not_running()));},
                        #[cfg(target_os="linux")]
                        Some(Command::SourceProducer {reply,..}) => {let _=reply.send(Err(self.not_running()));},
                        #[cfg(target_os="linux")]
                        Some(Command::ManagedFile {permit,reply,..}) => {
                            permit.split().1.no_wire();let _=reply.send(Err(self.not_running()));
                        },
                        Some(Command::Call { reply, .. }) => {
                            let _ = reply.send(Err(self.not_running()));
                        }
                    },
                    () = sweep_wait(&conn) => {
                        if let Some(reason) = self.sweep(&conn) {
                            return Outcome::Failed(reason);
                        }
                    }
                }
            }
        };
        let init: InitializeResult = match init {
            Ok(Ok(v)) => match serde_json::from_value(v) {
                Ok(r) => r,
                Err(e) => return Outcome::Failed(format!("initialize result is malformed: {e}")),
            },
            Ok(Err(e)) => {
                return Outcome::Failed(format!(
                    "initialize failed: {} {}",
                    e.code().as_str(),
                    e.message
                ));
            }
            Err(_) => return Outcome::Failed("initialize was not answered".into()),
        };
        if !ch_protocol::versions_compatible(&init.api_version, ch_protocol::API_VERSION) {
            for (_, _, _, reply) in queued_starts {
                let _ = reply.send(Err(HostError::PluginNotRunning {
                    plugin_id: self.plugin_id.clone(),
                    state: PluginState::Incompatible {
                        api_version: init.api_version.clone(),
                    },
                }));
            }
            proc.graceful_stop(&self.config).await;
            return Outcome::Incompatible(init.api_version);
        }
        conn.initialized.store(true, Ordering::Release);
        for k in init.capabilities.unknown_keys() {
            debug!(plugin = %self.plugin_id, key = k, "unknown capability key (newer minor?)");
        }
        let capabilities = Arc::new(init.capabilities);
        info!(plugin = %self.plugin_id, api = %init.api_version, version = ?init.plugin_version,
              capabilities = capabilities.0.len(), "initialized");
        self.registry.set_plugin_state(
            &self.plugin_id,
            PluginState::Running {
                api_version: init.api_version,
                plugin_version: init.plugin_version,
                capabilities,
            },
        );
        let healthy_since = Instant::now();

        // ---- resume accounts that were running before a crash, then the queued starts ----
        for (id, wanted, phase) in self.registry.accounts_of(&self.plugin_id) {
            if wanted
                && phase == AccountPhase::Stopped
                && let Some((spec, scope)) = self.registry.account_start(&self.plugin_id, &id)
            {
                info!(plugin = %self.plugin_id, account = %id, "resuming account");
                self.begin_account_start(&conn, &id, spec, scope, None).await;
            }
        }
        for (id, spec, scope, reply) in queued_starts {
            self.handle_start(&conn, id, spec, scope, reply).await;
        }

        // ---- serve ----
        let mut ping = tokio::time::interval(self.config.ping_interval);
        ping.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        ping.tick().await; // the first tick fires immediately; skip it
        let outcome = loop {
            tokio::select! {
                ended = proc.wait_ended() => break ended,
                _ = ping.tick() => {
                    if conn.request(PendingKind::Ping, "ping", Value::Object(Default::default()),
                                    self.config.request_timeout("ping"), None, &conn).is_none() {
                        break Outcome::Failed("cannot write to the plugin".into());
                    }
                }
                () = sweep_wait(&conn) => {
                    if let Some(reason) = self.sweep(&conn) {
                        break Outcome::Failed(reason);
                    }
                }
                cmd = self.rx.recv() => match cmd {
                    None | Some(Command::Shutdown { .. }) => {
                        let reply = match cmd { Some(Command::Shutdown { reply }) => Some(reply), _ => None };
                        self.registry.set_plugin_state(&self.plugin_id, PluginState::ShuttingDown);
                        proc.graceful_stop(&self.config).await;
                        break Outcome::Shutdown(reply);
                    }
                    Some(Command::Restart { reply }) => {
                        self.registry.set_plugin_state(&self.plugin_id, PluginState::ShuttingDown);
                        proc.graceful_stop(&self.config).await;
                        let _ = reply.send(());
                        break Outcome::Restart;
                    }
                    Some(Command::StartAccount { account_id, spec, scope, reply }) => {
                        self.handle_start(&conn, account_id, spec, scope, reply).await;
                    }
                    #[cfg(target_os = "linux")]
                    Some(Command::Photo(call))=>{photo::publish(self,&conn,*call);},
                    #[cfg(target_os="linux")]
                    Some(Command::Creation(call))=>{creation::publish(self,&conn,*call);},
                    #[cfg(target_os="linux")]
                    Some(Command::Join(call))=>{join::publish(self,&conn,*call);},
                    #[cfg(target_os="linux")]
                    Some(Command::ClearHistory(call))=>{clear_history::publish(self,&conn,*call);},
                    #[cfg(target_os="linux")]
                    Some(Command::ProfilePhotos(call))=>{profile_photos::publish(self,&conn,*call);},
                    #[cfg(target_os="linux")]
                    Some(Command::OwnProfile(call))=>{own_profile::publish(self,&conn,*call);},
                    #[cfg(target_os="linux")]
                    Some(Command::PinnedOrder(call))=>{pinned_order::publish(self,&conn,*call);},
                    #[cfg(target_os="linux")]
                    Some(Command::FolderRules(call))=>{folder_rules::publish(self,&conn,*call);},
                    #[cfg(target_os="linux")]
                    Some(Command::SignOut(call))=>{sign_out::publish(self,&conn,*call);},
                    #[cfg(target_os="linux")]
                    Some(Command::ChatLeave(call))=>{chat_leave::publish(self,&conn,*call);},
                    #[cfg(target_os="linux")]
                    Some(Command::SourceProducer {account,reply}) => {
                        let captured=(|| {
                            let origin=conn.origins.as_ref()?.freeze(&account)?;
                            let run=self.registry.running_account_token(&self.plugin_id,&account)?;
                            let state=self.registry.lock();
                            let PluginState::Running {capabilities,..}=&state.get(&self.plugin_id)?.state else {return None;};
                            super::NativeProducer::capture(&conn.producer,origin,run,capabilities)
                        })();
                        let _=reply.send(captured.ok_or_else(||HostError::code(ErrorCode::NotSupported,
                            "native source producer is unavailable")));
                    }
                    #[cfg(target_os="linux")]
                    Some(Command::ManagedFile {permit,cancel,request_id,reply}) => {
                        self.managed_file(&conn,*permit,cancel,request_id,reply);
                    }
                    Some(Command::StopAccount { account_id, reply }) => {
                        self.handle_stop(&conn, account_id, reply);
                    }
                    Some(Command::StopAccountForRemoval { account_id, queued, reply }) => {
                        self.handle_removal_stop(&conn, account_id, queued, reply);
                    }
                    Some(Command::Call { method, params, cancel, request_id, queued_silent_text, reply, sticker,
                        #[cfg(target_os="linux")] album,
                        #[cfg(target_os="linux")] receipt,
                        #[cfg(target_os="linux")] forward,
                        #[cfg(target_os="linux")] scheduled,
                        #[cfg(target_os="linux")] attention,
                        #[cfg(target_os="linux")] auto_download,
                        #[cfg(target_os="linux")] sign_out_work,
                        #[cfg(target_os="linux")] ordinary,
                        #[cfg(target_os = "linux")] input }) => {
                        // A queued call can outlive the account run that authorized it.
                        if cancel.as_ref().is_some_and(|token| token.is_cancelled()) {
                            let _ = reply.send(Err(HostError::code(ErrorCode::Cancelled, "request cancelled before dispatch")));
                            continue;
                        }
                        #[cfg(target_os="linux")]
                        if let Some(receipt) = &receipt
                            && !self.registry.plugin_state(&self.plugin_id)
                                .and_then(|state| state.capabilities().cloned())
                                .is_some_and(|caps| receipt.matches_run(&caps))
                        {
                            let _ = reply.send(Err(HostError::ShuttingDown));
                            continue;
                        }
                        // A queued command may cross a restart. Durable silent text
                        // requires the same literal capability as checked admission.
                        if method == "messages.send" && params.get("silent").is_some_and(|value| !value.is_null())
                            && !self.registry.plugin_state(&self.plugin_id)
                                .and_then(|state| state.capabilities().cloned())
                                .is_some_and(|caps| {
                                    if queued_silent_text {
                                        matches!(caps.get("send.silent"), Some(ch_protocol::Flag::Bool(true)))
                                    } else {
                                        caps.has("send.silent")
                                    }
                                })
                        {
                            let error = ErrorObject::not_supported("send.silent")
                                .with_data(|data| data.field = Some("silent".into()));
                            let _ = reply.send(Err(HostError::rpc(error)));
                            continue;
                        }
                        // Hold the switch through frame admission so enabling ghost
                        // linearizes with any queued activity operation.
                        let manual_read = matches!(method.as_str(), "mentions.read" | "reactions.read");
                        let ghost = (manual_read || matches!(method.as_str(), "read.send_receipt" | "typing.send"))
                            .then(|| self.registry.ghost.lock().unwrap_or_else(|e| e.into_inner()));
                        if ghost.as_ref().is_some_and(|mode| self.registry.suppresses_activity(
                            **mode, &self.plugin_id, params.get("account_id").and_then(Value::as_str))) {
                            #[cfg(target_os="linux")]
                            if let Some(receipt) = &receipt && !receipt.note_ghost_local() {
                                let _ = reply.send(Err(HostError::ShuttingDown));
                                continue;
                            }
                            let result = if manual_read {
                                Err(HostError::code(ErrorCode::NotSupported, "marking as read is disabled in ghost mode"))
                            } else {
                                Ok(serde_json::json!({}))
                            };
                            let _ = reply.send(result);
                            continue;
                        }
                        let timeout = self.config.request_timeout(&method);
                        let name: &'static str = ch_protocol::method(&method)
                            .map_or("x-vendor", |m| m.name);
                        // Vendor methods are not in the registry; keep the dynamic name alive.
                        let frame_method = method.clone();
                        let id = NEXT_REQUEST_ID.fetch_add(1, Ordering::Relaxed);
                        if let Some(cell) = request_id && cell.set(id).is_err() {
                            let _ = reply.send(Err(HostError::InvalidMethod(frame_method,"request id cell already used")));
                            continue;
                        }
                        let (tx, rx) = oneshot::channel();
                        let (done_tx, done_rx) = oneshot::channel::<()>();
                        match encode(&Request::new(id, &frame_method, &params)) {
                            Err(e) => { let _ = reply.send(Err(HostError::Json(e))); }
                            Ok(frame) => {
                                #[cfg(target_os="linux")]
                                let ordinary=ordinary.map(|lease|ordinary_send::Record::new(conn.clone(),id,name,&params,Instant::now()+timeout,cancel.as_ref(),ordinary_send::Owners {
                                    lease, sign_out_work: sign_out_work.clone(), album: album.clone(),
                                    receipt: receipt.map(|receipt|(receipt, self.registry.clone())),
                                    forward, scheduled,
                                    attention: attention.map(|attention| (attention, self.registry.clone())),
                                }));
                                #[cfg(target_os = "linux")]
                                let cancel_original = ordinary.clone();
                                #[cfg(target_os="linux")]
                                if let Some(record)=&ordinary {conn.ordinary_sends().insert(id,record.clone());}
                                #[cfg(target_os = "linux")]
                                let mut automatic_record = None;
                                #[cfg(target_os="linux")]
                                if ordinary.is_none() && let Some(work)=&sign_out_work {
                                    let mut calls=conn.original_calls();
                                    if calls.len()>=4096 {let _=reply.send(Err(HostError::code(ErrorCode::Unavailable,"original account work capacity")));continue;}
                                    if auto_download.is_some() && calls.values().filter(|record| record.is_automatic()).take(2).count() == 2 {
                                        let _=reply.send(Err(HostError::code(ErrorCode::Unavailable,"automatic media capacity")));continue;
                                    }
                                    let record = sign_out::OrdinaryCall::new(&conn,id,name,work.clone(),auto_download);
                                    if record.is_automatic() { automatic_record = Some(record.clone()); }
                                    calls.insert(id,record);
                                }
                                conn.pending().insert(id, Pending {
                                    owner: PendingOwner::default(),
                                    #[cfg(target_os="linux")]
                                    kind:ordinary.as_ref().map_or(PendingKind::Call,|record|PendingKind::OrdinarySend(record.clone())),
                                    #[cfg(not(target_os="linux"))]
                                    kind: PendingKind::Call,
                                    method: name,
                                    deadline: Instant::now() + timeout, timeout,
                                    reply: tx, _done: Some(done_tx),
                                });
                                #[cfg(target_os="linux")]
                                let owned_album = album.map(|album| {
                                    if !album.producer().same_connection(&conn.producer) || !album.can_publish() {
                                        return Err(HostError::ShuttingDown);
                                    }
                                    Ok(ordinary.as_ref().is_some_and(|record| record.queue(frame.clone())))
                                });
                                #[cfg(not(target_os="linux"))]
                                let owned_album: Option<Result<bool, HostError>> = None;
                                let queued = match owned_album.unwrap_or_else(|| if let Some(permit)=sticker {
                                    permit.publish(||conn.send_frame(frame))
                                } else {self.queue_call_retained(&conn, &frame_method, &params, frame,
                                    #[cfg(target_os = "linux")] input.as_ref(),
                                    #[cfg(target_os="linux")] ordinary.as_ref())}) {
                                    Ok(queued) => queued,
                                    Err(error) => {
                                        conn.pending().remove(&id);
                                        #[cfg(target_os="linux")]
                                        conn.ordinary_sends().remove(&id);
                                        #[cfg(target_os="linux")]
                                        conn.original_calls().remove(&id);
                                        let _ = reply.send(Err(error));
                                        continue;
                                    }
                                };
                                if !queued {
                                    conn.pending().remove(&id);
                                    #[cfg(target_os="linux")]
                                    conn.ordinary_sends().remove(&id);
                                    #[cfg(target_os="linux")]
                                    conn.original_calls().remove(&id);
                                    let _ = reply.send(Err(HostError::code(ErrorCode::Internal, "plugin is not reading stdin")));
                                    break Outcome::Failed("plugin is not reading stdin".into());
                                }
                                let c2 = Arc::clone(&conn);
                                tokio::spawn(async move {
                                    let cancelled = async {
                                        match cancel { Some(t) => t.cancelled().await, None => std::future::pending().await }
                                    };
                                    tokio::select! {
                                        _ = cancelled => {
                                            #[cfg(target_os = "linux")]
                                            if cancel_original.as_ref().is_some_and(|record| !record.can_request_cancel()) {
                                                return;
                                            }
                                            #[cfg(target_os = "linux")]
                                            if automatic_record.as_ref().is_some_and(|record| !record.was_published()) {
                                                return;
                                            }
                                            if c2.pending().contains_key(&id) { c2.send_cancel(id); }
                                        }
                                        _ = done_rx => {}
                                    }
                                });
                                tokio::spawn(async move {
                                    #[cfg(target_os="linux")]
                                    let _sign_out_work=sign_out_work;
                                    let r = match rx.await {
                                        Ok(Ok(v)) => Ok(v),
                                        Ok(Err(e)) => Err(HostError::rpc(e)),
                                        Err(_) => Err(HostError::code(ErrorCode::Internal, "plugin restarted")),
                                    };
                                    let _ = reply.send(r);
                                });
                            }
                        }
                    }
                },
            }
        };
        if let Outcome::Failed(_) = &outcome
            && healthy_since.elapsed() >= self.config.healthy_after
        {
            // It ran long enough to count as healthy: this failure starts a new series.
            self.failures = 0;
        }
        outcome
    }

    /// Expire overdue requests. Returns a reason when the process must be restarted.
    fn sweep(&self, conn: &Arc<Conn>) -> Option<String> {
        let now = Instant::now();
        #[cfg(target_os = "linux")]
        conn.expire_guarded_managed(now);
        let expired: Vec<(i64, Pending)> = {
            let mut g = conn.pending();
            let ids: Vec<i64> = g
                .iter()
                .filter(|(_, p)| {
                    #[cfg(target_os = "linux")]
                    if p.owner.managed.is_some() { return false; }
                    p.deadline <= now
                })
                .map(|(id, _)| *id)
                .collect();
            ids.into_iter()
                .filter_map(|id| {
                    // A leave response may reach the reader immediately after
                    // removal. Mark original retention while Pending still pins
                    // this exact record, so genuine late drain cannot fall into
                    // an unowned gap between removal and timeout dispatch.
                    #[cfg(target_os="linux")]
                    if let Some(Pending {kind:PendingKind::ChatLeave(record),..})=g.get(&id) {record.retain();}
                    g.remove(&id).map(|p| (id, p))
                })
                .collect()
        };
        let mut fatal = None;
        for (id, p) in expired {
            fail_lifecycle(conn, &self.registry, id, &p.kind);
            match p.kind {
                #[cfg(target_os="linux")]
                PendingKind::OrdinarySend(record)=>{
                    record.expire();
                    if record.can_request_cancel() { conn.send_cancel(id); }
                    let _=p.reply.send(Err(timeout_error(p.method)));
                },
                #[cfg(target_os="linux")]
                PendingKind::ProfilePhotos(record)=>{record.retain();conn.send_cancel(id);let _=p.reply.send(Err(timeout_error(p.method)));},
                #[cfg(target_os="linux")]
                PendingKind::OwnProfile(record)=>{record.retain();conn.send_cancel(id);let _=p.reply.send(Err(timeout_error(p.method)));},
                #[cfg(target_os="linux")]
                PendingKind::PinnedOrder(record)=>{record.retain();conn.send_cancel(id);let _=p.reply.send(Err(timeout_error(p.method)));},
                #[cfg(target_os="linux")]
                PendingKind::FolderRules(record)=>{record.retain();conn.send_cancel(id);let _=p.reply.send(Err(timeout_error(p.method)));},
            #[cfg(target_os="linux")]
                PendingKind::SignOut(record)|PendingKind::SignOutStop(record)=>{record.retain();conn.send_cancel(id);let _=p.reply.send(Err(timeout_error(p.method)));},
                #[cfg(target_os="linux")]
                PendingKind::ChatLeave(record)=>{record.cancel_if_active();let _=p.reply.send(Err(timeout_error(p.method)));},
                #[cfg(target_os="linux")]
                PendingKind::ClearHistory(record)=>{
                    record.retain();conn.send_cancel(id);
                    let _=p.reply.send(Err(timeout_error(p.method)));
                },
                #[cfg(target_os="linux")]
                PendingKind::Join(record)=>{
                    record.retain();conn.send_cancel(id);
                    let _=p.reply.send(Err(timeout_error(p.method)));
                },
                #[cfg(target_os="linux")]
                PendingKind::Creation(record)=>{
                    record.cancel();conn.send_cancel(id);
                    let _=p.reply.send(Err(timeout_error(p.method)));
                },
                #[cfg(target_os="linux")]
                PendingKind::Photo(record)=>{
                    record.cancel();conn.send_cancel(id);
                    // Authority ended with Pending; the SAME actual-work record
                    // remains bounded on the ORIGINAL connection for late drain.
                    let _=p.reply.send(Err(timeout_error(p.method)));
                },
                #[cfg(target_os="linux")]
                PendingKind::ManagedFile(completion) => {
                    conn.send_cancel(id);
                    completion.timeout();
                    // Keep the exact actual observer after the ordinary RPC
                    // deadline. No re-read/re-send or replacement producer.
                    if conn.late().len()<4 {conn.late().insert(id,LateManagedFile {completion,managed:None});}
                    let _=p.reply.send(Err(timeout_error(p.method)));
                }
                PendingKind::Ping => {
                    if conn.stalled.load(Ordering::Acquire) {
                        debug!(plugin = %self.plugin_id, "ping unanswered while the event queue is full; not counted");
                        continue;
                    }
                    let misses = conn.ping_misses.fetch_add(1, Ordering::AcqRel) + 1;
                    warn!(plugin = %self.plugin_id, misses, "ping missed");
                    if misses >= self.config.ping_misses {
                        fatal = Some(format!("hung: {misses} pings missed"));
                    }
                }
                PendingKind::Initialize => {
                    fatal = Some("initialize timed out".into());
                }
                PendingKind::Shutdown => {}
                PendingKind::AccountStart(acc, scope, _) => {
                    warn!(plugin = %self.plugin_id, account = %acc, "account.start timed out");
                    conn.send_cancel(id);
                    self.registry.update_start_metadata(&self.plugin_id, &acc, &scope, |r| {
                        r.info.phase = AccountPhase::Stopped;
                        r.info.wanted = false;
                        r.info.state = AccountState::Error;
                        r.info.detail = Some("account.start timed out".to_owned());
                    });
                    let _ = p.reply.send(Err(timeout_error(p.method)));
                }
                PendingKind::AccountStop(acc) | PendingKind::RemovalStop(acc) => {
                    warn!(plugin = %self.plugin_id, account = %acc, "account.stop timed out; marking stopped");
                    conn.send_cancel(id);
                    self.registry.update_pending(conn, &acc, &p.owner, |r| {
                        r.info.phase = AccountPhase::Stopped;
                        r.info.wanted = false;
                        r.info.state = AccountState::Disconnected;
                    });
                    let _ = p.reply.send(Err(timeout_error(p.method)));
                }
                PendingKind::Call => {
                    debug!(plugin = %self.plugin_id, id, method = p.method, "request timed out");
                    #[cfg(target_os = "linux")]
                    let cancellable = {
                        let record = conn.original_calls().get(&id).cloned();
                        record.is_none_or(|record| !record.is_automatic() || record.was_published())
                    };
                    #[cfg(not(target_os = "linux"))]
                    let cancellable = true;
                    if cancellable { conn.send_cancel(id); }
                    let _ = p.reply.send(Err(timeout_error(p.method)));
                }
            }
        }
        fatal
    }

    async fn handle_start(
        &self,
        conn: &Arc<Conn>,
        account_id: String,
        spec: AccountSpec,
        scope: StartScope,
        reply: oneshot::Sender<Result<(), HostError>>,
    ) {
        if !scope.live() { let _ = reply.send(Err(HostError::ShuttingDown)); return; }
        match self.registry.account_phase(&self.plugin_id, &account_id) {
            Some(AccountPhase::Starting) => {
                let _ = reply.send(Err(HostError::AccountAlreadyStarted(account_id)));
                return;
            }
            Some(AccountPhase::Running) => {
                // Fresh explicit start can replace a revoked future wish after
                // a definite refusal/rearm, without reviving saved requests.
                if self.registry.account_scope(&self.plugin_id, &account_id).is_some_and(|old| !old.live()) {
                    self.registry.set_start(&self.plugin_id, &account_id, spec, &scope);
                }
                let _ = reply.send(Err(HostError::AccountAlreadyStarted(account_id)));
                return;
            }
            Some(AccountPhase::Stopping) => {
                let _ = reply.send(Err(HostError::AccountBusy(account_id, "stopping")));
                return;
            }
            _ => {}
        }
        if let Err(e) = self.check_single_account(&account_id) {
            let _ = reply.send(Err(e));
            return;
        }
        self.begin_account_start(conn, &account_id, spec, scope, Some(reply))
            .await;
    }

    /// Build and send `account.start`; the reader applies the phase transition on the reply.
    async fn begin_account_start(
        &self,
        conn: &Arc<Conn>,
        account_id: &str,
        spec: AccountSpec,
        scope: StartScope,
        reply: Option<oneshot::Sender<Result<(), HostError>>>,
    ) {
        if !self.registry.set_start(&self.plugin_id, account_id, spec.clone(), &scope) {
            // Replay keeps its frozen observation and explains refusal locally;
            // it never falls back to a new by-ID capture.
            self.registry.refuse_unexposed_start(&self.plugin_id, account_id, &scope);
            if let Some(reply) = reply { let _ = reply.send(Err(HostError::ShuttingDown)); }
            return;
        }
        #[cfg(target_os="linux")]
        let original_bundle=self.secrets.original_runtime_bundle(&self.plugin_id,account_id).await;
        #[cfg(target_os="linux")]
        let (secret_result,runtime_secrets)=match original_bundle {
            Ok(Some(bundle))=>(Ok(bundle.values),Some(bundle.observed)),
            Ok(None)=>(self.secrets.get_all(&self.plugin_id,account_id).await,None),
            Err(error)=>(Err(error),None),
        };
        #[cfg(not(target_os="linux"))]
        let secret_result=self.secrets.get_all(&self.plugin_id,account_id).await;
        let secrets = match secret_result {
            Ok(s) => s,
            Err(e) => {
                error!(plugin = %self.plugin_id, account = %account_id, "secret store: {e}");
                self.registry
                    .update_start_metadata(&self.plugin_id, account_id, &scope, |r| {
                        r.info.wanted = false;
                        r.info.phase = AccountPhase::Stopped;
                        r.info.state = AccountState::Error;
                        r.info.detail = Some(format!("secret store: {e}"));
                    });
                if let Some(r) = reply {
                    let _ = r.send(Err(HostError::code(ErrorCode::Internal, e.to_string())));
                }
                return;
            }
        };
        let mut settings = spec.settings.clone();
        fill_defaults(
            self.info
                .manifest
                .as_ref()
                .and_then(|m| m.settings_schema.as_ref()),
            &mut settings,
        );
        let state_dir = self.config.state_dir(account_id);
        let cache_dir = self.config.cache_dir(account_id);
        if let Err(error) = self.prepare_account_directories(account_id, &scope, [&state_dir, &cache_dir]).await {
            warn!(plugin = %self.plugin_id, account = %account_id, "account directory preparation unavailable: {error}");
            self.registry.update_start(&self.plugin_id, account_id, &scope, false, |record| {
                record.spec = spec;
                // Preserve the start wish when Core closes while directory work
                // is waiting; shutdown must not persist this account disabled.
                record.info.wanted = true;
                record.info.phase = AccountPhase::Stopped;
                record.info.state = AccountState::Error;
                record.info.detail = Some("account directory preparation unavailable".into());
            });
            if let Some(reply) = reply { let _ = reply.send(Err(error)); }
            return;
        }
        if !self.registry.current_start(&self.plugin_id, account_id, &scope) {
            self.registry.refuse_unexposed_start(&self.plugin_id, account_id, &scope);
            if let Some(reply) = reply { let _ = reply.send(Err(HostError::ShuttingDown)); }
            return;
        }
        // The counted local mkdir work and mutation token have settled before
        // any account.start request or its asynchronous network wait.
        let mut params = AccountStartParams {
            account_id: account_id.to_owned(),
            settings,
            secrets,
            state_dir: state_dir.to_string_lossy().into_owned(),
            cache_dir: cache_dir.to_string_lossy().into_owned(),
            ghost: spec.ghost,
            auto_download: spec.auto_download.clone(),
        };
        if self.registry
            .update_start(&self.plugin_id, account_id, &scope, true, |r| {
                r.spec = spec;
                #[cfg(target_os="linux")] {r.runtime_secrets=runtime_secrets;}
                r.info.wanted = true;
                r.info.phase = AccountPhase::Starting;
                r.info.state = AccountState::Disconnected;
                // Authentication identity belongs to this actual native run.
                // A same-owner restart/replay must await its own status.me;
                // reserving a wish or rejecting a duplicate start does not.
                r.info.me = None;
                r.info.detail = None;
                r.info.reconnecting = false;
            }).is_none() {
            self.registry.refuse_unexposed_start(&self.plugin_id, account_id, &scope);
            if let Some(reply) = reply { let _ = reply.send(Err(HostError::ShuttingDown)); }
            return;
        }
        #[cfg(all(test, target_os = "linux"))]
        if let Some(directories) = &self.directories { directories.checkpoint_at("before_frame"); }
        if !self.registry.current_start(&self.plugin_id, account_id, &scope) {
            self.registry.refuse_unexposed_start(&self.plugin_id, account_id, &scope);
            if let Some(reply) = reply { let _ = reply.send(Err(HostError::ShuttingDown)); }
            return;
        }
        let ghost = self.registry.ghost.lock().unwrap_or_else(|e| e.into_inner());
        params.ghost = ghost.unwrap_or(params.ghost);
        let sent = conn.request(
            PendingKind::AccountStart(account_id.to_owned(), scope.clone(), params.ghost),
            "account.start",
            serde_json::to_value(&params).expect("serialise"),
            self.config.request_timeout("account.start"),
            None,
            conn,
        );
        drop(ghost);
        match sent {
            None => {
                self.registry
                    .update_start(&self.plugin_id, account_id, &scope, false, |r| {
                        r.info.phase = AccountPhase::Stopped;
                    });
                if let Some(r) = reply {
                    let _ = r.send(Err(HostError::code(
                        ErrorCode::Internal,
                        "cannot write to the plugin",
                    )));
                }
            }
            Some((_, rx)) => {
                if let Some(reply) = reply {
                    tokio::spawn(async move {
                        let r = match rx.await {
                            Ok(Ok(_)) => Ok(()),
                            Ok(Err(e)) => Err(HostError::rpc(e)),
                            Err(_) => Err(HostError::code(ErrorCode::Internal, "plugin restarted")),
                        };
                        let _ = reply.send(r);
                    });
                }
            }
        }
    }

    async fn prepare_account_directories(&self, account_id: &str, scope: &StartScope, paths: [&std::path::Path; 2]) -> Result<(), HostError> {
        #[cfg(not(target_os = "linux"))]
        let _ = (account_id, scope);
        #[cfg(target_os = "linux")]
        if let Some(directories) = &self.directories {
            for (path, error) in directories.prepare(&self.config, account_id, scope).await? {
                warn!(plugin = %self.plugin_id, "cannot create {}: {error}", path.display());
            }
            return Ok(());
        }
        // Public standalone hosts retain their existing unbound behavior.
        for path in paths {
            if let Err(error) = tokio::fs::create_dir_all(path).await {
                warn!(plugin = %self.plugin_id, "cannot create {}: {error}", path.display());
            }
        }
        Ok(())
    }

    fn local_removal_stop(&self, account: &str, queued: &super::removal::Command) -> RemovalStop {
        let Some(_reservation) = queued.admit() else { return RemovalStop::Refused; };
        if !matches!(self.registry.removal_decision(&self.plugin_id, account, None), Decision::Local) {
            return RemovalStop::Refused;
        }
        self.registry.forget_unexposed_wish(&self.plugin_id, account);
        RemovalStop::Confirmed
    }

    fn handle_removal_stop(&self, conn: &Arc<Conn>, account: String, queued: super::removal::Command,
        reply: oneshot::Sender<RemovalStop>) {
        let Some(reservation) = queued.admit() else { let _ = reply.send(RemovalStop::Refused); return; };
        match self.registry.removal_decision(&self.plugin_id, &account, Some(&conn.identity)) {
            Decision::Local => {
                self.registry.forget_unexposed_wish(&self.plugin_id, &account);
                let _ = reply.send(RemovalStop::Confirmed); return;
            }
            Decision::Refuse => { let _ = reply.send(RemovalStop::Refused); return; }
            Decision::Dispatch => {}
        }
        self.registry.update_account(&self.plugin_id, &account, |record| {
            record.info.wanted = false;
            record.info.phase = AccountPhase::Stopping;
        });
        let sent = conn.request(PendingKind::RemovalStop(account.clone()), "account.stop",
            serde_json::json!({"account_id":account}), self.config.request_timeout("account.stop"),
            None, conn);
        drop(reservation); // Actual request owns its reply independently of the caller.
        let Some((id, response)) = sent else { let _ = reply.send(RemovalStop::Refused); return; };
        let request = LifecycleRequest::new(&conn.identity, id);
        let registry = self.registry.clone(); let plugin = self.plugin_id.clone();
        tokio::spawn(async move {
            let positive = match response.await {
                Ok(Ok(value)) => value.is_object(),
                Ok(Err(error)) => error.code() == ErrorCode::UnknownAccount,
                Err(_) => {
                    registry.finish_lifecycle(&plugin, &account, &request, false);
                    false
                }
            };
            let outcome = if positive && matches!(registry.removal_decision(&plugin, &account, None), Decision::Local) {
                RemovalStop::Confirmed
            } else { RemovalStop::Refused };
            let _ = reply.send(outcome);
        });
    }

    fn handle_stop(
        &self,
        conn: &Arc<Conn>,
        account_id: String,
        reply: oneshot::Sender<Result<(), HostError>>,
    ) {
        match self.registry.account_phase(&self.plugin_id, &account_id) {
            None => {
                let _ = reply.send(Err(HostError::UnknownAccount(account_id)));
                return;
            }
            Some(AccountPhase::Stopped) => {
                self.registry
                    .update_account(&self.plugin_id, &account_id, |r| {
                        r.info.wanted = false;
                    });
                let _ = reply.send(Ok(()));
                return;
            }
            Some(AccountPhase::Stopping) => {
                let _ = reply.send(Err(HostError::AccountBusy(account_id, "stopping")));
                return;
            }
            Some(AccountPhase::Starting) if !self.registry.can_stop_accepted_start(&self.plugin_id, &account_id, &conn.identity) => {
                let _ = reply.send(Err(HostError::AccountBusy(account_id, "starting")));
                return;
            }
            Some(AccountPhase::Starting | AccountPhase::Running) => {}
        }
        self.registry
            .update_account(&self.plugin_id, &account_id, |r| {
                r.info.wanted = false;
                r.info.phase = AccountPhase::Stopping;
            });
        let params = serde_json::json!({ "account_id": account_id });
        match conn.request(
            PendingKind::AccountStop(account_id.clone()),
            "account.stop",
            params,
            self.config.request_timeout("account.stop"),
            None,
            conn,
        ) {
            None => {
                self.registry
                    .update_account(&self.plugin_id, &account_id, |r| {
                        r.info.phase = AccountPhase::Stopped;
                        r.info.state = AccountState::Disconnected;
                    });
                let _ = reply.send(Ok(()));
            }
            Some((_, rx)) => {
                tokio::spawn(async move {
                    // `UNKNOWN_ACCOUNT` means "already stopped" (§4.2); the reader has marked
                    // the account stopped either way.
                    let r = match rx.await {
                        Ok(Ok(_)) => Ok(()),
                        Ok(Err(e)) if e.code() == ErrorCode::UnknownAccount => Ok(()),
                        Ok(Err(e)) => Err(HostError::rpc(e)),
                        Err(_) => Ok(()),
                    };
                    let _ = reply.send(r);
                });
            }
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
#[path = "start_tests.rs"]
mod start_tests;

fn fail_lifecycle(conn: &Conn, registry: &Registry, id: i64, kind: &PendingKind) {
    let account = match kind {
        PendingKind::AccountStart(account, _, _) | PendingKind::AccountStop(account) | PendingKind::RemovalStop(account) => account,
        #[cfg(target_os="linux")] PendingKind::SignOutStop(record)=>record.account(),
        _ => return,
    };
    registry.finish_lifecycle(&conn.plugin_id, account, &LifecycleRequest::new(&conn.identity, id), false);
}

fn timeout_error(method: &str) -> ErrorObject {
    ErrorObject::new(ErrorCode::Timeout, format!("{method} timed out"))
}

/// Sleep until the earliest pending deadline (or forever when nothing is pending).
async fn sweep_wait(conn: &Arc<Conn>) {
    let next = conn.pending().values().map(|p| p.deadline).min();
    match next {
        Some(t) => tokio::time::sleep_until(tokio::time::Instant::from_std(t)).await,
        None => std::future::pending().await,
    }
}

// ---------------------------------------------------------------------------------------
// The child process and its tasks
// ---------------------------------------------------------------------------------------

struct Process {
    child: Child,
    conn: Arc<Conn>,
    /// `None` once it has been joined (a `JoinHandle` must not be polled again).
    reader: Option<JoinHandle<Result<(), FrameError>>>,
    writer: JoinHandle<Option<std::io::Error>>,
    stderr_task: JoinHandle<()>,
}

impl Process {
    /// Resolves when the process exits or the reader ends (EOF or framing error).
    async fn wait_ended(&mut self) -> Outcome {
        tokio::select! {
            status = self.child.wait() => {
                match status {
                    Ok(s) => Outcome::Failed(format!("exited unexpectedly ({s})")),
                    Err(e) => Outcome::Failed(format!("wait: {e}")),
                }
            }
            r = join_opt(&mut self.reader) => {
                self.reader = None;
                match r {
                    Ok(Ok(())) => {
                        // EOF on stdout: the process is gone or closed its end.
                        let status = tokio::time::timeout(Duration::from_secs(2), self.child.wait()).await;
                        match status {
                            Ok(Ok(s)) => Outcome::Failed(format!("exited unexpectedly ({s})")),
                            _ => Outcome::Failed("closed stdout".into()),
                        }
                    }
                    Ok(Err(e)) => Outcome::Failed(format!("protocol error: {e}")),
                    Err(e) => Outcome::Failed(format!("reader task: {e}")),
                }
            }
        }
    }

    /// §4.5: `shutdown` → wait for the reply (grace) → close stdin → wait → SIGTERM → wait →
    /// SIGKILL. Never closes stdin before the reply or the grace expiry.
    async fn graceful_stop(&mut self, config: &HostConfig) {
        let grace = config
            .scale(Duration::from_secs(ch_protocol::SHUTDOWN_GRACE_SECONDS))
            .max(config.shutdown_grace);
        if self.conn.initialized.load(Ordering::Acquire)
            && let Some((_, rx)) = self.conn.request(
                PendingKind::Shutdown,
                "shutdown",
                Value::Object(Default::default()),
                grace,
                None,
                &self.conn,
            )
        {
            match tokio::time::timeout(grace, rx).await {
                Ok(Ok(Ok(_))) => debug!(plugin = %self.conn.plugin_id, "shutdown acknowledged"),
                Ok(Ok(Err(e))) => {
                    warn!(plugin = %self.conn.plugin_id, "shutdown answered with error {}", e.code().as_str())
                }
                Ok(Err(_)) => {
                    debug!(plugin = %self.conn.plugin_id, "process ended before answering shutdown")
                }
                Err(_) => {
                    warn!(plugin = %self.conn.plugin_id, "shutdown not answered within {grace:?}")
                }
            }
        }
        self.stop_without_handshake(config).await;
    }

    /// Close stdin, wait for exit, escalate to SIGTERM then SIGKILL.
    async fn stop_without_handshake(&mut self, config: &HostConfig) {
        let _ = self.conn.writer.try_send(Out::Close);
        let exit_grace = config.exit_grace;
        if tokio::time::timeout(exit_grace, self.child.wait())
            .await
            .is_ok()
        {
            return;
        }
        if let Some(pid) = self.child.id() {
            warn!(plugin = %self.conn.plugin_id, pid, "did not exit after stdin closed; SIGTERM");
            // SAFETY: plain kill(2) on a pid we own; no memory is involved.
            #[cfg(unix)]
            unsafe {
                libc::kill(pid as libc::pid_t, libc::SIGTERM);
            }
        }
        if tokio::time::timeout(exit_grace, self.child.wait())
            .await
            .is_ok()
        {
            return;
        }
        warn!(plugin = %self.conn.plugin_id, "did not exit after SIGTERM; SIGKILL");
        let _ = self.child.start_kill();
        let _ = self.child.wait().await;
    }

    /// Tear everything down after the loop decided the process lifetime is over.
    async fn finish(mut self, config: &HostConfig, registry: &Registry, plugin_id: &str) {
        if self.child.try_wait().ok().flatten().is_none() {
            self.stop_without_handshake(config).await;
        }
        self.conn.fail_all(registry, "plugin restarted");
        #[cfg(target_os="linux")]
        if self.child.try_wait().ok().flatten().is_some() {
            let creations:Vec<_>=self.conn.creations().values().cloned().collect();
            for record in creations {record.process_exited();}
            let records:Vec<_>=self.conn.photos().values().cloned().collect();
            for record in records {
                record.closed(ErrorObject::new(ErrorCode::Internal,"original native process drained"));
            }
        }
        // The reader ends on EOF once the process is dead; give it a moment, then abort.
        if let Some(mut reader) = self.reader.take()
            && tokio::time::timeout(Duration::from_secs(2), &mut reader).await.is_err()
        {
            reader.abort();
            let _=reader.await;
        }
        let _ = self.conn.writer.try_send(Out::Close);
        self.writer.abort();
        let _=(&mut self.writer).await;
        if tokio::time::timeout(Duration::from_secs(2), &mut self.stderr_task)
            .await
            .is_err()
        {
            self.stderr_task.abort();
            let _=(&mut self.stderr_task).await;
        }
        #[cfg(target_os="linux")]
        if self.child.try_wait().ok().flatten().is_some() {
            self.conn.ordinary_sends().clear();
            self.conn.original_calls().clear();
            let leaves:Vec<_>=self.conn.leaves().values().cloned().collect();
            for record in leaves {record.process_exited();}
            let rules:Vec<_>=self.conn.folder_rule_jobs().values().cloned().collect();
            for record in rules {record.process_exited();}
            let sign_out:Vec<_>=self.conn.sign_out_jobs().values().cloned().collect();
            for record in sign_out {record.process_exited();}
            let pinned:Vec<_>=self.conn.pinned_orders().values().cloned().collect();
            for record in pinned {record.process_exited();}
            let own:Vec<_>=self.conn.own_profiles().values().cloned().collect();
            for record in own {record.process_exited();}
            let photos:Vec<_>=self.conn.profile_photos().values().cloned().collect();
            for record in photos {record.process_exited();}
            let clears:Vec<_>=self.conn.clears().values().cloned().collect();
            for record in clears {record.process_exited();}
            let records:Vec<_>=self.conn.joins().values().cloned().collect();
            for record in records {record.process_exited();}
        }
        debug!(plugin = %plugin_id, "process finished");
    }
}

/// Await an optional `JoinHandle` without consuming it; pending forever when `None`.
async fn join_opt<T>(h: &mut Option<JoinHandle<T>>) -> Result<T, tokio::task::JoinError> {
    match h {
        Some(h) => h.await,
        None => std::future::pending().await,
    }
}

async fn writer_loop<W:tokio::io::AsyncWrite+Unpin>(mut stdin: W, mut rx: mpsc::Receiver<Out>) -> Option<std::io::Error> {
    while let Some(out) = rx.recv().await {
        let (frame,actual,written)=match out {
            Out::Close=>break,
            Out::Frame(frame)=>(frame,None::<Arc<dyn Send+Sync>>,0),
            #[cfg(target_os="linux")]
            Out::TrackedFrame(frame,actual)=>(frame,Some(actual),0),
            #[cfg(target_os="linux")]
            Out::OwnedFrame(frame,actual,publication)=>{
                let first=std::future::poll_fn(|cx| {
                    use std::task::Poll;
                    let _publication=publication.publication_gate().map(|gate|
                        gate.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
                    let mut write = || {
                        if !publication.admit() {return Poll::Ready(Ok(None));}
                        match std::pin::Pin::new(&mut stdin).poll_write(cx,&frame) {
                            Poll::Ready(Ok(0))=>Poll::Ready(Err(std::io::Error::from(std::io::ErrorKind::WriteZero))),
                            Poll::Ready(Ok(n))=>{
                                publication.published();
                                Poll::Ready(Ok(Some(n)))
                            },
                            Poll::Ready(Err(error))=>Poll::Ready(Err(error)),
                            Poll::Pending=>Poll::Pending,
                        }
                    };
                    if let Some((receipt, registry)) = publication.read_receipt() {
                        let ghost = registry.ghost.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                        if !registry.suppresses_activity(*ghost, receipt.plugin(), Some(receipt.account()))
                            && let Some(result) = receipt.with_frontier(write)
                        {
                            return result;
                        }
                        publication.refuse_publication();
                        return Poll::Ready(Ok(None));
                    }
                    if let Some((frame, registry)) = publication.unread_attention() {
                        let ghost = registry.ghost.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                        if (!frame.is_mark() || !registry.suppresses_activity(*ghost, frame.plugin(), Some(frame.account())))
                            && let Some(result) = frame.with_current(write)
                        {
                            return result;
                        }
                        publication.refuse_publication();
                        return Poll::Ready(Ok(None));
                    }
                    if let Some((frame, registry)) = publication.auto_download() {
                        let _ghost = registry.ghost.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                        let _accounts = registry.lock();
                        return frame.with_current(write).unwrap_or_else(|| {
                            publication.refuse_publication();
                            Poll::Ready(Ok(None))
                        });
                    }
                    if let Some(album) = publication.scheduled_album_publication() {
                        return album.with_scheduled_current(write).unwrap_or_else(|| {
                            publication.refuse_publication();
                            Poll::Ready(Ok(None))
                        });
                    }
                    if let Some(scheduled) = publication.scheduled_publication() {
                        return scheduled.with_current(write).unwrap_or_else(|| {
                            publication.refuse_publication();
                            Poll::Ready(Ok(None))
                        });
                    }
                    if let Some(scheduled) = publication.scheduled_file_publication() {
                        return scheduled.with_current(write).unwrap_or_else(|| {
                            publication.refuse_publication();
                            Poll::Ready(Ok(None))
                        });
                    }
                    if let Some(forward) = publication.forward_publication() {
                        return forward.with_current(write).unwrap_or_else(|| {
                            publication.refuse_publication();
                            Poll::Ready(Ok(None))
                        });
                    }
                    write()
                }).await;
                let written=match first {Ok(Some(n))=>n,Ok(None)=>continue,Err(error)=>return Some(error)};
                (frame,Some(actual),written)
            },
        };
        if let Err(error)=stdin.write_all(&frame[written..]).await {return Some(error);}
        if let Err(error)=stdin.flush().await {return Some(error);}
        drop(frame);
        drop(actual);
    }
    drop(stdin);
    None
}

async fn stderr_loop(
    plugin_id: String,
    stderr: tokio::process::ChildStderr,
    log_path: Option<std::path::PathBuf>,
    per_sec: u32,
) {
    let mut file = match &log_path {
        Some(p) => {
            if let Some(dir) = p.parent() {
                let _ = tokio::fs::create_dir_all(dir).await;
            }
            tokio::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(p)
                .await
                .ok()
        }
        None => None,
    };
    let mut lines = BufReader::new(stderr).lines();
    let mut window = Instant::now();
    let mut in_window: u32 = 0;
    let mut dropped: u64 = 0;
    while let Ok(Some(line)) = lines.next_line().await {
        if let Some(f) = file.as_mut() {
            let mut bytes = line.clone().into_bytes();
            bytes.push(b'\n');
            if f.write_all(&bytes).await.is_err() {
                file = None;
            }
        }
        if window.elapsed() >= Duration::from_secs(1) {
            if dropped > 0 {
                warn!(target: "ch_core::host::plugin_stderr", plugin = %plugin_id, "{dropped} stderr lines not shown (rate limit)");
            }
            window = Instant::now();
            in_window = 0;
            dropped = 0;
        }
        if in_window < per_sec {
            in_window += 1;
            info!(target: "ch_core::host::plugin_stderr", plugin = %plugin_id, "{line}");
        } else {
            dropped += 1;
        }
    }
    if dropped > 0 {
        warn!(target: "ch_core::host::plugin_stderr", plugin = %plugin_id, "{dropped} stderr lines not shown (rate limit)");
    }
}

// ---------------------------------------------------------------------------------------
// Reader: stdout → pending replies, plugin requests, events
// ---------------------------------------------------------------------------------------

async fn reader_loop<R: tokio::io::AsyncRead + Unpin>(
    conn: Arc<Conn>,
    stdout: R,
    registry: Arc<Registry>,
    secrets: Arc<dyn SecretStore>,
    deliver: mpsc::Sender<Delivery>,
) -> Result<(), FrameError> {
    let mut reader = FrameReader::new(stdout);
    let pid = conn.plugin_id.clone();
    while let Some(frame) = reader.next_checked(|raw| {
        #[cfg(target_os="linux")]
        if photo_raw::initialize_upload(raw,|id|matches!(conn.pending().get(&id).map(|p|&p.kind),Some(PendingKind::Initialize))) {
            conn.photo_support_raw.store(true,Ordering::Release);
        }
        #[cfg(target_os="linux")]
        {
            creation::observe_initialize(&conn,raw);
            join::observe_initialize(&conn,raw);
            clear_history::observe_initialize(&conn,raw);
            profile_photos::observe_initialize(&conn,raw);
            own_profile::observe_initialize(&conn,raw);
            pinned_order::observe_initialize(&conn,raw);
            folder_rules::observe_initialize(&conn,raw);
            sign_out::observe_initialize(&conn,raw);
            if sign_out::observe_incoming(&conn,&registry,&secrets,raw) {return Some(Frame::Invalid {id:None,reason:"original group frame handled".into()});}
            chat_leave::observe_initialize(&conn,raw);
            let managed_collision=profile_photos::observe_managed_collisions(&conn,raw);
            let left=chat_leave::observe_response(&conn,raw);
            let pinned_order=pinned_order::observe_response(&conn,raw);
            let pinned_legacy=pinned_order::observe_legacy_response(&conn,raw);
            let signed_out=sign_out::observe_response(&conn,raw);
            let sign_out_legacy=sign_out::observe_legacy_response(&conn,raw);
            sign_out::observe_generic_response(&conn,raw);
            let folder_rules=folder_rules::observe_response(&conn,raw);
            let folder_rules_legacy=folder_rules::observe_legacy_response(&conn,raw);
            let own_profile=own_profile::observe_response(&conn,raw);
            let profile_photo=profile_photos::observe_response(&conn,raw);
            let ordinary=ordinary_send::observe_response(&conn,raw);
            let cleared=clear_history::observe_response(&conn,raw);
            let joined=join::observe_response(&conn,raw);
            let created=creation::observe_response(&conn,raw);
            let photo=photo_raw::check(raw,|id|conn.photo_phase(id));
            let mut photo_collision=false;
            if let Some(fields)=photo_raw::members(raw) && !clear_history::independent_request(raw,&fields) {
                let ids:std::collections::BTreeSet<_>=fields.iter().filter(|(key,_)|key=="id").filter_map(|(_,value)|photo_raw::id_candidate(value)).collect();
                for id in ids {
                    let record={conn.photos().get(&id).cloned()};
                    if let Some(record)=record {
                        let raw_ids:Vec<_>=fields.iter().filter(|(key,_)|key=="id").collect();
                        let exact=raw_ids.len()==1 && serde_json::from_slice::<i64>(raw_ids[0].1).ok()==Some(id);
                        if !exact || photo_raw::check(raw,|candidate|(candidate==id).then(||record.phase())).is_some() {
                            conn.pending().remove(&id);record.cancel();conn.send_cancel(id);photo_collision=true;
                        }
                    }
                }
            }
            if signed_out || sign_out_legacy || left || managed_collision || folder_rules || folder_rules_legacy || pinned_order || pinned_legacy || own_profile || profile_photo || joined || created || cleared || ordinary || photo_collision {
                if let Some(Frame::Invalid {id:Some(RequestId::Number(id)),..})=photo {
                    conn.pending().remove(&id);
                    if let Some(record)=conn.photos().get(&id).cloned() {record.cancel();conn.send_cancel(id);}
                }
                return Some(Frame::Invalid {id:None,reason:"original group frame handled".into()});
            }
        }
        photo_raw::check(raw,|id|conn.photo_phase(id))
    }).await? {
        match frame {
            Frame::Invalid { id, reason } => {
                if reason=="original group frame handled" {continue;}
                #[cfg(target_os="linux")]
                if reason=="invalid original photo response frame"
                    && let Some(RequestId::Number(n))=&id {
                    // Pending is source authority; the original work record is
                    // resource ownership. Reject live AND late invalid responses
                    // without calling complete with a locally generated error.
                    let pending={conn.pending().remove(n)};
                    drop(pending);
                    let record={conn.photos().get(n).cloned()};
                    if let Some(record)=record {
                        record.cancel();conn.send_cancel(*n);continue;
                    }
                }
                warn!(plugin = %pid, "invalid frame: {reason}");
                conn.reject_frame(id, reason);
            }
            Frame::Envelope(Envelope::Success(s)) => {
                #[cfg(target_os="linux")]
                let s={let mut s=s;chat_leave::strip_metadata(&mut s.result);clear_history::strip_metadata(&mut s.result);own_profile::strip_metadata(&mut s.result);s};
                let id = s.id.clone();
                resolve(&conn, &registry, id, Ok(s.result));
            }
            Frame::Envelope(Envelope::Error(e)) => match e.id {
                Some(id) => resolve(&conn, &registry, id, Err(e.error)),
                None => {
                    warn!(plugin = %pid, "error response without id: {} {}", e.error.code().as_str(), e.error.message)
                }
            },
            Frame::Envelope(Envelope::Notification(n)) => {
                #[cfg(target_os="linux")]
                let n = {
                    let mut n = n;
                    if let Some(params) = n.params.as_mut() {
                        chat_leave::strip_metadata(params);clear_history::strip_metadata(params);own_profile::strip_metadata(params);
                    }
                    n
                };
                handle_incoming(
                    &conn, &registry, &secrets, &deliver, None, &n.method, n.params,
                )
                .await;
            }
            Frame::Envelope(Envelope::Request(r)) => {
                #[cfg(target_os="linux")]
                let r = {
                    let mut r = r;
                    if let Some(params) = r.params.as_mut() {
                        chat_leave::strip_metadata(params);clear_history::strip_metadata(params);own_profile::strip_metadata(params);
                    }
                    r
                };
                handle_incoming(
                    &conn,
                    &registry,
                    &secrets,
                    &deliver,
                    Some(r.id),
                    &r.method,
                    r.params,
                )
                .await;
            }
        }
    }
    Ok(())
}

/// A response from the plugin: hand it to the waiting caller and apply lifecycle transitions
/// in stream order.
fn resolve(
    conn: &Arc<Conn>,
    registry: &Registry,
    id: RequestId,
    result: Result<Value, ErrorObject>,
) {
    let RequestId::Number(n) = id else {
        debug!(plugin = %conn.plugin_id, %id, "response with a string id (we never send those)");
        return;
    };
    #[cfg(target_os = "linux")]
    let pending = {
        let Some((original, late)) = conn.with_response_owner(n, |pending, late| {
            // The original raw observer is the only claimant for these
            // guarded results. A record may have been installed after raw inspection.
            if matches!(pending.get(&n).map(|p| &p.kind),
                Some(PendingKind::OrdinarySend(record)) if record.requires_raw_reply())
            {
                return None;
            }
            let original = pending.remove(&n);
            let late = if original.is_none() { late.remove(&n) } else { None };
            Some((original, late))
        }).flatten() else { return; };
        if let Some(late) = late {
            late.completion.observe(result);
            return;
        }
        original
    };
    #[cfg(not(target_os = "linux"))]
    let pending = conn.pending().remove(&n);
    let Some(p) = pending else {
        #[cfg(target_os="linux")]
        {
            let record={conn.photos().get(&n).cloned()};
            if let Some(record)=record {record.complete(result);return;}
        }
        trace!(plugin = %conn.plugin_id, id = n, "late response for a finished request");
        return;
    };
    trace!(plugin = %conn.plugin_id, id = n, method = p.method, ok = result.is_ok(), "response");
    match &p.kind {
        PendingKind::Shutdown if result.as_ref().is_ok_and(Value::is_object) => registry.shutdown_confirmed(&conn.plugin_id, &conn.identity),
        PendingKind::AccountStart(account, _, _) => registry.finish_lifecycle(&conn.plugin_id, account,
            &LifecycleRequest::new(&conn.identity, n), result.as_ref().is_ok_and(Value::is_object)),
        PendingKind::AccountStop(account) | PendingKind::RemovalStop(account) => registry.finish_lifecycle(&conn.plugin_id, account,
            &LifecycleRequest::new(&conn.identity, n), result.as_ref().is_ok_and(Value::is_object)
                || result.as_ref().is_err_and(|error| error.code() == ErrorCode::UnknownAccount)),
        _ => {}
    }
    #[cfg(target_os = "linux")]
    if let (Some(origins), PendingKind::AccountStop(account) | PendingKind::RemovalStop(account)) = (&conn.origins, &p.kind)
        && (result.as_ref().is_ok_and(Value::is_object)
            || result.as_ref().is_err_and(|error| error.code() == ErrorCode::UnknownAccount)) {
        origins.stop_confirmed(account, &LifecycleRequest::new(&conn.identity, n));
    }
    match &p.kind {
        PendingKind::Ping => {
            conn.ping_misses.store(0, Ordering::Release);
        }
        PendingKind::AccountStart(acc, scope, started_ghost) => {
            let ok = result.is_ok();
            debug!(plugin = %conn.plugin_id, account = %acc, ok, "account.start answered");
            registry.update_start_metadata(&conn.plugin_id, acc, scope, |r| {
                if ok {
                    r.info.phase = AccountPhase::Running;
                } else {
                    r.info.phase = AccountPhase::Stopped;
                    r.info.wanted = false;
                    r.info.state = AccountState::Error;
                    r.info.detail = result.as_ref().err().map(|e| e.message.clone());
                }
            });
            // A global change can overlap the original account.start frame.
            // Refresh that account when its successful start actually settles.
            let ghost = registry.ghost.lock().unwrap_or_else(|e| e.into_inner());
            if ok && let Some(enabled) = *ghost && enabled != *started_ghost
                && registry.plugin_state(&conn.plugin_id).and_then(|state| state.capabilities().cloned())
                    .is_some_and(|caps| caps.has("ghost_mode"))
                && registry.running_account_token(&conn.plugin_id, acc).is_some()
            {
                let run = registry.running_account_token(&conn.plugin_id, acc);
                let queue = registry.lock().get(&conn.plugin_id).and_then(|entry| entry.cmd.clone());
                if let (Some(run), Some(queue)) = (run, queue) {
                    #[cfg(target_os="linux")]
                    let work = registry.sign_out_lanes.admit(&conn.plugin_id, acc).ok();
                    #[cfg(target_os="linux")]
                    let can_queue = work.is_some();
                    #[cfg(not(target_os="linux"))]
                    let can_queue = true;
                    if can_queue {
                        let (reply, _) = oneshot::channel();
                        let _ = queue.try_send(Command::Call {
                            method: "ghost.apply".into(),
                            params: serde_json::json!({"account_id": acc, "enabled": enabled}),
                            cancel: Some(run), request_id: None, queued_silent_text: false, reply, sticker: None,
                            #[cfg(target_os="linux")] sign_out_work: work,
                            #[cfg(target_os="linux")] ordinary: None,
                            #[cfg(target_os="linux")] album: None,
                            #[cfg(target_os="linux")] receipt: None,
                            #[cfg(target_os="linux")] forward: None,
                            #[cfg(target_os="linux")] scheduled: None,
                            #[cfg(target_os="linux")] attention: None,
                            #[cfg(target_os="linux")] auto_download: None,
                            #[cfg(target_os="linux")] input: None,
                        });
                    }
                }
            }
        }
        PendingKind::AccountStop(acc) | PendingKind::RemovalStop(acc) => {
            registry.update_pending(conn, acc, &p.owner, |r| {
                r.info.phase = AccountPhase::Stopped;
                r.info.wanted = false;
                r.info.state = AccountState::Disconnected;
                r.info.reconnecting = false;
            });
        }
        _ => {}
    }
    #[cfg(target_os="linux")]
    match p.kind {
        PendingKind::ManagedFile(completion)=>completion.observe(result.clone()),
        PendingKind::Photo(record)=>record.complete(result.clone()),
        PendingKind::Creation(record)=>record.cancel(),
        PendingKind::Join(record)=>record.retain(),
        PendingKind::ClearHistory(record)=>record.retain(),
        PendingKind::ProfilePhotos(record)=>record.retain(),
        PendingKind::OwnProfile(record)=>record.retain(),
        #[cfg(target_os="linux")]
        PendingKind::PinnedOrder(record)=>record.retain(),
        PendingKind::FolderRules(record)=>record.retain(),
            #[cfg(target_os="linux")]
        PendingKind::SignOut(record)|PendingKind::SignOutStop(record)=>record.retain(),
        PendingKind::ChatLeave(record)=>record.retain(),
        _=>{},
    }
    let _ = p.reply.send(result);
}

async fn handle_incoming(
    conn: &Arc<Conn>,
    registry: &Arc<Registry>,
    secrets: &Arc<dyn SecretStore>,
    deliver: &mpsc::Sender<Delivery>,
    id: Option<RequestId>,
    method: &str,
    params: Option<Value>,
) {
    let pid = &conn.plugin_id;
    let params = params.unwrap_or_else(|| Value::Object(Default::default()));
    #[cfg(target_os="linux")]
    let actual=if method==CANCEL_METHOD {None} else {
        match registry.sign_out_lanes.admit(pid,params.get("account_id").and_then(Value::as_str).unwrap_or("")) {
            Ok(actual)=>Some(actual),Err(_)=>{conn.respond(id,Err(ErrorObject::new(ErrorCode::Unavailable,"account work is retiring")));return;}
        }
    };
    #[cfg(target_os="linux")]
    let respond=|id,result| {if let Some(actual)=&actual {conn.respond_owned(id,result,actual.clone());}else{conn.respond(id,result);}};
    #[cfg(not(target_os="linux"))]
    let respond=|id,result|conn.respond(id,result);

    if !params.is_object() {
        respond(
            id,
            Err(ErrorObject::new(
                ErrorCode::InvalidParams,
                "params must be an object",
            )),
        );
        return;
    }
    if method == CANCEL_METHOD {
        // The only plugin→core work that could be cancelled is an acked event already queued;
        // it is answered when ingested regardless (§11.0: a cancel for a finished id is ignored).
        trace!(plugin = %pid, "plugin sent $/cancelRequest; ignored");
        return;
    }
    if !conn.initialized.load(Ordering::Acquire) {
        warn!(plugin = %pid, method, "message before initialize was answered (§4.1)");
    }
    match method {
        #[cfg(target_os="linux")]
        "sources.group_photo"=>{
            let Some(id)=id else {return;};
            let Ok(params)=serde_json::from_value::<ch_protocol::group_photo::SourcesGroupPhotoParams>(params) else {
                respond(Some(id),Err(ErrorObject::new(ErrorCode::InvalidParams,"invalid photo callback")));return;
            };
            photo::callback(conn,params,id);
        },
        "secrets.set" | "secrets.delete" => {
            let Some(id) = id else {
                warn!(plugin = %pid, method, "sent as a notification; ignored");
                return;
            };
            let account_id = params["account_id"].as_str().map(str::to_owned);
            let key = params["key"].as_str().map(str::to_owned);
            let value = params["value"].as_str().map(str::to_owned);
            let (Some(account_id), Some(key)) = (account_id, key) else {
                respond(
                    Some(id),
                    Err(ErrorObject::new(
                        ErrorCode::InvalidParams,
                        "account_id and key are required",
                    )),
                );
                return;
            };
            if registry
                .account_phase(pid, &account_id)
                .is_none_or(|p| p == AccountPhase::Stopped)
            {
                respond(
                    Some(id),
                    Err(ErrorObject::new(
                        ErrorCode::UnknownAccount,
                        "account is not started",
                    )),
                );
                return;
            }
            let is_set = method == "secrets.set";
            if is_set && value.is_none() {
                respond(
                    Some(id),
                    Err(
                        ErrorObject::new(ErrorCode::InvalidParams, "value is required")
                            .with_data(|d| d.field = Some("value".into())),
                    ),
                );
                return;
            }
            let (conn, secrets, pid) = (Arc::clone(conn), Arc::clone(secrets), pid.clone());
            tokio::spawn(async move {
                #[cfg(target_os="linux")]
                let actual=actual;
                let r = if is_set {
                    secrets
                        .set(
                            &pid,
                            &account_id,
                            &key,
                            value.as_deref().unwrap_or_default(),
                        )
                        .await
                } else {
                    secrets.delete(&pid, &account_id, &key).await
                };
                let result = r
                    .map(|()| serde_json::to_value(Empty {}).expect("empty"))
                    .map_err(|e| ErrorObject::new(ErrorCode::Internal, e.to_string()));
                #[cfg(target_os="linux")]
                if let Some(actual)=actual {conn.respond_owned(Some(id),result,actual);} else {conn.respond(Some(id),result);}
                #[cfg(not(target_os="linux"))]
                conn.respond(Some(id),result);
            });
        }
        name => match Event::from_params(name, params.clone()) {
            None => {
                if name.starts_with("x-") {
                    debug!(plugin = %pid, method = name, "vendor message ignored (§12.3)");
                } else {
                    warn!(plugin = %pid, method = name, "unknown method");
                }
                respond(
                    id,
                    Err(ErrorObject::new(
                        ErrorCode::MethodNotFound,
                        format!("unknown method {name}"),
                    )),
                );
            }
            Some(Err(e)) => {
                warn!(plugin = %pid, event = name, "event params invalid: {e}");
                respond(
                    id,
                    Err(ErrorObject::new(ErrorCode::InvalidParams, e.to_string())),
                );
            }
            Some(Ok(event)) => {
                #[cfg(target_os = "linux")]
                let mut event = event;
                let account_id = params["account_id"].as_str().unwrap_or_default();
                let phase = registry.account_phase(pid, account_id);
                if phase == Some(AccountPhase::Starting) {
                    // §4.2 says the reply comes first; tolerate the slip, the start was asked for.
                    debug!(plugin = %pid, account = account_id, event = name, "event before the account.start reply (§4.2)");
                }
                if !matches!(
                    phase,
                    Some(AccountPhase::Starting | AccountPhase::Running | AccountPhase::Stopping)
                ) {
                    debug!(plugin = %pid, account = account_id, event = name, "event for an account that is not started; dropped (§4.2)");
                    respond(
                        id,
                        Err(ErrorObject::new(
                            ErrorCode::UnknownAccount,
                            "account is not started",
                        )),
                    );
                    return;
                }
                // Telegram also announces a full download before returning it.
                // An automatic download adopts that path only from its checked result.
                #[cfg(target_os = "linux")]
                if let Event::MediaReady(ready) = &mut event && ready.path.is_some() {
                    let call = conn.original_calls().values().find(|call| call.matches_media_ready(ready)).cloned();
                    if call.is_some_and(|call| call.was_published()) {
                        if ready.thumb_path.is_none() {
                            respond(id, Ok(serde_json::json!({})));
                            return;
                        }
                        ready.path = None;
                    }
                }
                if let Event::TransferProgress(tp) = &event
                    && let Some(RequestId::Number(n)) = &tp.request_id
                    && let Some(p) = conn.pending().get_mut(n)
                {
                    // §4.6: each transfer.progress for a request resets its timeout.
                    #[cfg(target_os="linux")]
                    if !matches!(p.kind,PendingKind::Photo(_)|PendingKind::Creation(_)|PendingKind::Join(_)|PendingKind::ClearHistory(_)|PendingKind::ProfilePhotos(_)|PendingKind::OwnProfile(_)|PendingKind::PinnedOrder(_)|PendingKind::FolderRules(_)|PendingKind::SignOut(_)|PendingKind::SignOutStop(_)|PendingKind::ChatLeave(_))
                        && !matches!(&p.kind,PendingKind::OrdinarySend(record) if record.is_service_pin()) {p.deadline=Instant::now()+p.timeout;}
                    #[cfg(not(target_os="linux"))]
                    {p.deadline=Instant::now()+p.timeout;}
                }
                #[cfg(target_os = "linux")]
                let origin = if let Some(origins) = &conn.origins {
                    let Some(origin) = origins.freeze(account_id) else {
                        respond(id, Err(ErrorObject::new(ErrorCode::UnknownAccount, "account event has no current owner context")));
                        return;
                    };
                    Some(origin)
                } else { None };
                if let Event::Status(s) = &event {
                    let change = |r: &mut AccountRecord| {
                        r.info.state = s.state.clone();
                        r.info.detail = s.detail.clone();
                        r.info.reconnecting = s.reconnecting;
                        if s.me.is_some() {
                            r.info.me = s.me.clone();
                        }
                    };
                    #[cfg(target_os = "linux")]
                    if conn.origins.is_some() {
                        if let Some(origin) = &origin { registry.update_from_origin(pid, account_id, origin, change); }
                    } else { registry.update_account(pid, account_id, change); }
                    #[cfg(not(target_os = "linux"))]
                    registry.update_account(pid, account_id, change);
                }
                #[cfg(target_os = "linux")]
                let receipt_echo = if id.is_some() {
                    match ordinary_send::acknowledged_inbox_echo(conn, &event) {
                        Ok(echo) => echo,
                        Err(error) => {
                            respond(id, Err(ErrorObject::new(ErrorCode::Unavailable, error)));
                            return;
                        }
                    }
                } else {
                    None
                };
                #[cfg(target_os = "linux")]
                let source = origin.as_ref().map(|origin| {
                    use super::OwnedEventSource;
                    let same_owner = |record: &AccountRecord| {
                        record.removal.can_stop_current_peer(&conn.identity)
                            && record.logical_origin().is_some_and(|current| current.same(origin))
                    };
                    let mut source = OwnedEventSource::default();
                    if crate::ingest::local_activity::is_live(&event) {
                        source.local_activity = registry.connected_account_token(pid, account_id, same_owner);
                    }
                    match &event {
                        Event::MessagesUpsert(messages) if messages.live => {
                            let Some(caps) = registry.plugin_state(pid).and_then(|state| state.capabilities().cloned())
                                else { return source; };
                            let can_read = matches!(caps.get("read_receipts"), Some(ch_protocol::Flag::Bool(true)));
                            let can_download = matches!(pid.as_str(), "telegram" | "max")
                                && caps.has("media.download")
                                && matches!(caps.get("media.download_bounded"), Some(ch_protocol::Flag::Bool(true)));
                            let http_size = can_download && registry.supports_bounded_max_http(pid, &caps);
                            if !can_read && !can_download { return source; }
                            let ghost = registry.ghost.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                            let can_download = can_download && !registry.suppresses_activity(*ghost, pid, Some(account_id));
                            let mut storage = None;
                            let Some(connected) = registry.connected_account_token(pid, account_id, |record| {
                                if !same_owner(record) { return false; }
                                if can_read || can_download {
                                    storage = record.start.as_ref().and_then(|start| start.owner.as_ref())
                                        .map(|owner| Arc::new(owner.observed.clone()));
                                }
                                true
                            }) else { return source; };
                            source.read = storage.as_ref().filter(|_| can_read).map(|storage|
                                crate::runtime::IncomingReadSource::capture(connected.clone(), storage.clone()));
                            source.media = storage.filter(|_| can_download).map(|storage| crate::runtime::auto_download::MediaDownloadSource {
                                storage, connected, accepted_at: Instant::now(), http_size,
                                ghost: registry.auto_download_epoch.lock().unwrap_or_else(std::sync::PoisonError::into_inner).child_token(),
                            });
                        }
                        Event::Presence(presence) if pid == "telegram"
                            && crate::ingest::telegram_group_activity(presence, ch_db::now_millis()).is_some() =>
                        {
                            source.chat_activity = registry.connected_account_token(pid, account_id, same_owner);
                        }
                        _ => {}
                    }
                    source
                });
                let item = Delivery {
                    #[cfg(target_os="linux")]
                    actual,
                    #[cfg(target_os = "linux")]
                    origin,
                    #[cfg(target_os = "linux")]
                    receipt_echo,
                    #[cfg(target_os = "linux")]
                    source,
                    event,
                    ack: id.map(|id| (id, Arc::clone(conn))),
                };
                // Bounded queue: when full, stop reading stdout until there is room (§16).
                match deliver.try_send(item) {
                    Ok(()) => {}
                    Err(mpsc::error::TrySendError::Full(item)) => {
                        conn.stalled.store(true, Ordering::Release);
                        trace!(plugin = %pid, "event queue full; stalling stdout");
                        let r = deliver.send(item).await;
                        conn.stalled.store(false, Ordering::Release);
                        if r.is_err() {
                            warn!(plugin = %pid, "event queue closed");
                        }
                    }
                    Err(mpsc::error::TrySendError::Closed(_)) => {
                        warn!(plugin = %pid, "event queue closed");
                    }
                }
            }
        },
    }
}

async fn delivery_loop(
    plugin_id: String,
    target: DeliveryTarget,
    mut rx: mpsc::Receiver<Delivery>,
) {
    while let Some(item) = rx.recv().await {
        let name = item.event.name();
        #[cfg(target_os = "linux")]
        let r = if let Some(echo) = item.receipt_echo.filter(|echo| echo.stage_only()) {
            echo.stage(item.origin.as_ref())
        } else if let Some(sink) = &target.owned {
            match item.origin {
                Some(origin) => match item.source {
                    Some(source) => sink.deliver_owned_with_source(&plugin_id, origin, item.event, Some(source)).await,
                    None => sink.deliver_owned(&plugin_id, origin, item.event).await,
                },
                None => Err("account event has no original owner context".into()),
            }
        } else { target.raw.deliver(&plugin_id, item.event).await };
        #[cfg(not(target_os = "linux"))]
        let r = target.raw.deliver(&plugin_id, item.event).await;
        if let Err(e) = &r {
            warn!(plugin = %plugin_id, event = name, "sink rejected event: {e}");
        }
        if let Some((id, conn)) = item.ack {
            let result = r
                .map(|()| serde_json::to_value(Empty {}).expect("empty"))
                .map_err(|e| ErrorObject::new(ErrorCode::InvalidParams, e));
            #[cfg(target_os="linux")]
            if let Some(actual)=item.actual {conn.respond_owned(Some(id),result,actual);} else {conn.respond(Some(id),result);}
            #[cfg(not(target_os="linux"))]
            conn.respond(Some(id),result);
        }
    }
}
