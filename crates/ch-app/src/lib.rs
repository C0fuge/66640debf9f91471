//! One desktop or development-server session over the Rust core.
mod bridge;
mod app_lock;
#[cfg(test)]
mod development_transport;
#[cfg(test)]
mod pinned_admission_assertions;
mod startup;
mod actions;
mod polls;
mod reactions;
mod chat_flags;
mod chat_notifications;
mod text_admission;
mod composer_drafts;
mod replies;
mod pinned;
mod preferences;
mod ghost_mode;
#[cfg(target_os="linux")]
mod notifications;
mod relationship;
mod local_folders;
mod local_activity;
#[cfg(target_os="linux")]
pub use notifications::{
    DesktopNotification, NotificationDelivery, NotificationEvents, NotificationOpen,
    NotificationRead, NotificationReply, NotificationSuppression, NotificationThread,
};
pub use preferences::NativeDialogLocale;
#[cfg(target_os = "linux")]
pub use preferences::TrayPreferences;
#[cfg(target_os = "linux")]
mod tray_unread;
mod cache_file;
mod cache_read;
#[cfg(target_os = "linux")]
mod cache_storage;
#[cfg(target_os = "linux")]
pub use cache_storage::CacheFolder;
mod cached_media;
pub use cached_media::{CachedMediaRequest,CachedMediaResponse};
#[cfg(all(target_os="linux",feature="native-media-smoke"))]
pub use cached_media::CachedMediaSmokeAsset;
mod save_file;
#[cfg(target_os = "linux")]
mod download_destination;
mod media;
mod album;
pub use media::{SaveDialog, SaveDialogCallback, SaveDialogError};
#[cfg(target_os = "linux")]
mod ingress_fs;
#[cfg(target_os = "linux")]
mod ingress;
#[cfg(not(target_os = "linux"))]
#[path = "ingress_unsupported.rs"]
mod ingress;
#[cfg(target_os = "linux")]
mod native_file_drop;
#[cfg(target_os = "linux")]
pub use native_file_drop::{NativeDropBounds, NativeDropNotice, NativePasteActivation, NativePasteContext, NativePastePoint};
mod file_dialog;
pub use file_dialog::{FolderDialog, OpenFileDialog};
#[cfg(target_os = "linux")]
mod database_backup;
mod file_import_origin;
pub use file_import_origin::FileImportOrigin;
mod events;
mod projection;
mod service_timeline;
mod wire;

type DirectoryLifetime = (Arc<DataDirectoryLock>, Option<Arc<TempDir>>);

use ch_core::{
    history::{History, HistoryConfig},
    host::MemorySecretStore,
    outbox::{Outbox, OutboxPolicy},
    runtime::{Core, CoreConfig, DataDirectoryLock, NewAccount, default_data_dir},
    secrets::KeyringSecretStore,
};
pub use events::Invalidation;
use events::Steps;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, Weak},
};
use tempfile::TempDir;
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;
use wire::{Failure, Request};

/// Original-raw closed photo request admission for the development transport.
/// This pure parser grants no selection, source, preview or mutation authority.
#[doc(hidden)]
pub fn valid_group_photo_transport_frame(raw:&str)->bool {wire::valid_group_photo_transport_frame(raw)}

/// Original synchronous socket/direct admission. This is never serialized or
/// accepted from a renderer; it retains original transport scope/classification
/// and deduplicated observation notices.
#[doc(hidden)]
#[derive(Clone)]
pub struct RequestAdmission {
    notified:Arc<Mutex<std::collections::BTreeSet<(String,String)>>>,
    pinned_notified:Arc<Mutex<std::collections::BTreeSet<String>>>,
    folder_rules_notified:Arc<Mutex<std::collections::BTreeSet<String>>>,
    account_sign_out_notified:Arc<Mutex<std::collections::BTreeSet<String>>>,
    started:std::time::Instant,
    transport_origin:Option<TransportAdmission>,
    import_origin:Option<FileImportOrigin>,
}
#[derive(Clone)]
struct TransportAdmission {
    authority_neutral:bool,
    sign_out_scope:Option<Option<String>>,
    scope:Option<Option<String>>,
}
impl RequestAdmission {
    fn new()->Self {Self {notified:Arc::default(),pinned_notified:Arc::default(),folder_rules_notified:Arc::default(),account_sign_out_notified:Arc::default(),started:std::time::Instant::now(),transport_origin:None,import_origin:None}}
    #[doc(hidden)]
    pub fn with_import_origin(mut self, origin: Option<FileImportOrigin>) -> Self {
        self.import_origin = origin;
        self
    }
    fn notify_account_sign_out(&self,changes:&broadcast::Sender<Invalidation>,account:&str) {
        if self.account_sign_out_notified.lock().unwrap_or_else(|e|e.into_inner()).insert(account.to_owned()) {let _=changes.send(Invalidation::AccountSignOutInvalidated {account_id:account.into()});}
    }
    fn notify_folder_rules(&self,changes:&broadcast::Sender<Invalidation>,account:&str) {
        if self.folder_rules_notified.lock().unwrap_or_else(|e|e.into_inner()).insert(account.to_owned()) {let _=changes.send(Invalidation::FolderRulesInvalidated {account_id:account.into()});}
    }
    fn notify_pinned(&self,changes:&broadcast::Sender<Invalidation>,account:&str) {
        if self.pinned_notified.lock().unwrap_or_else(|e|e.into_inner()).insert(account.to_owned()) {let _=changes.send(Invalidation::PinnedOrderInvalidated {account_id:account.into()});}
    }
    fn notify(&self,changes:&broadcast::Sender<Invalidation>,thread:&wire::Thread) {
        let mut sent=self.notified.lock().unwrap_or_else(|e|e.into_inner());
        if sent.insert((thread.account_id.clone(),thread.chat_id.clone())) {
            let _=changes.send(Invalidation::ChatInvalidated {account_id:thread.account_id.clone(),chat_id:thread.chat_id.clone()});
        }
    }
}
pub struct App {
    core: Arc<Core>,
    media: Arc<media::MediaJobs>,
    cached_media: Arc<cached_media::Service>,
    #[cfg(target_os = "linux")]
    cache_storage: Arc<cache_storage::Service>,
    ingress: Arc<ingress::Service>,
    #[cfg(target_os = "linux")]
    folder_dialog: Option<Arc<dyn FolderDialog>>,
    reactions: Arc<reactions::Service>,
    chat_flags: Arc<chat_flags::Service>,
    text_admissions: Arc<text_admission::Service>,
    draft_sync: Arc<tokio::sync::Mutex<()>>,
    pinned:Arc<pinned::Service>,
    preferences:Arc<preferences::Service>,
    relationship_keys:relationship::TargetKeys,
    ghost_transition: tokio::sync::Mutex<()>,
    #[cfg(target_os="linux")]
    notification_suppression:NotificationSuppression,
    #[cfg(target_os="linux")]
    notification_open:Mutex<Option<notifications::PendingNotificationOpen>>,
    app_lock:Arc<app_lock::Service>,
    #[cfg(target_os = "linux")]
    database_backup_slot: Arc<tokio::sync::Semaphore>,
    #[cfg(target_os = "linux")]
    native_file_drop: Arc<native_file_drop::NativeDrops>,
    renderer_changes:broadcast::Sender<Invalidation>,
    history: History,
    db: Arc<Mutex<ch_db::Db>>,
    outbox: Outbox,
    steps: Steps,
    auth_locks: Mutex<BTreeMap<String, Arc<tokio::sync::Mutex<()>>>>,
    action_locks: Arc<Mutex<BTreeMap<String, Weak<tokio::sync::Mutex<()>>>>>,
    changes: broadcast::Sender<Invalidation>,
    stop: CancellationToken,
    tasks: tokio::sync::Mutex<AppTasks>,
    _lock: Arc<DataDirectoryLock>,
    _demo: Option<Arc<TempDir>>,
}

