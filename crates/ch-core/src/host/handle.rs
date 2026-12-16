//! The [`HostHandle`] the services use.

use std::sync::{Arc, OnceLock, atomic::{AtomicBool, Ordering}};

use ch_protocol::{CallDirection, ErrorObject, REQUIRED_METHODS};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio_util::sync::CancellationToken;
use tracing::info;

use super::config::HostConfig;
use super::discovery::{Discovered, discover};
use super::error::HostError;
use super::sink::{EventSink, SecretStore};
use super::state::{
    AccountInfo, AccountSpec, PluginInfo, PluginSnapshot, PluginState, StateChange,
};
use super::supervisor::{Command, PluginEntry, Registry, Supervisor};
#[cfg(target_os = "linux")]
use crate::runtime::forward_publication::ForwardPublication;

enum OrdinaryPublication {
    #[cfg(target_os = "linux")]
    Read(Arc<crate::runtime::read_receipts::ReadFrame>),
    #[cfg(target_os = "linux")]
    Forward(Arc<ForwardPublication>),
    #[cfg(target_os = "linux")]
    Schedule(Arc<crate::outbox::ScheduledTextFrame>),
    #[cfg(target_os = "linux")]
    Attention(Arc<crate::runtime::unread_attention::AttentionFrame>),
    #[cfg(target_os = "linux")]
    AutoDownload(Arc<crate::runtime::auto_download::AutoDownloadFrame>),
    QueuedSilentText,
}

use super::start_scope::StartScope;

#[cfg(target_os="linux")]
#[path="creation_handle.rs"]
mod creation;
#[cfg(target_os="linux")]
#[path="join_handle.rs"]
mod join;
#[cfg(target_os="linux")]
#[path="clear_history_handle.rs"]
mod clear_history;

#[cfg(target_os="linux")]
#[path="profile_photos_handle.rs"]
mod profile_photos;
#[cfg(target_os="linux")]
#[path="own_profile_handle.rs"]
mod own_profile;
#[cfg(target_os="linux")]
#[path="pinned_order_handle.rs"]
mod pinned_order;
#[cfg(target_os="linux")]
#[path="folder_rules_handle.rs"]
mod folder_rules;
#[cfg(target_os="linux")]
#[path="sign_out_handle.rs"]
mod sign_out;
#[cfg(target_os="linux")]
#[path="chat_leave_handle.rs"]
mod chat_leave;

/// Lifecycle methods only the host sends (§4); `call` refuses them.
const LIFECYCLE: &[&str] = &[
    "initialize",
    "shutdown",
    "ping",
    "account.start",
    "account.stop",
];

struct Inner {
    #[cfg(target_os="linux")]
    ordinary_sends:OnceLock<crate::clear_history::SendFence>,
    #[cfg(target_os = "linux")]
    source_inputs: Option<(crate::managed_sources::OwnerBarriers,Arc<crate::managed_sources::OwnedJobs>)>,
    #[cfg(target_os = "linux")]
    directories: Option<Arc<super::directories::AccountDirectories>>,
    #[cfg(target_os = "linux")]
    owned_sink: Option<Arc<dyn super::OwnedEventSink>>,
    config: Arc<HostConfig>,
    registry: Arc<Registry>,
    ghost_transition: tokio::sync::Mutex<()>,
    ghost_delivery_incomplete: AtomicBool,
    sink: Arc<dyn EventSink>,
    secrets: Arc<dyn SecretStore>,
}

/// The plugin host. Cheap to clone; every clone talks to the same host.
#[derive(Clone)]
pub struct HostHandle(Arc<Inner>);

// A local-admission lifetime only. It grants no frame/producer/source permission.
#[cfg(target_os = "linux")]
pub(crate) struct FileAdmissionScope {
    run: CancellationToken,
    host: HostHandle,
    plugin: String,
    account: String,
    recording: Option<crate::managed_stage::RecordingKind>,
    silent_capabilities: Option<Arc<ch_protocol::Capabilities>>,
}

#[cfg(target_os = "linux")]
impl FileAdmissionScope {
    pub(crate) fn check(&self) -> Result<(), HostError> {
        if self.run.is_cancelled() { return Err(HostError::ShuttingDown); }
        let registry = self.host.0.registry.lock();
        let entry = registry.get(&self.plugin).ok_or(HostError::ShuttingDown)?;
        let record = entry.accounts.get(&self.account).ok_or(HostError::ShuttingDown)?;
        // Check current actual lifetime under one bounded registry reservation;
        // retain the captured interval's permanent veto instead of replacing it.
        // Local file admission intentionally allows a disconnected running account.
        if !entry.state.is_running() || !record.info.wanted
            || record.info.phase != super::state::AccountPhase::Running
            || self.run.is_cancelled()
        { return Err(HostError::ShuttingDown); }
        if let Some(kind) = self.recording
            && !entry.state.capabilities().is_some_and(|caps| kind.supported(caps))
        {
            return Err(HostError::rpc(ErrorObject::not_supported(kind.capability())));
        }
        if let Some(original) = &self.silent_capabilities
            && !entry.state.capabilities().is_some_and(|caps| Arc::ptr_eq(original, caps))
        {
            return Err(HostError::ShuttingDown);
        }
        Ok(())
    }
}