struct AppTasks {
    pump: Option<tokio::task::JoinHandle<()>>,
    #[cfg(target_os = "linux")]
    cache: Option<tokio::task::JoinHandle<()>>,
    teardown: Option<tokio::task::JoinHandle<()>>,
}

type Startup<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

impl App {
    // Internal purpose entries may be called without a raw transport. Fence
    // sign-out before their argument/support/capacity refusals as well. This
    // grants no replacement authority and emits no synthetic cache event.
    fn admit_sign_out_sibling(&self, account: &str) {
        #[cfg(target_os = "linux")]
        self.chat_flags.invalidate_account_sign_out_internal(
            &self.core,
            ch_protocol::common::is_valid_id(account).then_some(account),
        );
        #[cfg(not(target_os = "linux"))]
        let _ = account;
    }
    pub async fn desktop(builtin_plugins: PathBuf) -> Startup<Self> {
        let data =
            default_data_dir().ok_or_else(|| io::Error::other("no application data directory"))?;
        let mut config = CoreConfig::new(data, Arc::new(KeyringSecretStore::open().await?));
        config.builtin_plugins_dir = Some(builtin_plugins);
        Self::open(config, None).await
    }

    /// The demo exposes only the fake manifest. All writes and secrets are disposable.
    pub async fn demo(repo: &Path) -> Startup<Self> {
        let root = repo.canonicalize()?;
        let temp = tempfile::Builder::new()
            .prefix("contact-hub-demo-")
            .tempdir()?;
        let dir = temp.path().join("plugins/fake");
        std::fs::create_dir_all(&dir)?;
        let fake = root.join("plugins/fake");
        let sdk = root.join("sdk/python/src");
        if !sdk.join("contact_hub_sdk").is_dir() || !fake.join("fake_plugin").is_dir() {
            return Err(io::Error::other(
                "expected the rebuild source tree with the fake plugin and SDK",
            )
            .into());
        }
        let mut manifest: Value =
            serde_json::from_slice(&std::fs::read(fake.join("plugin.json"))?)?;
        if manifest["id"] != "fake" {
            return Err(io::Error::other("invalid fake manifest").into());
        }
        manifest["entry"] = json!(["python3", "-B", "-s", "-m", "fake_plugin"]);
        std::fs::write(dir.join("plugin.json"), serde_json::to_vec(&manifest)?)?;
        std::fs::copy(fake.join("icon.svg"), dir.join("icon.svg"))?;
        let mut config = CoreConfig::new(
            temp.path().to_path_buf(),
            Arc::new(MemorySecretStore::new()),
        );
        let python_path = std::env::join_paths([fake, sdk])?
            .into_string()
            .map_err(|_| io::Error::other("invalid plugin path"))?;
        config.host.env.insert("PYTHONPATH".into(), python_path);
        config.host.env.insert(
            "CH_DATA_DIR".into(),
            temp.path().to_string_lossy().into_owned(),
        );
        for key in [
            "XDG_CONFIG_HOME",
            "XDG_DATA_HOME",
            "XDG_CACHE_HOME",
            "XDG_STATE_HOME",
            "XDG_RUNTIME_DIR",
        ] {
            let dir = temp.path().join(key);
            std::fs::create_dir(&dir)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
            }
            config
                .host
                .env
                .insert(key.into(), dir.to_string_lossy().into_owned());
        }
        let account = NewAccount::new("fake")
            .label("Demo")
            .settings(json!({"start_state":"connected","seed":7}));
        startup::open(config, Some(temp), Some(account), #[cfg(test)] None).await
    }

    async fn open(config: CoreConfig, demo: Option<TempDir>) -> Startup<Self> {
        startup::open(config, demo, None, #[cfg(test)] None).await
    }

    async fn assemble(core: Arc<Core>, directory: DirectoryLifetime) -> Startup<Self> {
        let c = core.clone();
        let initialization_directory = directory.clone();
        let (db, ghost) = tokio::task::spawn_blocking(move || -> Startup<_> {
            let _directory = initialization_directory;
            let db = c.open_db()?;
            // Fail closed on a malformed stored preference until the user can save it again.
            let ghost = ch_db::get_setting::<bool>(db.conn(), ghost_mode::KEY).unwrap_or(Some(true));
            Ok((db, ghost))
        })
        .await??;
        if let Some(enabled) = ghost {
            core.host().set_ghost_mode(enabled).await;
        }
        #[cfg(target_os = "linux")]
        let notification_suppression = {
            let gate = NotificationSuppression::default();
            gate.set_ghost(core.host().ghost_mode());
            gate
        };
        let history = History::from_core(&core, HistoryConfig::default());
        let outbox = Outbox::for_core(&core, OutboxPolicy::default());
        let (changes, _) = broadcast::channel(256);
        let steps = Steps::default();
        let stop = CancellationToken::new();
        let db = Arc::new(Mutex::new(db));
        let preferences=preferences::Service::new(core.clone(),db.clone(),directory.clone(),changes.clone());
        let media = media::MediaJobs::new(core.clone(), db.clone(), changes.clone(), directory.clone(),
            #[cfg(target_os = "linux")] preferences.clone())?;
        let cached_media=cached_media::Service::new(core.clone(),db.clone(),directory.clone(),history.clone());
        #[cfg(target_os = "linux")]
        let cache_storage = cache_storage::Service::new(
            core.clone(), directory.clone(), changes.clone(), stop.clone(), media.cache_dirty.clone(),
            cached_media.avatar_producers.clone(),
        );
        let reactions = Arc::new(reactions::Service::new()?);
        let ingress = ingress::Service::new(core.clone(), db.clone(), outbox.clone(), changes.clone()).await?;
        let chat_flags = Arc::new(chat_flags::Service::new(changes.clone())?);
        let text_admissions = text_admission::Service::new(core.clone(), db.clone(), outbox.clone(), changes.clone(), directory.clone());
        let sticker_ready=ch_core::sticker_sends::recover(&core).await;
        let pinned=pinned::Service::new(core.clone(),db.clone(),directory.clone(),history.clone(),text_admissions.clone(),sticker_ready,(changes.clone(),cached_media.clone(),&chat_flags));
        #[cfg(target_os = "linux")]
        let native_file_drop = Arc::new(native_file_drop::NativeDrops::default());
        let app_lock=app_lock::Service::new(db.clone(),changes.clone(),cached_media.clone(),stop.clone(),
            #[cfg(target_os="linux")]
            notification_suppression.clone(),
            #[cfg(target_os="linux")]
            native_file_drop.clone(),
        )
            .map_err(|_|io::Error::other("Could not load application lock settings"))?;
        let (renderer_changes,_) = broadcast::channel(256);
        let mut renderer_source=changes.subscribe();
        let renderer_sink=renderer_changes.clone();
        let renderer_lock=Arc::downgrade(&app_lock);
        let renderer_stop=stop.clone();
        tokio::spawn(async move {
            let mut reset_through = None;
            loop {
                let event=tokio::select! { _=renderer_stop.cancelled()=>break, event=renderer_source.recv()=>event };
                let mut event=match event {Ok(event)=>event,Err(broadcast::error::RecvError::Lagged(_))=>Invalidation::Reset,Err(_)=>break};
                let Some(lock)=renderer_lock.upgrade() else {break;};
                if matches!(event, Invalidation::AppLockChanged | Invalidation::Reset | Invalidation::StorageUnavailable) {
                    reset_through = Some(std::time::Instant::now());
                }
                if lock.is_locked()&&!matches!(event,Invalidation::AppLockChanged|Invalidation::Reset) {continue;}
                if !event.fresh_incoming(reset_through) {continue;}
                event.redact_stale_activity_actor();
                let _=renderer_sink.send(event);
            }
        });
        // Corrupt/future appearance data must not prevent opening the application.
        // The authoritative UI read still fails; native titles retain safe EN defaults.
        let _=preferences.get().await;
        let pump = tokio::spawn(events::pump(
            core.clone(),
            core.subscribe(),
            outbox.subscribe(),
            steps.clone(),
            media.clone(),
            reactions.clone(),
            ingress.clone(),
            pinned.clone(),
            changes.clone(),
            stop.clone(),
        ));
        #[cfg(target_os = "linux")]
        let cache_worker = tokio::spawn(cache_storage.clone().run(media.downloads.clone()));
        let app = Self {
            core,
            text_admissions,
            draft_sync: Arc::new(tokio::sync::Mutex::new(())),
            pinned,
            preferences,
            relationship_keys:relationship::TargetKeys::default(),
            ghost_transition: tokio::sync::Mutex::new(()),
            #[cfg(target_os="linux")]
            notification_suppression,
            #[cfg(target_os="linux")]
            notification_open:Mutex::default(),
            app_lock,
            #[cfg(target_os = "linux")]
            database_backup_slot: Arc::new(tokio::sync::Semaphore::new(1)),
            #[cfg(target_os = "linux")]
            native_file_drop,
            renderer_changes,
            ingress,
            #[cfg(target_os = "linux")]
            folder_dialog: None,
            media,
            cached_media,
            #[cfg(target_os = "linux")]
            cache_storage,
            reactions,
            chat_flags,
            history,
            outbox,
            db,
            steps,
            auth_locks: Mutex::default(),
            action_locks: Arc::default(),
            changes,
            stop,
            tasks: tokio::sync::Mutex::new(AppTasks { pump: Some(pump), teardown: None,
                #[cfg(target_os = "linux")] cache: Some(cache_worker), }),
            _lock: directory.0,
            _demo: directory.1,
        };
        Ok(app)
    }

    /// Install the native open chooser before sharing the application with clients.
    pub fn set_open_file_dialog(&mut self, provider: Arc<dyn OpenFileDialog>) {
        self.ingress.install(provider);
    }

    /// Install the shared native folder chooser before handing the App to clients.
    #[cfg(target_os = "linux")]
    pub fn set_folder_dialog(&mut self, provider: Arc<dyn FolderDialog>) {
        self.folder_dialog = Some(provider);
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn folder_dialog(&self) -> Option<Arc<dyn FolderDialog>> {
        self.folder_dialog.clone()
    }

    pub fn shutdown_signal(&self) -> CancellationToken {
        self.stop.child_token()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Invalidation> {
        let receiver=self.changes.subscribe();
        if self.core.storage_failed() {let _=self.changes.send(Invalidation::StorageUnavailable);}
        receiver
    }

    /// Redacted notifications for renderer transports; internal consumers retain
    /// original Core invalidations while synchronization continues.
    pub fn subscribe_renderer(&self) -> broadcast::Receiver<Invalidation> {self.renderer_changes.subscribe()}

    pub async fn request(&self, value: Value) -> Value {
        if app_lock::is_control(&value) {return self.app_lock_request(value).await;}
        if self.app_lock.is_locked() && !app_lock::is_control(&value) {return Failure::Locked.reply();}
        if wire::account_sign_out_method(&value)||wire::folder_rules_method(&value)||wire::pinned_order_method(&value)||wire::clear_method(&value)||wire::own_profile_method(&value)||wire::leave_method(&value)||value.is_string() {
            let admission=RequestAdmission::new();
            if let Some(raw)=value.as_str() {self.admit_account_sign_out_raw(raw,&admission);self.admit_folder_rules_raw(raw,&admission);self.admit_pinned_raw(raw,&admission);self.admit_leave_raw(raw,&admission);}
            else if let Ok(raw)=serde_json::to_string(&value) {self.admit_account_sign_out_raw(&raw,&admission);self.admit_folder_rules_raw(&raw,&admission);self.admit_pinned_raw(&raw,&admission);self.admit_leave_raw(&raw,&admission);}
            if wire::account_sign_out_method(&value)&&value["method"]=="signOutAccount" {self.chat_flags.invalidate_account_sign_out_account(&self.core,value["params"]["accountId"].as_str(),None,&admission);}
            if wire::folder_rules_method(&value)&&value["method"]=="setChatFolderRules" {self.chat_flags.invalidate_folder_rules_account(&self.core,value["params"]["accountId"].as_str(),None,&admission);}
            if wire::pinned_order_method(&value)&&value["method"]=="reorderPinnedChats" {self.chat_flags.invalidate_pinned_account(&self.core,value["params"]["accountId"].as_str(),None,&admission);}
            if !value.as_str().is_some_and(wire::leave_lookup_raw)&&!value.get("method").and_then(Value::as_str).is_some_and(wire::pure_authority_name) {self.chat_flags.invalidate_clear_account(None);}
            return Failure::Invalid.reply();
        }
        self.request_with_creation_liveness(value,CancellationToken::new()).await
    }

    /// Trusted transport liveness for creation and all three join-family requests.
    /// Not a wire parameter or authority: cancellation can only veto work/adoption.
    /// Underlying admitted Host/Native/DB jobs retain their existing drain owners.
    pub async fn request_with_creation_liveness(&self,value:Value,caller:CancellationToken)->Value {
        if app_lock::is_control(&value) {return self.app_lock_request(value).await;}
        if self.app_lock.is_locked() && !app_lock::is_control(&value) {return Failure::Locked.reply();}
        let admission=RequestAdmission::new();
        if let Some(raw)=value.as_str() {self.admit_account_sign_out_raw(raw,&admission);self.admit_folder_rules_raw(raw,&admission);self.admit_pinned_raw(raw,&admission);self.admit_leave_raw(raw,&admission);} else {if let Ok(raw)=serde_json::to_string(&value) {self.admit_account_sign_out_raw(&raw,&admission);self.admit_folder_rules_raw(&raw,&admission);self.admit_pinned_raw(&raw,&admission);}self.admit_leave_value(&value,&admission);}
        self.request_with_admitted_liveness(value,caller,admission).await
    }
    #[doc(hidden)]
    pub async fn request_with_admitted_liveness(&self,value:Value,caller:CancellationToken,admission:RequestAdmission)->Value {
        if self.app_lock.is_locked() && !app_lock::is_control(&value) {return Failure::Locked.reply();}
        if let Some(raw)=value.as_str() {
            if wire::raw_value(raw).ok().is_some_and(|value|wire::account_sign_out_method(&value)) {return self.account_sign_out_request_with_liveness(raw,caller,admission).await;}
            if wire::raw_value(raw).ok().is_some_and(|value|wire::folder_rules_method(&value)) {return self.folder_rules_request_with_liveness(raw,caller,admission).await;}
            if wire::raw_value(raw).ok().is_some_and(|value|wire::pinned_order_method(&value)) {return self.pinned_order_request_with_liveness(raw,caller,admission).await;}
            if wire::raw_value(raw).ok().is_some_and(|value|wire::leave_method(&value)) {return self.chat_leave_request_with_liveness(raw,caller,admission).await;}
            if wire::raw_value(raw).ok().is_some_and(|value|wire::own_profile_method(&value)) {return self.own_profile_request_with_liveness(raw,caller).await;}
            return self.clear_history_request_with_liveness(raw,caller).await;
        }
        if app_lock::is_control(&value) {return self.app_lock_request(value).await;}
        let privacy=match self.app_lock.access().await {Ok(lease)=>lease,Err(error)=>return error.reply()};
        if wire::account_sign_out_method(&value)||wire::folder_rules_method(&value)||wire::pinned_order_method(&value)||wire::clear_method(&value)||wire::own_profile_method(&value)||wire::leave_method(&value) {
            if value["method"]=="signOutAccount" {
                self.chat_flags.invalidate_account_sign_out_account(&self.core,value["params"]["accountId"].as_str(),None,&admission);
            }
            if value["method"]=="setChatFolderRules" {
                self.chat_flags.invalidate_folder_rules_account(&self.core,value["params"]["accountId"].as_str(),None,&admission);
            }
            if value["method"]=="reorderPinnedChats" {
                self.chat_flags.invalidate_pinned_account(&self.core,value["params"]["accountId"].as_str(),None,&admission);
            }
            return Failure::Invalid.reply();
        }
        self.admit_own_external_value(&value);
        if let Some(account)=wire::clear_sibling_scope(&value) {self.chat_flags.invalidate_clear_account(account.as_deref());}
        let group_account=wire::group_action_account(&value);
        let joining=matches!(value.get("method").and_then(Value::as_str),Some("reviewGroupJoin"|"joinGroupByLink"));
        let invalidate=|| {if let Some(account)=&group_account {
            if joining {self.chat_flags.invalidate_group_account(account);} else {self.chat_flags.invalidate_creation_account(account);}
        }};
        let upload=matches!(value.get("method").and_then(Value::as_str),Some("uploadGroupPhoto"|"createGroup"|"joinGroupByLink"));
        let failure=|error:Failure| {let mut reply=error.reply();if upload {reply["error"]["retrySafe"]=json!(false);}reply};
        let Ok(request) = serde_json::from_value::<Request>(value) else {
            invalidate();return failure(Failure::Invalid);
        };
        if self.core.storage_failed() {invalidate();return failure(Failure::StorageUnavailable);}
        if self.stop.is_cancelled() {
            invalidate();return failure(Failure::Unavailable);
        }
        let result = match request {
            Request::ChooseChatNotificationSound { thread, expected_revision } => {
                drop(privacy);
                self.choose_chat_notification_sound(
                    thread, expected_revision, caller, admission.import_origin.clone(),
                ).await
            }
            Request::ChooseChatWallpaper { thread, expected_revision } => {
                drop(privacy);
                self.choose_chat_wallpaper(thread, expected_revision, caller, admission.import_origin.clone()).await
            }
            #[cfg(target_os = "linux")]
            Request::ChooseDownloadFolder {} => {
                drop(privacy);
                self.choose_download_folder(caller, admission.import_origin.clone()).await
            }
            request => self.dispatch(request, caller, &admission).await,
        };
        match result {
            Ok(value) => json!({"ok":true,"value":value}),
            Err(e) => {invalidate();failure(e)},
        }
    }

    pub async fn shutdown(&self) {
        #[cfg(target_os = "linux")]
        self.notification_suppression.close();
        let mut tasks = self.tasks.lock().await;
        if let Some(pump) = tasks.pump.take() {
            self.stop.cancel();
            self.ingress.close();
            #[cfg(target_os = "linux")]
            self.native_file_drop.clear(false);
            self.media.close();
            self.cached_media.close();
            self.reactions.close();
            self.chat_flags.close();
            self.history.close();
            self.text_admissions.close();
            self.pinned.close();
            self.preferences.close();
            let cached_media=self.cached_media.clone();
            let pinned=self.pinned.clone();
            let preferences=self.preferences.clone();
            let text_admissions = self.text_admissions.clone();
            let chat_flags = self.chat_flags.clone();
            let history = self.history.clone();
            let (ingress, outbox, core) = (self.ingress.clone(), self.outbox.clone(), self.core.clone());
            let directory = (self._lock.clone(), self._demo.clone());
            #[cfg(target_os = "linux")]
            let cache = tasks.cache.take();
            // Teardown owns the directory and all drains. Cancelling any waiter
            // leaves the same task running; another caller joins its completion.
            tasks.teardown = Some(tokio::spawn(async move {
                let _directory = directory;
                ingress.drain().await;
                text_admissions.drain().await;
                cached_media.drain().await;
                // Local metadata/FD workers settle before Core closes. A retained
                // malformed profile supporting read may still own the SAME slot
                // until Host process exit; do not wait for that before initiating
                // Core's autostart-stop + actual Host process drain.
                pinned.drain_jobs().await;
                preferences.drain().await;
                #[cfg(target_os = "linux")]
                if let Some(cache) = cache { let _ = cache.await; }
                history.drain().await;
                outbox.shutdown().await;
                core.shutdown().await;
                pinned.drain().await;
                chat_flags.drain().await;
                let _ = pump.await;
            }));
        }
        if let Some(task) = tasks.teardown.as_mut() {
            let _ = task.await;
            tasks.teardown = None;
        }
    }
}

/// Validate original creation frames before generic Value decoding; unrelated methods retain their policy.
pub fn valid_group_create_transport_frame(raw:&str)->bool {wire::valid_group_create_transport_frame(raw)}

/// Reject duplicate or nonclosed original join frames before generic Value decoding.
pub fn valid_group_join_transport_frame(raw:&str)->bool {wire::valid_group_join_transport_frame(raw)}

/// Dedicated Tauri seam receives raw JSON inside a string, before duplicate keys
/// can collapse into the generic IPC Value. Only the three closed operations fit.
impl App {
    pub async fn clear_history_request(&self,raw:String)->Value {
        if self.app_lock.is_locked() {return Failure::Locked.reply();}
        let admission=RequestAdmission::new();self.admit_account_sign_out_raw(&raw,&admission);self.admit_folder_rules_raw(&raw,&admission);self.admit_pinned_raw(&raw,&admission);self.admit_leave_raw(&raw,&admission);
        self.clear_history_request_with_liveness(&raw,CancellationToken::new()).await
    }
    async fn clear_history_request_with_liveness(&self,raw:&str,caller:CancellationToken)->Value {
        let _privacy=match self.app_lock.access().await {Ok(lease)=>lease,Err(error)=>return error.reply()};
        let request=match wire::parse_clear_history(raw) {Ok(v)=>v,Err(e)=>{
            if !wire::leave_lookup_raw(raw) {self.chat_flags.invalidate_clear_account(None);}return e.reply();
        }};
        let request=match request {
            #[cfg(target_os="linux")] Request::ClearHistoryStatus {attempt}=>return match self.clear_history_status(attempt) {Ok(value)=>json!({"ok":true,"value":value}),Err(e)=>e.reply()},
            request=>request,
        };
        if self.core.storage_failed() {return Failure::StorageUnavailable.reply();}
        if self.stop.is_cancelled() {return Failure::Unavailable.reply();}
        match self.dispatch(request,caller,&RequestAdmission::new()).await {Ok(v)=>json!({"ok":true,"value":v}),Err(e)=>e.reply()}
    }
}
#[doc(hidden)]
pub fn valid_clear_history_transport_frame(raw:&str)->bool {wire::valid_clear_history_transport_frame(raw)}

#[doc(hidden)]
pub fn valid_forward_batch_transport_frame(raw: &str) -> bool {
    wire::valid_forward_batch_transport_frame(raw)
}

impl App {
    /// Synchronous raw socket admission, before frame/params validation or awaits.
    /// Duplicate/alias/unresolved scopes conservatively revoke all App proofs.
    pub fn admit_transport_frame(&self,raw:&str)->RequestAdmission {
        self.admit_transport_frame_reused(raw,None)
    }
    #[doc(hidden)]
    pub fn admit_transport_frame_reused(&self,raw:&str,previous:Option<&RequestAdmission>)->RequestAdmission {
        if self.app_lock.is_locked() {return RequestAdmission::new();}
        if let Some(original)=previous {
            // Rejection is still the SAME original ingress, not a fresh unknown
            // request. Never rediscover purity or widen a known scope from the
            // transport's empty failure sentinel or current mutable authorities.
            let admission=original.clone();
            if original.transport_origin.as_ref().is_some_and(|origin|origin.authority_neutral) {return admission;}
            let account=original.transport_origin.as_ref().and_then(|origin|origin.scope.as_ref()).and_then(|scope|scope.as_deref());
            let sign_out_account=original.transport_origin.as_ref().and_then(|origin|origin.sign_out_scope.as_ref()).and_then(|scope|scope.as_deref());
            self.chat_flags.invalidate_account_sign_out_account(&self.core,sign_out_account,None,&admission);
            self.chat_flags.invalidate_folder_rules_account(&self.core,account,None,&admission);
            self.chat_flags.invalidate_pinned_account(&self.core,account,None,&admission);
            self.chat_flags.invalidate_leave_account(account,None,&admission,None);
            self.pinned.invalidate_own_profile_external(account,None);
            self.chat_flags.invalidate_clear_account(account);
            return admission;
        }
        let mut admission=RequestAdmission::new();
        admission.transport_origin=Some(TransportAdmission {
            authority_neutral:wire::retained_lookup_raw(raw)||wire::local_chat_notification_raw(raw)||wire::local_chat_wallpaper_raw(raw)||wire::local_folders_raw(raw),
            sign_out_scope:wire::account_sign_out_raw_scope(raw),
            scope:wire::pinned_order_raw_scope(raw),
        });
        self.admit_account_sign_out_raw(raw,&admission);self.admit_folder_rules_raw(raw,&admission);self.admit_pinned_raw(raw,&admission);
        self.admit_leave_raw(raw,&admission);
        match wire::raw_value(raw) {
            Ok(value)=>self.admit_raw_value(&value["request"]),
            Err(_)=>if !wire::leave_lookup_raw(raw) {self.chat_flags.invalidate_clear_account(None);},
        }
        admission
    }
    fn admit_own_external_value(&self,value:&Value) {
        if matches!(value.get("method").and_then(Value::as_str),Some("getOwnProfile"|"getSenderProfile"|"getMentionProfile"|"lookupUsername"|"lookupPhone"|"listCommonChats"|"listProfileStories"|"openProfileStory"|"listBlockedUsers"|"setUserBlocked"|"setContact")) {
            let account=value["params"]["accountId"].as_str().or_else(||value["params"]["thread"]["accountId"].as_str());
            self.pinned.invalidate_own_profile_external(account,value["params"]["userId"].as_str());
        }
    }
    fn admit_raw_value(&self,value:&Value) {
        self.admit_own_external_value(value);
        if value.get("method").and_then(Value::as_str).is_some_and(wire::pure_authority_name) {return;}
        if wire::clear_method(value)&&serde_json::from_value::<Request>(value.clone()).is_err() {self.chat_flags.invalidate_clear_account(None);return;}
        if let Some(account)=wire::clear_sibling_scope(value) {self.chat_flags.invalidate_clear_account(account.as_deref());}
    }
    pub async fn request_raw(&self,raw:String)->Value {
        self.request_raw_with_liveness(raw, CancellationToken::new()).await
    }

    pub async fn request_raw_with_liveness(&self, raw: String, caller: CancellationToken) -> Value {
        self.request_raw_from_origin(raw, caller, None).await
    }

    /// The shell owns the original WebView lifetime. Renderer input cannot set it.
    #[doc(hidden)]
    pub async fn request_raw_with_import_origin(&self, raw: String, caller: CancellationToken, origin: FileImportOrigin) -> Value {
        self.request_raw_from_origin(raw, caller, Some(origin)).await
    }

    async fn request_raw_from_origin(&self, raw: String, caller: CancellationToken, origin: Option<FileImportOrigin>) -> Value {
        let raw=zeroize::Zeroizing::new(raw);
        let parsed = match wire::raw_value(&raw) {
            Ok(value) if app_lock::is_control(&value) => return self.app_lock_request(value).await,
            rest => rest,
        };
        if self.app_lock.is_locked() {return Failure::Locked.reply();}
        if wire::file_import_raw_present(&raw)
            && (raw.len() > 128 * 1024 || !parsed.as_ref().is_ok_and(wire::valid_file_import_request))
        {
            return Failure::Invalid.reply();
        }
        if wire::forward_batch_raw_present(&raw)
            && (raw.len() > 128 * 1024 || !parsed.as_ref().is_ok_and(wire::valid_forward_batch_request))
        {
            return Failure::Invalid.reply();
        }
        if parsed.as_ref().is_ok_and(wire::chat_wallpaper_method) && !wire::local_chat_wallpaper_raw(&raw) {
            return Failure::Invalid.reply();
        }
        let admission=RequestAdmission::new().with_import_origin(origin);self.admit_account_sign_out_raw(&raw,&admission);self.admit_folder_rules_raw(&raw,&admission);self.admit_pinned_raw(&raw,&admission);self.admit_leave_raw(&raw,&admission);
        let value=match parsed {Ok(v)=>v,Err(e)=>{if !wire::leave_lookup_raw(&raw) {self.chat_flags.invalidate_clear_account(None);}return e.reply();}};
        if !value.is_object() {self.chat_flags.invalidate_leave_account(None,None,&admission,None);return Failure::Invalid.reply();}
        self.admit_raw_value(&value);
        if wire::account_sign_out_method(&value) {return self.account_sign_out_request_with_liveness(&raw,CancellationToken::new(),admission).await;}
        if wire::folder_rules_method(&value) {return self.folder_rules_request_with_liveness(&raw,CancellationToken::new(),admission).await;}
        if wire::pinned_order_method(&value) {return self.pinned_order_request_with_liveness(&raw,CancellationToken::new(),admission).await;}
        if wire::leave_method(&value) {return self.chat_leave_request_with_liveness(&raw,CancellationToken::new(),admission).await;}
        if wire::own_profile_method(&value) {return self.own_profile_request_with_liveness(&raw,CancellationToken::new()).await;}
        self.request_with_admitted_liveness(value,caller,admission).await
    }
}


#[doc(hidden)]
pub fn valid_chat_notification_sound_transport_frame(raw: &str) -> bool {
    wire::local_chat_notification_raw(raw)
}
#[doc(hidden)]
pub fn valid_chat_wallpaper_transport_frame(raw: &str) -> bool {
    wire::local_chat_wallpaper_raw(raw)
}
#[doc(hidden)]
pub fn valid_file_import_transport_frame(raw:&str)->bool {wire::valid_file_import_transport_frame(raw)}
#[doc(hidden)]
pub fn valid_scheduled_text_transport_frame(raw: &str) -> bool {
    wire::valid_scheduled_text_transport_frame(raw)
}
#[doc(hidden)]
pub fn valid_unread_attention_transport_frame(raw: &str) -> bool {
    wire::valid_unread_attention_transport_frame(raw)
}
#[doc(hidden)]
pub fn valid_service_pin_transport_frame(raw: &str) -> bool {
    wire::valid_service_pin_transport_frame(raw)
}
#[doc(hidden)]
pub fn valid_channel_comment_transport_frame(raw: &str) -> bool {
    wire::valid_channel_comment_transport_frame(raw)
}

#[doc(hidden)]
pub fn valid_own_profile_transport_frame(raw:&str)->bool {wire::valid_own_profile_transport_frame(raw)}
impl App {
    async fn own_profile_request_with_liveness(&self,raw:&str,caller:CancellationToken)->Value {
        let _privacy=match self.app_lock.access().await {Ok(lease)=>lease,Err(error)=>return error.reply()};
        let request=match wire::parse_own_profile(raw) {Ok(request)=>request,Err(error)=>{
            if let Ok(value)=wire::raw_value(raw)&&!matches!(value.get("method").and_then(Value::as_str),Some("ownProfileUpdateStatus"|"discardOwnProfileUpdate")) {self.pinned.invalidate_own_profile_external(value["params"]["accountId"].as_str(),None);}
            return error.reply();
        }};
        let final_update=matches!(&request,Request::UpdateOwnProfile {..});
        let lookup_only=matches!(&request,Request::OwnProfileUpdateStatus {..}|Request::DiscardOwnProfileUpdate {..});
        let fail=|error:Failure| {let mut reply=error.reply();if final_update {reply["error"]["retrySafe"]=json!(false);}reply};
        if !lookup_only&&self.core.storage_failed() {return fail(Failure::StorageUnavailable);}
        if !lookup_only&&self.stop.is_cancelled() {return fail(Failure::Unavailable);}
        match self.dispatch(request,caller,&RequestAdmission::new()).await {Ok(value)=>json!({"ok":true,"value":value}),Err(error)=>fail(error)}
    }
}

#[doc(hidden)]
pub fn valid_chat_leave_transport_frame(raw:&str)->bool {wire::valid_chat_leave_transport_frame(raw)}
impl App {
    fn admit_leave_raw(&self,raw:&str,admission:&RequestAdmission) {
        if wire::leave_lookup_raw(raw) {return;}
        if matches!(wire::pinned_order_raw_scope(raw),Some(None)) {
            self.chat_flags.invalidate_leave_account(None,None,admission,None);
            self.pinned.invalidate_own_profile_external(None,None);
            self.chat_flags.invalidate_clear_account(None);
        }
        match wire::raw_value(raw) {
            Ok(value)=> {
                let request=if value.get("request").is_some(){&value["request"]}else{&value};
                if request.is_object() {
                    self.admit_leave_value(request,admission);
                    if wire::leave_sibling_scope(request).is_none()&&let Some(account)=wire::pinned_order_raw_scope(raw) {self.chat_flags.invalidate_leave_account(account.as_deref(),None,admission,None);self.pinned.invalidate_own_profile_external(account.as_deref(),None);if request["method"]!="clearHistory" {self.chat_flags.invalidate_clear_account(account.as_deref());}}
                }else{self.chat_flags.invalidate_leave_account(None,None,admission,None);}
            },
            Err(_)=>self.chat_flags.invalidate_leave_account(None,None,admission,None),
        }
    }
    fn admit_leave_value(&self,value:&Value,admission:&RequestAdmission) {
        let Some(account)=wire::leave_sibling_scope(value) else {return;};
        let mut candidates=std::collections::BTreeSet::new();let mut malformed=false;
        for candidate in [value["params"].get("accountId"),value["params"]["thread"].get("accountId")].into_iter().flatten() {
            match candidate.as_str().filter(|id|ch_protocol::common::is_valid_id(id)) {Some(id)=> {candidates.insert(id.to_owned());},None=>malformed=true}
        }
        let account=if malformed||candidates.len()!=1 {None}else{account.filter(|id|candidates.contains(id))};
        let thread=serde_json::from_value::<wire::Thread>(value["params"]["thread"].clone()).ok()
            .filter(|t|t.topic_id.is_none()&&ch_protocol::common::is_valid_id(&t.account_id)&&ch_protocol::common::is_valid_id(&t.chat_id));
        let keep=if value["method"]=="leaveChat"&&serde_json::to_string(value).is_ok_and(|raw|wire::parse_chat_leave(&raw).is_ok()) {value["params"]["context"].as_str()}else{None};
        self.chat_flags.invalidate_leave_account(account.as_deref(),keep,admission,thread.as_ref().filter(|_|wire::leave_method(value)));
        if wire::leave_method(value)||wire::pinned_order_method(value)||wire::folder_rules_method(value)||wire::account_sign_out_method(value) {
            self.pinned.invalidate_own_profile_external(account.as_deref(),None);
            self.chat_flags.invalidate_clear_account(account.as_deref());
        }
    }
    pub async fn chat_leave_request(&self,raw:String)->Value {
        if self.app_lock.is_locked() {return Failure::Locked.reply();}
        let admission=RequestAdmission::new();self.admit_account_sign_out_raw(&raw,&admission);self.admit_folder_rules_raw(&raw,&admission);self.admit_pinned_raw(&raw,&admission);self.admit_leave_raw(&raw,&admission);
        self.chat_leave_request_with_liveness(&raw,CancellationToken::new(),admission).await
    }
    async fn chat_leave_request_with_liveness(&self,raw:&str,caller:CancellationToken,admission:RequestAdmission)->Value {
        let _privacy=match self.app_lock.access().await {Ok(lease)=>lease,Err(error)=>return error.reply()};
        let request=match wire::parse_chat_leave(raw) {Ok(v)=>v,Err(error)=>return error.reply()};
        let lookup=matches!(&request,Request::DiscardChatLeave {..}|Request::ChatLeaveStatus {..});
        let final_write=matches!(&request,Request::LeaveChat {..});
        let failure=|error:Failure| {let mut reply=error.reply();if final_write {reply["error"]["retrySafe"]=json!(false);}reply};
        if !lookup&&self.core.storage_failed() {return failure(Failure::StorageUnavailable);}
        if !lookup&&self.stop.is_cancelled() {return failure(Failure::Unavailable);}
        #[cfg(target_os="linux")]
        let result=match request {
            Request::ReviewChatLeave {thread}=>self.review_chat_leave(thread,caller,admission).await,
            Request::DiscardChatLeave {thread,context}=>self.discard_chat_leave(thread,context),
            Request::LeaveChat {thread,context}=>self.leave_chat(thread,context,caller,admission).await,
            Request::ChatLeaveStatus {attempt}=>self.chat_leave_status(attempt),
            _=>Err(Failure::Invalid),
        };
        #[cfg(not(target_os="linux"))] let result={let _=(request,caller,admission);Err::<Value,_>(Failure::Unsupported)};
        match result {Ok(value)=>json!({"ok":true,"value":value}),Err(error)=>failure(error)}
    }
}

#[doc(hidden)]
pub fn valid_pinned_order_transport_frame(raw:&str)->bool {wire::valid_pinned_order_transport_frame(raw)}
impl App {
    fn admit_pinned_raw(&self,raw:&str,admission:&RequestAdmission) {
        let Some(account)=wire::pinned_order_raw_scope(raw) else {return;};
        let keep=wire::parse_pinned_order(raw).ok().and_then(|request|match request {
            Request::ReorderPinnedChats {account_id,context,..} if account.as_deref()==Some(&account_id)=>Some(context),_=>None,
        }).or_else(|| {
            let value=wire::raw_value(raw).ok()?;
            let request=serde_json::to_string(&value["request"]).ok()?;
            match wire::parse_pinned_order(&request).ok()? {
                Request::ReorderPinnedChats {account_id,context,..} if account.as_deref()==Some(&account_id)=>Some(context),_=>None,
            }
        });
        self.chat_flags.invalidate_pinned_account(&self.core,account.as_deref(),keep.as_deref(),admission);
    }
    async fn pinned_order_request_with_liveness(&self,raw:&str,caller:CancellationToken,admission:RequestAdmission)->Value {
        let _privacy=match self.app_lock.access().await {Ok(lease)=>lease,Err(error)=>return error.reply()};
        let request=match wire::parse_pinned_order(raw) {Ok(v)=>v,Err(error)=>return error.reply()};
        let lookup=matches!(&request,Request::DiscardPinnedOrder {..}|Request::PinnedOrderStatus {..});
        let final_write=matches!(&request,Request::ReorderPinnedChats {..});
        let final_account=match &request {Request::ReorderPinnedChats {account_id,..}=>Some(account_id.clone()),_=>None};
        let failure=|error:Failure| {if let Some(account)=&final_account {self.chat_flags.invalidate_pinned_account(&self.core,Some(account),None,&admission);}let mut reply=error.reply();if final_write {reply["error"]["retrySafe"]=json!(false);}reply};
        if !lookup&&self.core.storage_failed() {return failure(Failure::StorageUnavailable);}
        if !lookup&&self.stop.is_cancelled() {return failure(Failure::Unavailable);}
        let result=match request {
            Request::ReviewPinnedOrder {account_id}=>self.review_pinned_order(account_id,caller,admission.clone()).await,
            Request::DiscardPinnedOrder {account_id,context}=>self.discard_pinned_order(account_id,context),
            Request::ReorderPinnedChats {account_id,context,item_ids}=>self.reorder_pinned_chats(account_id,context,item_ids,caller,admission.clone()).await,
            Request::PinnedOrderStatus {attempt}=>self.pinned_order_status(attempt),
            _=>Err(Failure::Invalid),
        };
        match result {Ok(value)=>json!({"ok":true,"value":value}),Err(error)=>failure(error)}
    }
}

#[doc(hidden)]
pub fn valid_folder_rules_transport_frame(raw:&str)->bool {wire::valid_folder_rules_transport_frame(raw)}
impl App {
    fn admit_folder_rules_raw(&self,raw:&str,admission:&RequestAdmission) {
        let Some(account)=wire::pinned_order_raw_scope(raw) else {return;};
        let value=wire::raw_value(raw).ok();
        let request=value.as_ref().map(|value|if value.get("request").is_some(){&value["request"]}else{value});
        let keep=request.and_then(|request|serde_json::to_string(request).ok())
            .and_then(|raw|wire::parse_folder_rules(&raw).ok()).and_then(|request|match request {
                Request::SetChatFolderRules {account_id,context,..} if account.as_deref()==Some(&account_id)=>Some(context),_=>None,
            });
        self.chat_flags.invalidate_folder_rules_account(&self.core,account.as_deref(),keep.as_deref(),admission);
        if wire::folder_rules_authority_raw(raw) {
            self.pinned.invalidate_folder_management(account.as_deref());
        }
    }
    async fn folder_rules_request_with_liveness(&self,raw:&str,caller:CancellationToken,admission:RequestAdmission)->Value {
        let _privacy=match self.app_lock.access().await {Ok(lease)=>lease,Err(error)=>return error.reply()};
        let request=match wire::parse_folder_rules(raw) {Ok(v)=>v,Err(error)=>return error.reply()};
        let lookup=matches!(&request,Request::DiscardFolderRules {..}|Request::FolderRulesStatus {..});
        let final_account=match &request {Request::SetChatFolderRules {account_id,..}=>Some(account_id.clone()),_=>None};
        let failure=|error:Failure| {
            if let Some(account)=&final_account {self.chat_flags.invalidate_folder_rules_account(&self.core,Some(account),None,&admission);}
            let mut reply=error.reply();if final_account.is_some() {reply["error"]["retrySafe"]=json!(false);}reply
        };
        if !lookup&&self.core.storage_failed() {return failure(Failure::StorageUnavailable);}
        if !lookup&&self.stop.is_cancelled() {return failure(Failure::Unavailable);}
        let result=match request {
            Request::ReviewFolderRules {account_id,folder_id}=>self.review_folder_rules(account_id,folder_id,caller,admission.clone()).await,
            Request::DiscardFolderRules {account_id,context}=>self.discard_folder_rules(account_id,context),
            Request::SetChatFolderRules {account_id,context,changes}=>self.set_chat_folder_rules(account_id,context,changes,caller,admission.clone()).await,
            Request::FolderRulesStatus {attempt}=>self.folder_rules_status(attempt),
            _=>Err(Failure::Invalid),
        };
        match result {Ok(value)=>json!({"ok":true,"value":value}),Err(error)=>failure(error)}
    }
}

#[doc(hidden)]
pub fn valid_account_sign_out_transport_frame(raw:&str)->bool {wire::valid_account_sign_out_transport_frame(raw)}
impl App {
    fn admit_account_sign_out_raw(&self,raw:&str,admission:&RequestAdmission) {
        let Some(account)=wire::account_sign_out_raw_scope(raw) else {return;};
        let value=wire::raw_value(raw).ok();
        let request=value.as_ref().map(|value|if value.get("request").is_some(){&value["request"]}else{value});
        let keep=request.and_then(|request|serde_json::to_string(request).ok())
            .and_then(|raw|wire::parse_account_sign_out(&raw).ok()).and_then(|request|match request {
                Request::SignOutAccount {account_id,context} if account.as_deref()==Some(&account_id)=>Some(context),_=>None,
            });
        self.chat_flags.invalidate_account_sign_out_account(&self.core,account.as_deref(),keep.as_deref(),admission);
    }
    async fn account_sign_out_request_with_liveness(&self,raw:&str,caller:CancellationToken,admission:RequestAdmission)->Value {
        let _privacy=match self.app_lock.access().await {Ok(lease)=>lease,Err(error)=>return error.reply()};
        let request=match wire::parse_account_sign_out(raw) {Ok(v)=>v,Err(error)=>return error.reply()};
        let lookup=matches!(&request,Request::DiscardAccountSignOut {..}|Request::AccountSignOutStatus {..});
        let final_account=match &request {Request::SignOutAccount {account_id,..}=>Some(account_id.clone()),_=>None};
        let failure=|error:Failure| {
            if let Some(account)=&final_account {self.chat_flags.invalidate_account_sign_out_account(&self.core,Some(account),None,&admission);}
            let mut reply=error.reply();if final_account.is_some() {reply["error"]["retrySafe"]=json!(false);}reply
        };
        if !lookup&&self.core.storage_failed() {return failure(Failure::StorageUnavailable);}
        if !lookup&&self.stop.is_cancelled() {return failure(Failure::Unavailable);}
        #[cfg(target_os="linux")]
        let result=match request {
            Request::ReviewAccountSignOut {account_id}=>self.review_account_sign_out(account_id,caller,admission.clone()).await,
            Request::DiscardAccountSignOut {account_id,context}=>self.discard_account_sign_out(account_id,context),
            Request::SignOutAccount {account_id,context}=>self.sign_out_account(account_id,context,caller,admission.clone()).await,
            Request::AccountSignOutStatus {attempt}=>self.account_sign_out_status(attempt),_=>Err(Failure::Invalid),
        };
        #[cfg(not(target_os="linux"))] let result:std::result::Result<Value,Failure>={let _=(request,caller);Err(Failure::Unsupported)};
        match result {Ok(value)=>json!({"ok":true,"value":value}),Err(error)=>failure(error)}
    }
}