#[cfg(target_os = "linux")]
pub(super) fn stable_minor_api(raw: &str, minimum_minor: u64) -> bool {
    ch_protocol::ApiVersion::parse(raw).is_ok_and(|version| {
        version.major == 1 && version.minor >= minimum_minor
            && (version.rest.is_empty() || version.rest.strip_prefix('+').is_some_and(|build| {
                build.split('.').all(|part| !part.is_empty()
                    && part.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-'))
            }))
    })
}

impl HostHandle {
    /// Capture the actual accepted original interval WITHOUT retaining a storage
    /// lease across the human chooser. IDs or a later current run cannot replace it.
    #[cfg(target_os="linux")]
    pub async fn capture_group_photo_origin(&self,storage:crate::runtime::AccountStorageObservation)
        ->Result<super::PhotoOrigin,HostError> {
        let owner=storage.owner();
        self.invalidate_pinned_order_authority(&owner.plugin_id,&owner.account_id);
        #[cfg(target_os="linux")]
        self.invalidate_folder_rules_authority(&owner.plugin_id,&owner.account_id);
        self.0.registry.clear_admissions.invalidate(&owner.plugin_id,Some(&owner.account_id));
        self.0.registry.leave_admissions.invalidate(&owner.plugin_id,Some(&owner.account_id));
        let producer=self.source_producer(&owner.plugin_id,&owner.account_id).await?;
        let registry=self.0.registry.lock();
        let record=registry.get(&owner.plugin_id).and_then(|entry|entry.accounts.get(&owner.account_id));
        if storage.is_revoked() || !producer.live() || record.is_none_or(|record|
            !record.same_storage(&storage)) {
            return Err(HostError::ShuttingDown);
        }
        Ok(super::PhotoOrigin::captured(producer,storage))
    }

    /// Dedicated original-source preview. Generic raw/typed calls cannot attach
    /// this private permit. `actual` retains the consumer's existing work guards.
    #[cfg(target_os="linux")]
    pub async fn preview_group_photo(&self,origin:super::PhotoOrigin,ready:crate::managed_stage::VerifiedPhotoStage,
        cancel:CancellationToken,actual:super::PhotoWorkOwner)->Result<super::PhotoReview,HostError> {
        let deadline=std::time::Instant::now()+std::time::Duration::from_secs(600);
        self.preview_group_photo_until(&origin,ready,cancel,actual,deadline).await
    }

    /// Production consumer fixes this deadline at preview admission BEFORE IO.
    /// Borrow the original lease-free origin so a deliberate new preview never
    /// captures a replacement owner for the old selection.
    #[cfg(target_os="linux")]
    pub async fn preview_group_photo_until(&self,origin:&super::PhotoOrigin,ready:crate::managed_stage::VerifiedPhotoStage,
        cancel:CancellationToken,actual:super::PhotoWorkOwner,original_deadline:std::time::Instant)->Result<super::PhotoReview,HostError> {
        self.invalidate_pinned_order_authority(&origin.storage().owner().plugin_id,&origin.storage().owner().account_id);
        #[cfg(target_os="linux")]
        self.invalidate_folder_rules_authority(&origin.storage().owner().plugin_id,&origin.storage().owner().account_id);
        let admitted=std::time::Instant::now();
        let deadline=original_deadline.min(admitted+std::time::Duration::from_secs(600));
        if deadline<=admitted || cancel.is_cancelled() {return Err(HostError::ShuttingDown);}
        let input=origin.preview(ready,deadline)?;
        let result=self.photo_call(input,cancel,actual).await?;
        match result {super::supervisor::photo::Output::Preview(review)=>Ok(*review),_=>Err(HostError::ShuttingDown)}
    }

    #[cfg(target_os="linux")]
    pub(crate) async fn finish_group_photo(&self,review:super::PhotoReview,
        publisher:&crate::managed_stage::StagePublisher,sources:Arc<crate::managed_sources::ManagedSources>,attempt:String,
        cancel:CancellationToken,actual:super::PhotoWorkOwner)->Result<Value,HostError> {
        self.invalidate_pinned_order_authority(&review.storage().owner().plugin_id,&review.storage().owner().account_id);
        #[cfg(target_os="linux")]
        self.invalidate_folder_rules_authority(&review.storage().owner().plugin_id,&review.storage().owner().account_id);
        struct Caller(CancellationToken);
        impl Drop for Caller {fn drop(&mut self) {self.0.cancel();}}
        let cancel=cancel.child_token();let _caller=Caller(cancel.clone());
        let host=self.clone();let publisher=publisher.clone();let (send,receive)=oneshot::channel();
        // Claim/FULL registration is actual work too: dropping the waiter must
        // keep the original settings4/account/thread owner through its worker.
        tokio::spawn(async move {
            let held=actual.clone();
            let result=async {
                if cancel.is_cancelled() {return Err(HostError::ShuttingDown);}
                let input=review.retain(&publisher,sources,attempt).await?;
                if cancel.is_cancelled() {return Err(HostError::ShuttingDown);}
                match host.photo_call(input,cancel,actual).await? {
                    super::supervisor::photo::Output::Final(value)=>Ok(value),_=>Err(HostError::ShuttingDown),
                }
            }.await;
            drop(held);let _=send.send(result);
        });
        receive.await.map_err(|_|HostError::ShuttingDown)?
    }

    #[cfg(target_os="linux")]
    pub(crate) async fn photo_call(&self,input:super::supervisor::photo::Input,cancel:CancellationToken,
        actual:super::PhotoWorkOwner)->Result<super::supervisor::photo::Output,HostError> {
        self.invalidate_pinned_order_authority(input.plugin(),input.account());
        #[cfg(target_os="linux")]
        self.invalidate_folder_rules_authority(input.plugin(),input.account());
        self.0.registry.clear_admissions.invalidate(input.plugin(),Some(input.account()));
        self.0.registry.leave_admissions.invalidate(input.plugin(),Some(input.account()));
        let plugin=input.plugin().to_owned();
        let command=self.supervisor(&plugin)?.ok_or(HostError::ShuttingDown)?;
        // Loss of THIS waiter permanently vetoes callbacks, but the original
        // actual-work record still owns all resources until genuine settlement.
        struct Caller(CancellationToken);
        impl Drop for Caller {fn drop(&mut self) {self.0.cancel();}}
        let cancel=cancel.child_token();let _caller=Caller(cancel.clone());
        let (reply,receive)=oneshot::channel();
        command.send(Command::Photo(Box::new(super::supervisor::photo::Call {input,cancel,actual,reply})))
            .await.map_err(|_|HostError::ShuttingDown)?;
        receive.await.map_err(|_|HostError::ShuttingDown)?
    }
    #[cfg(target_os="linux")]
    pub(crate) fn protected_inputs(&self)->Result<super::ProtectedInputs,HostError> {
        self.0.source_inputs.as_ref().map(|(barriers,_)|super::ProtectedInputs::attached(barriers.clone()))
            .ok_or(HostError::ShuttingDown)
    }
    #[cfg(target_os="linux")]
    pub(crate) async fn call_managed(&self,permit:crate::outbox::ManagedPermit,cancel:CancellationToken,
        request_id:Arc<OnceLock<i64>>)->Result<Value,HostError> {
        let plugin=permit.producer().plugin().to_owned();
        let cmd={let registry=self.0.registry.lock();registry.get(&plugin).and_then(|entry|entry.cmd.clone())};
        let Some(cmd)=cmd else {permit.split().1.no_wire();return Err(HostError::ShuttingDown);};
        let (reply,receive)=oneshot::channel();
        if let Err(error)=cmd.send(Command::ManagedFile {permit:Box::new(permit),cancel,request_id,reply}).await {
            if let Command::ManagedFile {permit,..}=error.0 {permit.split().1.no_wire();}
            return Err(HostError::ShuttingDown);
        }
        receive.await.map_err(|_|HostError::ShuttingDown)?
    }
    #[cfg(target_os="linux")]
    pub(crate) async fn source_producer(&self,plugin:&str,account:&str) -> Result<super::NativeProducer,HostError> {
        if self.0.source_inputs.is_none() {return Err(HostError::ShuttingDown);}
        let cmd={
            let registry=self.0.registry.lock();
            registry.get(plugin).filter(|entry|entry.state.is_running()).and_then(|entry|entry.cmd.clone())
                .ok_or(HostError::ShuttingDown)?
        };
        let (reply,receive)=oneshot::channel();
        cmd.send(Command::SourceProducer {account:account.into(),reply}).await.map_err(|_|HostError::ShuttingDown)?;
        receive.await.map_err(|_|HostError::ShuttingDown)?
    }
    fn visible(&self, record: &super::supervisor::AccountRecord) -> bool {
        #[cfg(target_os = "linux")]
        if self.0.owned_sink.is_some() { return record.logical_origin().is_some_and(|origin| !origin.is_revoked()); }
        let _ = record;
        true
    }
    #[cfg(target_os = "linux")]
    pub(crate) fn subscribe_owned(&self) -> broadcast::Receiver<super::OwnedStateChange> { self.0.registry.owned_changes.subscribe() }
    #[cfg(target_os = "linux")]
    pub(crate) fn accounts_owned(&self) -> Vec<super::OwnedAccountSnapshot> {
        self.0.registry.lock().values().flat_map(|entry| entry.accounts.values().filter_map(|record| record.owned_snapshot())).collect()
    }
    #[cfg(target_os = "linux")]
    pub(crate) fn account_for_origin(&self, origin: &crate::runtime::LogicalOwnerObservation) -> Option<super::OwnedAccountSnapshot> {
        if origin.is_revoked() { return None; }
        self.0.registry.lock().get(origin.plugin_id())?.accounts.get(origin.account_id())?
            .owned_snapshot().filter(|snapshot| snapshot.origin().same(origin))
    }
    #[cfg(target_os = "linux")]
    pub(crate) fn same_instance(&self, other: &Self) -> bool { Arc::ptr_eq(&self.0, &other.0) }

    #[cfg(target_os = "linux")]
    pub(crate) fn bind_storage(&self, issuer: crate::runtime::HostStorageView) -> Result<(), HostError> {
        self.0.directories.as_ref().ok_or(HostError::ShuttingDown)?.bind(self, issuer)
    }

    pub(super) async fn capture_start(&self, plugin: &str, account: &str) -> Result<StartScope, HostError> {
        #[cfg(target_os = "linux")]
        if let Some(directories) = &self.0.directories { return directories.capture(plugin, account).await; }
        let _ = (plugin, account);
        Ok(StartScope::unbound())
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(super) fn test_registry(&self) -> Arc<Registry> { self.0.registry.clone() }
    #[cfg(target_os = "linux")]
    pub(crate) fn file_admission_scope(
        &self, plugin: &str, account: &str, params: &Value, bytes: u64,
    ) -> Result<FileAdmissionScope, HostError> {
        let run = self.running_account_token(plugin, account).ok_or(HostError::ShuttingDown)?;
        let Some(PluginState::Running { capabilities, .. }) = self.plugin_state(plugin) else {
            return Err(HostError::ShuttingDown);
        };
        if !self.account(plugin, account).is_some_and(|info| info.wanted
            && info.phase == super::state::AccountPhase::Running)
        { return Err(HostError::ShuttingDown); }
        let method = ch_protocol::method("messages.send_file").ok_or(HostError::ShuttingDown)?;
        if let Some(cap) = method.capability.filter(|cap| !capabilities.has(cap)) {
            return Err(HostError::rpc(ErrorObject::not_supported(cap)));
        }
        if let Some(gate) = method.missing_capabilities(params, |cap| capabilities.has(cap)).next() {
            return Err(HostError::rpc(ErrorObject::not_supported(gate.capability)));
        }
        let silent = params["silent"] == true;
        if silent && !matches!(capabilities.get("send.silent"), Some(ch_protocol::Flag::Bool(true))) {
            return Err(HostError::rpc(ErrorObject::not_supported("send.silent")));
        }
        if params["kind"] == "video" && !capabilities.file_picker_mp4_video() {
            return Err(HostError::rpc(ErrorObject::not_supported("send.file")));
        }
        let limit = match capabilities.get("send.file") {
            Some(ch_protocol::Flag::Bool(true)) => Some(crate::managed_stage::MAX_BYTES),
            Some(ch_protocol::Flag::Params(params)) => match params.get("max_bytes") {
                None => Some(crate::managed_stage::MAX_BYTES),
                Some(value) => value.as_u64().filter(|&n| n > 0)
                    .map(|n| n.min(crate::managed_stage::MAX_BYTES)),
            },
            _ => None,
        };
        if limit.is_none_or(|limit| bytes > limit) {
            return Err(HostError::rpc(ErrorObject::not_supported("send.file")));
        }
        // A process/account replacement between snapshots permanently revokes the
        // captured old interval. Never substitute a newer run with matching IDs.
        let scope = FileAdmissionScope { run, host: self.clone(), plugin: plugin.into(), account: account.into(),
            recording: params["kind"].as_str().and_then(crate::managed_stage::RecordingKind::from_wire),
            silent_capabilities: silent.then_some(capabilities) };
        scope.check()?;
        Ok(scope)
    }

    /// Create a host and discover plugins. Nothing is spawned until an account is started or
    /// [`HostHandle::enable_plugin`] is called.
    pub fn new(
        config: HostConfig,
        sink: Arc<dyn EventSink>,
        secrets: Arc<dyn SecretStore>,
    ) -> HostHandle {
        let handle = HostHandle(Arc::new(Inner {
            #[cfg(target_os="linux")]
            ordinary_sends:OnceLock::new(),
            #[cfg(target_os = "linux")]
            source_inputs: None,
            #[cfg(target_os = "linux")]
            directories: None,
            #[cfg(target_os = "linux")]
            owned_sink: None,
            config: Arc::new(config),
            registry: Arc::new(Registry::new()),
            ghost_transition: tokio::sync::Mutex::new(()),
            ghost_delivery_incomplete: AtomicBool::new(false),
            sink,
            secrets,
        }));
        handle.rescan();
        handle
    }

    // Standalone public hosts stay unbound. Only the actual Core composition can
    // supply its own negative catalog hook and counted directory-work lane.
    #[cfg(target_os = "linux")]
    pub(crate) fn for_core(config: HostConfig, sink: Arc<crate::runtime::IngestSink>, secrets: Arc<dyn SecretStore>,
        sources: &crate::managed_sources::ManagedSources) -> Self {
        let mut host = Self::new(config, sink.clone(), secrets);
        let inner = Arc::get_mut(&mut host.0).expect("new Host is uniquely owned");
        inner.directories = Some(super::directories::AccountDirectories::new(
            sources.stage_mutations(), sources.directory_jobs(), sources.lookups()));
        inner.source_inputs = Some((sources.owner_barriers(),sources.lookups()));
        inner.owned_sink = Some(sink);
        host
    }

    /// The configuration.
    pub fn config(&self) -> &HostConfig {
        &self.0.config
    }

    /// Re-read the plugin directories (§3.1). Plugins that disappeared but still run keep
    /// running until stopped; new ones appear as `Stopped` (or `Unavailable`). A running
    /// plugin whose manifest changed keeps the old manifest until restarted.
    pub fn rescan(&self) {
        let found = discover(
            self.0.config.builtin_plugins_dir.as_deref(),
            &self.0.config.user_plugins_dir,
        );
        {
            let mut g = self.0.registry.lock();
            for d in found {
                let id = d.id();
                let info = to_info(&d);
                match g.get_mut(&id) {
                    Some(e) if e.cmd.is_some() => {
                        // The live supervisor and any restart of it use the original
                        // executable/manifest/directory. Record whether discovery now
                        // has a user override, without relabelling that actual writer.
                        #[cfg(not(target_os = "linux"))]
                        { e.info.dir = info.dir; }
                        e.info.builtin = info.builtin;
                    }
                    Some(e) => {
                        #[cfg(target_os = "linux")]
                        { e.launch_builtin = info.builtin; }
                        e.info = info;
                        e.state = match d.problem {
                            Some(p) => PluginState::Unavailable(p),
                            None => PluginState::Stopped,
                        };
                    }
                    None => {
                        let state = match d.problem {
                            Some(p) => PluginState::Unavailable(p),
                            None => PluginState::Stopped,
                        };
                        g.insert(
                            id,
                            PluginEntry {
                                #[cfg(target_os = "linux")]
                                launch_builtin: info.builtin,
                                info,
                                state,
                                accounts: Default::default(),
                                cmd: None,
                            },
                        );
                    }
                }
            }
        }
        self.0.registry.publish_other(StateChange::PluginsRescanned);
    }

    /// Every discovered plugin with its state and accounts, sorted by id.
    pub fn plugins(&self) -> Vec<PluginSnapshot> {
        self.0
            .registry
            .lock()
            .values()
            .map(|e| PluginSnapshot {
                info: e.info.clone(),
                state: e.state.clone(),
                accounts: e.accounts.values().filter(|record| self.visible(record)).map(|r| r.info.clone()).collect(),
            })
            .collect()
    }

    /// One plugin.
    pub fn plugin(&self, plugin_id: &str) -> Option<PluginSnapshot> {
        self.0
            .registry
            .lock()
            .get(plugin_id)
            .map(|e| PluginSnapshot {
                info: e.info.clone(),
                state: e.state.clone(),
                accounts: e.accounts.values().filter(|record| self.visible(record)).map(|r| r.info.clone()).collect(),
            })
    }

    /// The state of one plugin.
    pub fn plugin_state(&self, plugin_id: &str) -> Option<PluginState> {
        self.0.registry.plugin_state(plugin_id)
    }

    /// Global receipt and typing suppression in this running host.
    pub fn ghost_mode(&self) -> bool {
        self.0.registry.ghost.lock().unwrap_or_else(|e| e.into_inner()).unwrap_or_default()
    }

    /// Some running plugins could not acknowledge the most recent toggle.
    pub fn ghost_delivery_incomplete(&self) -> bool {
        self.0.ghost_delivery_incomplete.load(Ordering::Acquire)
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn with_auto_download_commit<T>(&self, plugin: &str, commit: impl FnOnce(bool) -> Option<T>) -> Option<T> {
        // The metadata worker already owns the ingest connection. The writer
        // takes these guards first, so never wait for them from this side.
        let ghost = self.0.registry.ghost.try_lock().ok()?;
        if *ghost == Some(true) { return None; }
        let accounts = self.0.registry.plugins.try_lock().ok()?;
        let bundled = accounts.get(plugin).is_some_and(|entry| entry.launch_builtin && entry.info.builtin);
        commit(bundled)
    }

    /// Set the host veto immediately and update every eligible original running
    /// account. Failures never remove the host-side suppression.
    pub async fn set_ghost_mode(&self, enabled: bool) {
        let _transition = self.0.ghost_transition.lock().await;
        {
            let mut ghost = self.0.registry.ghost.lock().unwrap_or_else(|e| e.into_inner());
            *ghost = Some(enabled);
            #[cfg(target_os = "linux")]
            if enabled {
                let mut epoch = self.0.registry.auto_download_epoch.lock().unwrap_or_else(|e| e.into_inner());
                epoch.cancel();
                *epoch = CancellationToken::new();
            }
        }
        let mut outcomes = tokio::task::JoinSet::new();
        for plugin in self.plugins() {
            if !plugin.state.capabilities().is_some_and(|caps| caps.has("ghost_mode")) {
                continue;
            }
            for account in plugin.accounts {
                let Some(run) = self.running_account_token(&plugin.info.id, &account.account_id) else { continue; };
                let host = self.clone();
                let plugin = plugin.info.id.clone();
                outcomes.spawn(async move {
                    let params = serde_json::json!({"account_id":account.account_id,"enabled":enabled});
                    host.call_raw(&plugin, "ghost.apply", params, Some(run)).await.is_ok_and(|value| {
                        value.as_object().is_some_and(|object| object.is_empty())
                    })
                });
            }
        }
        let mut incomplete = false;
        while let Some(outcome) = outcomes.join_next().await {
            incomplete |= !matches!(outcome, Ok(true));
        }
        self.0.ghost_delivery_incomplete.store(incomplete, Ordering::Release);
    }

    /// Every account the host knows, across plugins.
    pub fn accounts(&self) -> Vec<AccountInfo> {
        self.0
            .registry
            .lock()
            .values()
            .flat_map(|e| e.accounts.values().filter(|record| self.visible(record)).map(|r| r.info.clone()))
            .collect()
    }

    /// One account.
    pub fn account(&self, plugin_id: &str, account_id: &str) -> Option<AccountInfo> {
        self.0
            .registry
            .lock()
            .get(plugin_id)?
            .accounts
            .get(account_id)
            .filter(|record| self.visible(record)).map(|r| r.info.clone())
    }

    /// A revocable child token for this account's current successful start on
    /// the running plugin. A stop, disable, or process exit invalidates it.
    pub fn running_account_token(
        &self,
        plugin_id: &str,
        account_id: &str,
    ) -> Option<CancellationToken> {
        self.account(plugin_id, account_id)?;
        self.0.registry.running_account_token(plugin_id, account_id)
    }

    /// The current connector is bundled and has no discovered user override.
    /// This describes the current writer and attests to no historical cache files.
    #[cfg(target_os = "linux")]
    pub fn bundled_cache_writer(&self, plugin: &str) -> bool {
        self.0.registry.lock().get(plugin)
            .is_some_and(|entry| entry.launch_builtin && entry.info.builtin)
    }

    /// The actual bundled writer's original account run. Capture before the
    /// download call and reject the receipt if the run has since been revoked.
    #[cfg(target_os = "linux")]
    pub fn bundled_cache_run(&self, plugin: &str, account: &str) -> Option<CancellationToken> {
        self.0.registry.bundled_cache_run(plugin, account, |record| self.visible(record))
    }

    /// A veto token for the current connected identity. Any intervening
    /// disconnect, reconnect, self change, or negotiation replacement revokes
    /// this token permanently, even if the same account later looks identical.
    pub fn connected_account_token(&self, plugin_id: &str, account_id: &str) -> Option<CancellationToken> {
        self.0.registry.connected_account_token(plugin_id, account_id, |record| self.visible(record))
    }

    /// Single-file scheduling requires the current Telegram API and both Boolean flags.
    #[cfg(target_os = "linux")]
    pub fn supports_file_schedule(&self, plugin: &str, account: &str) -> bool {
        self.supports_telegram_schedule(plugin, account, 19, "send.schedule_file")
    }

    /// Grouped album scheduling requires the current Telegram API and both Boolean flags.
    #[cfg(target_os = "linux")]
    pub fn supports_album_schedule(&self, plugin: &str, account: &str) -> bool {
        self.supports_telegram_schedule(plugin, account, 20, "send.schedule_album")
    }

    #[cfg(target_os = "linux")]
    fn supports_telegram_schedule(&self, plugin: &str, account: &str, minimum_minor: u64, capability: &str) -> bool {
        if plugin != "telegram" || !stable_minor_api(ch_protocol::API_VERSION, minimum_minor)
            || self.connected_account_token(plugin, account).is_none()
        {
            return false;
        }
        let registry = self.0.registry.lock();
        let Some(entry) = registry.get(plugin) else { return false; };
        let PluginState::Running { api_version, capabilities, .. } = &entry.state else { return false; };
        stable_minor_api(api_version, minimum_minor)
            && entry.info.manifest.as_ref().is_some_and(|manifest| manifest.api_version.as_str() == api_version.as_str())
            && ["send.schedule", capability].iter().all(|cap| {
                matches!(capabilities.get(cap), Some(ch_protocol::Flag::Bool(true)))
            })
    }

    pub(crate) fn revoke_account_run(&self, plugin_id: &str, account_id: &str) {
        self.0.registry.revoke_account_run(plugin_id, account_id);
    }

    /// State changes as they happen. A slow subscriber may see `Lagged`; re-read the
    /// snapshot then.
    pub fn subscribe(&self) -> broadcast::Receiver<StateChange> {
        self.0.registry.changes.subscribe()
    }

    /// Spawn the plugin process and complete the handshake without starting accounts.
    /// Returns once the plugin is `Running` (or fails to get there).
    pub async fn enable_plugin(&self, plugin_id: &str) -> Result<(), HostError> {
        self.ensure_supervisor(plugin_id)?;
        let mut rx = self.subscribe();
        loop {
            match self.plugin_state(plugin_id) {
                Some(PluginState::Running { .. }) => return Ok(()),
                Some(PluginState::Starting) | None => {}
                Some(state) => {
                    return Err(HostError::PluginNotRunning {
                        plugin_id: plugin_id.to_owned(),
                        state,
                    });
                }
            }
            match rx.recv().await {
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => return Err(HostError::ShuttingDown),
            }
        }
    }

    /// Graceful `shutdown` of one plugin (§4.5). Its accounts are no longer wanted.
    pub async fn disable_plugin(&self, plugin_id: &str) -> Result<(), HostError> {
        #[cfg(target_os="linux")]
        self.check_original_account_admission(plugin_id,None)?;
        #[cfg(target_os="linux")]
        self.0.registry.pinned_order_admissions.invalidate(plugin_id,None);
        #[cfg(target_os="linux")]
        self.0.registry.folder_rules_admissions.invalidate(plugin_id,None);
        let cmd = self.supervisor(plugin_id)?;
        let Some(cmd) = cmd else { return Ok(()) };
        let (tx, rx) = oneshot::channel();
        if cmd.send(Command::Shutdown { reply: tx }).await.is_ok() {
            let _ = rx.await;
        }
        Ok(())
    }

    /// The "Restart" button: from `Failed`/`Incompatible`/`Restarting`, try again now with a
    /// fresh failure count; from `Running`, graceful stop and start again (accounts that were
    /// started are resumed).
    pub async fn restart_plugin(&self, plugin_id: &str) -> Result<(), HostError> {
        #[cfg(target_os="linux")]
        self.check_original_account_admission(plugin_id,None)?;
        #[cfg(target_os="linux")]
        self.0.registry.pinned_order_admissions.invalidate(plugin_id,None);
        #[cfg(target_os="linux")]
        self.0.registry.folder_rules_admissions.invalidate(plugin_id,None);
        match self.supervisor(plugin_id)? {
            None => {
                self.ensure_supervisor(plugin_id)?;
                Ok(())
            }
            Some(cmd) => {
                let (tx, rx) = oneshot::channel();
                if cmd.send(Command::Restart { reply: tx }).await.is_ok() {
                    let _ = rx.await;
                }
                Ok(())
            }
        }
    }

    #[cfg(target_os="linux")]
    pub(crate) fn suspend_original_run(&self,observed:&crate::runtime::AccountStorageObservation)->Result<(),HostError> {
        let owner=observed.owner();let mut state=self.0.registry.lock();
        let record=state.get_mut(&owner.plugin_id).and_then(|entry|entry.accounts.get_mut(&owner.account_id)).ok_or(HostError::ShuttingDown)?;
        if !record.same_storage(observed) || record.info.phase!=super::AccountPhase::Running || !record.info.wanted {return Err(HostError::ShuttingDown);}
        // Purpose-specific durable false; do not cancel the original native run.
        record.info.wanted=false;Ok(())
    }
    #[cfg(target_os="linux")]
    pub(crate) fn retire_original_account(&self,plugin:&str,account:&str)->Result<super::sign_out_fence::Retirement,HostError> {
        self.0.registry.sign_out_lanes.try_retire(plugin,account)
    }
    #[cfg(target_os="linux")]
    pub(crate) fn check_original_account_admission(&self,plugin:&str,account:Option<&str>)->Result<(),HostError> {
        self.0.registry.sign_out_admissions.invalidate(plugin,account);
        self.0.registry.sign_out_lanes.check_scope(plugin,account)
    }
    // Removal still passes the independent Core storage/root/process-close checks.
    // This scope check alone grants neither native work nor a retirement issuer.
    #[cfg(target_os="linux")]
    pub(crate) fn check_original_account_removal_admission(&self,plugin:&str,account:&str)->Result<(),HostError> {
        self.0.registry.sign_out_admissions.invalidate(plugin,Some(account));
        self.0.registry.sign_out_lanes.check_removal_scope(plugin,account)
    }
    /// Start an account (§4.2): spawns the plugin if needed, waits for the handshake, sends
    /// `account.start` with defaults and secrets filled in, and returns when the plugin has
    /// accepted it. While the plugin is in a restart backoff the wish is recorded and the
    /// account starts with the plugin.
    pub async fn start_account(
        &self,
        plugin_id: &str,
        account_id: &str,
        spec: AccountSpec,
    ) -> Result<(), HostError> {
        #[cfg(target_os="linux")]
        self.check_original_account_admission(plugin_id,Some(account_id))?;
        #[cfg(target_os="linux")]
        self.invalidate_pinned_order_authority(plugin_id,account_id);
        #[cfg(target_os="linux")]
        self.invalidate_folder_rules_authority(plugin_id,account_id);
        let scope = self.capture_start(plugin_id, account_id).await?;
        let cmd = self.ensure_supervisor(plugin_id)?;
        let (tx, rx) = oneshot::channel();
        cmd.send(Command::StartAccount {
            account_id: account_id.to_owned(),
            spec,
            scope,
            reply: tx,
        })
        .await
        .map_err(|_| HostError::ShuttingDown)?;
        rx.await.map_err(|_| HostError::ShuttingDown)?
    }

    /// Stop an account and wait for the plugin's reply (§4.2). The account is marked
    /// `disconnected` whatever the plugin says; `UNKNOWN_ACCOUNT` counts as stopped.
    pub async fn stop_account(&self, plugin_id: &str, account_id: &str) -> Result<(), HostError> {
        #[cfg(target_os="linux")]
        self.check_original_account_admission(plugin_id,Some(account_id))?;
        #[cfg(target_os="linux")]
        self.invalidate_pinned_order_authority(plugin_id,account_id);
        #[cfg(target_os="linux")]
        self.invalidate_folder_rules_authority(plugin_id,account_id);
        let Some(cmd) = self.supervisor(plugin_id)? else {
            // No process: nothing to stop, but forget the wish.
            let known = self
                .0
                .registry
                .update_account(plugin_id, account_id, |r| r.info.wanted = false)
                .is_some();
            return if known {
                Ok(())
            } else {
                Err(HostError::UnknownAccount(account_id.to_owned()))
            };
        };
        let (tx, rx) = oneshot::channel();
        cmd.send(Command::StopAccount {
            account_id: account_id.to_owned(),
            reply: tx,
        })
        .await
        .map_err(|_| HostError::ShuttingDown)?;
        rx.await.map_err(|_| HostError::ShuttingDown)?
    }

    // Removal alone requires native logical lifecycle confirmation. This is
    // not a source-reader/process closure certificate and grants no I/O access.
    #[cfg(target_os = "linux")]
    pub(crate) async fn stop_for_removal(&self, plugin: &str, account: &str) -> super::removal::RemovalStop {
        #[cfg(target_os="linux")]
        self.invalidate_pinned_order_authority(plugin,account);
        #[cfg(target_os="linux")]
        self.invalidate_folder_rules_authority(plugin,account);
        use super::removal::{Decision, RemovalStop};
        let command = match self.supervisor(plugin) {
            Ok(Some(command)) => command,
            Ok(None) | Err(HostError::UnknownPlugin(_)) => {
                if matches!(self.0.registry.removal_decision(plugin, account, None), Decision::Local) {
                    self.0.registry.forget_unexposed_wish(plugin, account);
                    return RemovalStop::Confirmed;
                }
                return RemovalStop::Refused;
            }
            Err(_) => return RemovalStop::Refused,
        };
        let queued = super::removal::Wait::new();
        let (send, receive) = oneshot::channel();
        let wait = async {
            command.send(Command::StopAccountForRemoval { account_id: account.into(),
                queued: queued.command(), reply: send }).await.ok()?;
            receive.await.ok()
        };
        let outcome = tokio::time::timeout(self.0.config.request_timeout("account.stop"), wait).await;
        match outcome {
            Ok(Some(outcome)) => outcome,
            _ => RemovalStop::Refused,
        }
    }

    /// Call a core→plugin method with raw JSON params. Before anything is sent, the host
    /// checks the registry: the method must be core→plugin and not a lifecycle method, the
    /// plugin must declare its capability, and no present gated parameter may lack its
    /// capability (§14.2) — such calls fail with `NOT_SUPPORTED` locally. Timeouts come from
    /// the registry (§4.6); `cancel` sends `$/cancelRequest` and the call still waits for the
    /// plugin's reply (`CANCELLED` or the result).
    pub async fn call_raw(
        &self,
        plugin_id: &str,
        method: &str,
        params: Value,
        cancel: Option<CancellationToken>,
    ) -> Result<Value, HostError> {
        self.call_raw_tracked(plugin_id, method, params, cancel, None)
            .await
    }

    /// As call_raw, with a fresh cell for the wire id. The supervisor fills it before
    /// writing the request so even the first progress event can be correlated.
    pub async fn call_raw_tracked(
        &self,
        plugin_id: &str,
        method: &str,
        params: Value,
        cancel: Option<CancellationToken>,
        request_id: Option<Arc<OnceLock<i64>>>,
    ) -> Result<Value, HostError> {
        self.call_raw_owned(plugin_id, method, params, cancel, request_id, None).await
    }

    pub(crate) async fn call_outbox(
        &self,
        plugin_id: &str,
        method: &str,
        params: Value,
        cancel: CancellationToken,
        request_id: Arc<OnceLock<i64>>,
    ) -> Result<Value, HostError> {
        let publication = (method == "messages.send" && params["silent"] == true)
            .then_some(OrdinaryPublication::QueuedSilentText);
        self.call_raw_owned(plugin_id, method, params, Some(cancel), Some(request_id), publication).await
    }

    #[cfg(target_os = "linux")]
    pub(crate) async fn call_scheduled_text(
        &self, frame: Arc<crate::outbox::ScheduledTextFrame>, cancel: CancellationToken,
        request_id: Arc<OnceLock<i64>>,
    ) -> Result<Value, HostError> {
        if !frame.live() { return Err(HostError::ShuttingDown); }
        let plugin = frame.plugin().to_owned();
        self.call_raw_owned(&plugin, "messages.send", frame.wire().clone(), Some(cancel),
            Some(request_id), Some(OrdinaryPublication::Schedule(frame))).await
    }

    #[cfg(target_os = "linux")]
    pub(crate) async fn call_unread_attention(
        &self, frame: Arc<crate::runtime::unread_attention::AttentionFrame>,
    ) -> Result<Value, HostError> {
        let plugin = frame.plugin().to_owned();
        let method = frame.method();
        let params = frame.params()?;
        self.call_raw_owned(&plugin, method, params, None, None, Some(OrdinaryPublication::Attention(frame))).await
    }

    #[cfg(target_os = "linux")]
    pub(crate) async fn call_auto_download(
        &self, plugin: &str, params: ch_protocol::methods::MediaDownloadParams,
        cancel: CancellationToken, request_id: Arc<OnceLock<i64>>,
        frame: Arc<crate::runtime::auto_download::AutoDownloadFrame>,
    ) -> Result<Value, HostError> {
        self.call_raw_owned(plugin, "media.download", serde_json::to_value(params)?,
            Some(cancel), Some(request_id), Some(OrdinaryPublication::AutoDownload(frame))).await
    }

    #[cfg(target_os = "linux")]
    pub(crate) async fn call_read_receipt(
        &self,
        receipt: Arc<crate::runtime::read_receipts::ReadFrame>,
    ) -> Result<Value, HostError> {
        let plugin = receipt.plugin().to_owned();
        let params = serde_json::to_value(receipt.params())?;
        self.call_raw_owned(&plugin, "read.send_receipt", params, None, None, Some(OrdinaryPublication::Read(receipt))).await
    }

    #[cfg(target_os = "linux")]
    pub(crate) async fn call_reviewed_frame(
        &self,
        plugin: &str,
        method: &'static str,
        params: impl serde::Serialize,
        cancel: CancellationToken,
        publication: Arc<ForwardPublication>,
    ) -> Result<Value, HostError> {
        let params = serde_json::to_value(params)?;
        self.call_raw_owned(plugin, method, params, Some(cancel), None,
            Some(OrdinaryPublication::Forward(publication))).await
    }

    async fn call_raw_owned(
        &self,
        plugin_id: &str,
        method: &str,
        params: Value,
        cancel: Option<CancellationToken>,
        request_id: Option<Arc<OnceLock<i64>>>,
        publication: Option<OrdinaryPublication>,
    ) -> Result<Value, HostError> {
        #[cfg(target_os="linux")]
        let sign_out_work=Some(self.0.registry.sign_out_lanes.admit(plugin_id,params.get("account_id").and_then(Value::as_str).unwrap_or(""))?);
        #[cfg(target_os="linux")]
        self.revoke_clear_history(plugin_id,method,&params);
        #[cfg(target_os="linux")]
        self.revoke_chat_leave(plugin_id,method,&params);
        #[cfg(target_os="linux")]
        self.revoke_own_profile(plugin_id,method,&params);
        #[cfg(target_os="linux")]
        self.revoke_pinned_order(plugin_id,&params);
        #[cfg(target_os="linux")]
        self.revoke_folder_rules(plugin_id,&params);
        #[cfg(target_os="linux")]
        self.0.registry.sign_out_admissions.invalidate(plugin_id,params.get("account_id").and_then(Value::as_str));
        if matches!(method,"profile.photos"|"profile.update") {
            return Err(HostError::code(ch_protocol::ErrorCode::NotSupported,
                "profile photo/update calls require their original owned seam"));
        }
        let (cmd, state) = {
            let g = self.0.registry.lock();
            let e = g
                .get(plugin_id)
                .ok_or_else(|| HostError::UnknownPlugin(plugin_id.to_owned()))?;
            (e.cmd.clone(), e.state.clone())
        };
        if method=="account.preview_sign_out" || (method=="account.sign_out" &&
            (params.get("review").is_some() || matches!(&state,PluginState::Running {api_version,capabilities,..}
            if ch_protocol::sign_out::declarations_supported(ch_protocol::API_VERSION,api_version,capabilities,&["account.preview_sign_out","account.sign_out"])))) {
            return Err(HostError::code(ch_protocol::ErrorCode::NotSupported,"account sign-out requires its original owned seam"));
        }
        if method=="folders.preview_rules" || (method=="folders.set_rules" &&
            (params.get("review").is_some() || matches!(&state,PluginState::Running {api_version,capabilities,..}
            if ch_protocol::folder_rules::declarations_supported(ch_protocol::API_VERSION,api_version,capabilities,&["folders.preview_rules","folders.set_rules"])))) {
            return Err(HostError::code(ch_protocol::ErrorCode::NotSupported,"folder rules require their original owned seam"));
        }
        if method=="chats.preview_pinned_order" || (method=="chats.reorder_pinned" &&
            (params.get("review").is_some() || matches!(&state,PluginState::Running {api_version,capabilities,..}
            if ch_protocol::pinned_order::declarations_supported(ch_protocol::API_VERSION,api_version,capabilities,&["chats.preview_pinned_order","chats.reorder_pinned"])))) {
            return Err(HostError::code(ch_protocol::ErrorCode::NotSupported,"pinned order requires its original owned seam"));
        }
        if method == "chats.leave" && matches!(&state,PluginState::Running {api_version,capabilities,..}
            if ch_protocol::chat_leave::declarations_supported_for(ch_protocol::API_VERSION,api_version,capabilities,&["chats.get","chats.leave"],plugin_id)) {
            return Err(HostError::code(ch_protocol::ErrorCode::NotSupported,"chat leave requires its original owned seam"));
        }
        if plugin_id=="max" && matches!(method,"group.preview_join_by_link"|"group.join_by_link")
            && matches!(&state,PluginState::Running {api_version,capabilities,..}
                if ch_protocol::group_join::declarations_supported_for(ch_protocol::API_VERSION,api_version,capabilities,&["chats.get","group.preview_join_by_link","group.join_by_link"],plugin_id)) {
            return Err(HostError::code(ch_protocol::ErrorCode::NotSupported,"MAX join requires its original owned seam"));
        }
        let PluginState::Running { capabilities, .. } = &state else {
            return Err(HostError::PluginNotRunning {
                plugin_id: plugin_id.to_owned(),
                state,
            });
        };
        let Some(cmd) = cmd else {
            return Err(HostError::PluginNotRunning {
                plugin_id: plugin_id.to_owned(),
                state: PluginState::Stopped,
            });
        };
        if LIFECYCLE.contains(&method) {
            return Err(HostError::InvalidMethod(
                method.to_owned(),
                "lifecycle methods are sent by the host",
            ));
        }
        match ch_protocol::method(method) {
            Some(info) => {
                if info.direction != CallDirection::CoreToPlugin {
                    return Err(HostError::InvalidMethod(
                        method.to_owned(),
                        "plugin→core method",
                    ));
                }
                if let Some(cap) = info.capability
                    && !capabilities.has(cap)
                {
                    return Err(HostError::rpc(ErrorObject::not_supported(cap)));
                }
                if let Some(g) = info
                    .missing_capabilities(&params, |c| capabilities.has(c))
                    .next()
                {
                    return Err(HostError::rpc(
                        ErrorObject::not_supported(g.capability).with_data(|d| {
                            d.field = Some(g.param.to_owned());
                        }),
                    ));
                }
            }
            None => {
                let vendor_prefix = format!("x-{plugin_id}.");
                if !method.starts_with(&vendor_prefix) {
                    return Err(HostError::InvalidMethod(
                        method.to_owned(),
                        "not in the registry and not this plugin's vendor method",
                    ));
                }
            }
        }
        if !params.is_object() {
            return Err(HostError::InvalidMethod(
                method.to_owned(),
                "params must be an object",
            ));
        }
        let _ = REQUIRED_METHODS; // documented in ch-protocol; every plugin has them
        let queued_silent_text = matches!(&publication, Some(OrdinaryPublication::QueuedSilentText));
        #[cfg(target_os = "linux")]
        let (receipt, forward, scheduled, attention, auto_download) = match publication {
            Some(OrdinaryPublication::Read(receipt)) => (Some(receipt), None, None, None, None),
            Some(OrdinaryPublication::Forward(forward)) => (None, Some(forward), None, None, None),
            Some(OrdinaryPublication::Schedule(frame)) => (None, None, Some(frame), None, None),
            Some(OrdinaryPublication::Attention(frame)) => (None, None, None, Some(frame), None),
            Some(OrdinaryPublication::AutoDownload(frame)) => (None, None, None, None, Some(frame)),
            Some(OrdinaryPublication::QueuedSilentText) | None => (None, None, None, None, None),
        };
        #[cfg(target_os="linux")]
        let ordinary = if receipt.is_some() || attention.is_some() || forward.as_ref().is_some_and(|frame| frame.requires_raw_reply()) {
            Some(self.original_chat_work_lease(plugin_id, method, &params)?
                .ok_or(HostError::ShuttingDown)?)
        } else {
            self.ordinary_send_lease(plugin_id, method, &params)?
        };
        #[cfg(target_os = "linux")]
        if (forward.is_some() || scheduled.is_some()) && ordinary.is_none() {
            return Err(HostError::ShuttingDown);
        }
        #[cfg(target_os = "linux")]
        let input = if let Some((barriers,jobs))=&self.0.source_inputs {
            // Capture BEFORE bounded filesystem work. An account/process restart
            // cancels this original interval; never recapture a newer one by ID.
            let run=params.get("account_id").and_then(Value::as_str)
                .and_then(|account|self.running_account_token(plugin_id,account));
            let observed=barriers.prepare_generic(jobs,method,&params).await
                .map_err(|_|HostError::code(ch_protocol::ErrorCode::NotSupported,
                    "generic file inputs are unavailable without independent external input proof"))?;
            observed.map(|observed| {
                let run=run.filter(|run|!run.is_cancelled()).ok_or(HostError::ShuttingDown)?;
                Ok::<_,HostError>(super::inputs::InputScope::new(observed,run))
            }).transpose()?
        } else { None };
        let (tx, rx) = oneshot::channel();
        cmd.send(Command::Call {
            #[cfg(target_os="linux")]
            sign_out_work,
            sticker:None,
            #[cfg(target_os="linux")]
            ordinary,
            #[cfg(target_os="linux")] album: None,
            #[cfg(target_os="linux")] receipt,
            #[cfg(target_os="linux")] forward,
            #[cfg(target_os="linux")] scheduled,
            #[cfg(target_os="linux")] attention,
            #[cfg(target_os="linux")] auto_download,
            #[cfg(target_os = "linux")]
            input,
            method: method.to_owned(),
            params,
            cancel,
            request_id,
            queued_silent_text,
            reply: tx,
        })
        .await
        .map_err(|_| HostError::ShuttingDown)?;
        rx.await.map_err(|_| HostError::ShuttingDown)?
    }

    // Only a known durable one-attempt sticker grant can construct this private call.
    pub(crate) async fn call_sticker_once(&self,permit:crate::sticker_sends::StickerFramePermit,
        cancel:CancellationToken)->Result<Value,HostError> {
        let plugin=permit.plugin().to_owned();
        let params=serde_json::to_value(permit.params())?;
        #[cfg(target_os="linux")]
        let sign_out_work=Some(self.0.registry.sign_out_lanes.admit(&plugin,params.get("account_id").and_then(Value::as_str).unwrap_or(""))?);
        let cmd={let registry=self.0.registry.lock();registry.get(&plugin).and_then(|entry|entry.cmd.clone())}.ok_or(HostError::ShuttingDown)?;
        let (reply,receive)=oneshot::channel();
        cmd.send(Command::Call {sticker:Some(Box::new(permit)),
            #[cfg(target_os="linux")] sign_out_work,
            #[cfg(target_os="linux")]
            ordinary:None,
            #[cfg(target_os="linux")] album:None,
            #[cfg(target_os="linux")] receipt:None,
            #[cfg(target_os="linux")] forward:None,
            #[cfg(target_os="linux")] scheduled:None,
            #[cfg(target_os="linux")] attention:None,
            #[cfg(target_os="linux")] auto_download:None,
            #[cfg(target_os="linux")] input:None,
            request_id:None,method:"stickers.send".into(),params,cancel:Some(cancel),queued_silent_text:false,reply,
        }).await.map_err(|_|HostError::ShuttingDown)?;
        receive.await.map_err(|_|HostError::ShuttingDown)?
    }

    #[cfg(target_os = "linux")]
    pub(crate) async fn call_album_once(&self, album: Arc<crate::album_sends::Frame>,
        send: Arc<crate::clear_history::SendLease>) -> Result<Value, HostError> {
        let plugin = album.producer().plugin();
        let account = album.producer().account();
        let sign_out_work = self.0.registry.sign_out_lanes.admit(plugin, account)?;
        let cmd = self.0.registry.lock().get(plugin).and_then(|entry| entry.cmd.clone())
            .ok_or(HostError::ShuttingDown)?;
        let params = serde_json::to_value(album.params())?;
        let (reply, receive) = oneshot::channel();
        cmd.send(Command::Call {
            sign_out_work: Some(sign_out_work), ordinary: Some(send), album: Some(album),
            receipt: None, forward: None, scheduled: None, attention: None, auto_download: None, sticker: None, input: None, request_id: None, method: "messages.send_album".into(),
            params, cancel: None, queued_silent_text: false, reply,
        }).await.map_err(|_| HostError::ShuttingDown)?;
        receive.await.map_err(|_| HostError::ShuttingDown)?
    }

    /// Typed [`call_raw`](Self::call_raw): params from `ch_protocol::methods`, result decoded.
    pub async fn call<P: Serialize, R: DeserializeOwned>(
        &self,
        plugin_id: &str,
        method: &str,
        params: &P,
    ) -> Result<R, HostError> {
        #[cfg(target_os="linux")]
        { self.0.registry.pinned_order_admissions.invalidate(plugin_id,None); }
        #[cfg(target_os="linux")]
        { self.0.registry.folder_rules_admissions.invalidate(plugin_id,None);let _=self.check_original_account_admission(plugin_id,None); }
        #[cfg(target_os="linux")]
        if Self::clear_history_sibling(method) {self.0.registry.clear_admissions.invalidate(plugin_id,None);self.0.registry.leave_admissions.invalidate(plugin_id,None);}
        let v = self
            .call_raw(plugin_id, method, serde_json::to_value(params)?, None)
            .await?;
        Ok(serde_json::from_value(v)?)
    }

    /// Typed call with a cancellation token.
    pub async fn call_cancellable<P: Serialize, R: DeserializeOwned>(
        &self,
        plugin_id: &str,
        method: &str,
        params: &P,
        cancel: CancellationToken,
    ) -> Result<R, HostError> {
        #[cfg(target_os="linux")]
        { self.0.registry.pinned_order_admissions.invalidate(plugin_id,None); }
        #[cfg(target_os="linux")]
        { self.0.registry.folder_rules_admissions.invalidate(plugin_id,None);let _=self.check_original_account_admission(plugin_id,None); }
        #[cfg(target_os="linux")]
        if Self::clear_history_sibling(method) {self.0.registry.clear_admissions.invalidate(plugin_id,None);self.0.registry.leave_admissions.invalidate(plugin_id,None);}
        let v = self
            .call_raw(
                plugin_id,
                method,
                serde_json::to_value(params)?,
                Some(cancel),
            )
            .await?;
        Ok(serde_json::from_value(v)?)
    }

    /// Graceful shutdown of every running plugin, in parallel (app quit).
    pub async fn shutdown(&self) {
        #[cfg(target_os="linux")]
        self.0.registry.sign_out_lanes.close();
        let cmds: Vec<(String, mpsc::Sender<Command>)> = self
            .0
            .registry
            .lock()
            .iter()
            .filter_map(|(id, e)| e.cmd.clone().map(|c| (id.clone(), c)))
            .collect();
        #[cfg(target_os="linux")]
        for (id,_) in &cmds {self.0.registry.pinned_order_admissions.invalidate(id,None);}
        #[cfg(target_os="linux")]
        for (id,_) in &cmds {self.0.registry.folder_rules_admissions.invalidate(id,None);}
        let mut waits = Vec::new();
        for (id, cmd) in cmds {
            let (tx, rx) = oneshot::channel();
            if cmd.send(Command::Shutdown { reply: tx }).await.is_ok() {
                waits.push((id, rx));
            }
        }
        for (id, rx) in waits {
            let _ = rx.await;
            info!(plugin = %id, "shut down");
        }
    }

    // ---------------------------------------------------------------------------------

    /// The command channel of a known plugin, if a supervisor runs.
    fn supervisor(&self, plugin_id: &str) -> Result<Option<mpsc::Sender<Command>>, HostError> {
        let g = self.0.registry.lock();
        let e = g
            .get(plugin_id)
            .ok_or_else(|| HostError::UnknownPlugin(plugin_id.to_owned()))?;
        Ok(e.cmd.clone())
    }

    /// Start a supervisor task for the plugin unless one runs.
    fn ensure_supervisor(&self, plugin_id: &str) -> Result<mpsc::Sender<Command>, HostError> {
        let mut g = self.0.registry.lock();
        let e = g
            .get_mut(plugin_id)
            .ok_or_else(|| HostError::UnknownPlugin(plugin_id.to_owned()))?;
        if let Some(c) = &e.cmd {
            return Ok(c.clone());
        }
        if let PluginState::Unavailable(_) = &e.state {
            return Err(HostError::PluginNotRunning {
                plugin_id: plugin_id.to_owned(),
                state: e.state.clone(),
            });
        }
        let (tx, rx) = mpsc::channel(64);
        e.cmd = Some(tx.clone());
        // Set synchronously so a caller never observes `Stopped` with a live supervisor.
        e.state = PluginState::Starting;
        let sup = Supervisor {
            #[cfg(target_os="linux")]
            photo_jobs:self.0.source_inputs.as_ref().map(|(_,jobs)|jobs.clone()),
            #[cfg(target_os = "linux")]
            source_inputs: self.0.source_inputs.as_ref().map(|(barriers,_)|barriers.clone()),
            #[cfg(target_os = "linux")]
            directories: self.0.directories.clone(),
            #[cfg(target_os = "linux")]
            owned_sink: self.0.owned_sink.clone(),
            plugin_id: plugin_id.to_owned(),
            info: e.info.clone(),
            config: Arc::clone(&self.0.config),
            registry: Arc::clone(&self.0.registry),
            sink: Arc::clone(&self.0.sink),
            secrets: Arc::clone(&self.0.secrets),
            rx,
            failures: 0,
            last_failure: String::new(),
        };
        tokio::spawn(sup.run());
        Ok(tx)
    }
}

fn to_info(d: &Discovered) -> PluginInfo {
    PluginInfo {
        id: d.id(),
        dir: d.dir.clone(),
        builtin: d.builtin,
        manifest: d.manifest.clone(),
        executable: d.executable.clone(),
    }
}

#[cfg(all(test, target_os = "linux"))]
#[path = "directory_tests.rs"]
mod directory_tests;

#[cfg(all(test, target_os = "linux"))]
#[test]
fn scheduling_requires_the_feature_stable_api_version() {
    assert!(!stable_minor_api("1.19.9", 20));
    assert!(stable_minor_api("1.20.0", 20));
    for version in ["1.19.0", "1.19.1+build.2", "1.20.0"] {
        assert!(stable_minor_api(version, 19), "{version}");
    }
    for version in ["1.18.9", "2.0.0", "1.19.0-rc.1", "1.20.0-dev+build", "1.19.0+", "1.19.0+bad..metadata"] {
        assert!(!stable_minor_api(version, 19), "{version}");
    }
}
