//! Database and indexed-cache backups, reachable exclusively through the native shell.

use crate::{
    App, DirectoryLifetime, FileImportOrigin, Invalidation, SaveDialogCallback, SaveDialogError,
    app_lock,
    cache_file::{CacheFile, CacheFileError, MAX_CACHE_FILE_BYTES},
    cache_storage::archive_file_current,
    file_dialog::chooser_veto,
    save_file::HeldFolder,
    wire::{Failure, Result},
};
use ch_core::{
    runtime::{AccountStorageBinding, Core, DB_FILE},
    secrets::{BackupCredentialAccounts, BackupCredentials, install_backup_credentials},
};
use ch_db::app_lock::ArchivedAppLock;
use ch_db::backup::{
    self, BackupError, SelectedDirectory, SelectedSnapshot,
    archive::{
        CacheCandidate, CacheProducer, CacheSnapshot, ProfileArchiveMembers,
        ProfileCredentialInstaller, ProfileCredentialPayload, SelectedArchive,
    },
};
use futures_util::FutureExt;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet},
    ffi::OsStr,
    fmt::Write,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::sync::{OwnedSemaphorePermit, broadcast, oneshot};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    method: Operation,
    params: Box<serde_json::value::RawValue>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum Operation {
    CreateDatabaseBackup,
    RestoreDatabaseBackup,
    CreateIndexedCacheBackup,
    RestoreIndexedCacheBackup,
    CreateProfileArchive,
    RestoreProfileArchive,
    RestoreProfileArchiveWithSignInData,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ProfileOptions {
    include_cache: bool,
    include_sessions: bool,
    include_credentials: bool,
    #[serde(default, deserialize_with = "crate::wire::only_true")]
    include_app_lock: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SignInReview {
    confirmed: bool,
}

const REVOKED: BackupError = BackupError::Invalid("native backup request revoked");
type ArchivePublication<'a> = Box<dyn FnOnce() -> std::result::Result<(), BackupError> + 'a>;

struct Control {
    caller: CancellationToken,
    cancelled: CancellationToken,
    document: FileImportOrigin,
    stop: CancellationToken,
    app_lock: Arc<app_lock::Service>,
    core: Arc<Core>,
    directory: DirectoryLifetime,
    changes: RefCell<broadcast::Receiver<Invalidation>>,
    veto: Cell<Option<Failure>>,
}

impl Control {
    fn check(&self) -> Result<()> {
        if let Some(error) = self.veto.get() {
            return Err(error);
        }
        let error = if self.stop.is_cancelled()
            || self.caller.is_cancelled()
            || self.cancelled.is_cancelled()
            || self.document.is_closed()
        {
            Some(Failure::Unavailable)
        } else if self.app_lock.is_locked() {
            Some(Failure::Locked)
        } else if self.core.storage_failed() {
            Some(Failure::StorageUnavailable)
        } else {
            chooser_veto(&mut self.changes.borrow_mut()).now_or_never()
        };
        if let Some(error) = error {
            self.veto.set(Some(error));
            return Err(error);
        }
        Ok(())
    }

    fn check_io(&self) -> Result<()> {
        self.check()?;
        self.directory
            .0
            .check_for(self.core.data_dir())
            .map_err(|_| Failure::Conflict)
    }

    fn publish(
        &self,
        commit: Box<dyn FnOnce() -> std::result::Result<(), BackupError> + '_>,
    ) -> std::result::Result<(), BackupError> {
        self.document
            .settle(|| {
                let _privacy = self.app_lock.try_access().map_err(|error| {
                    self.veto.set(Some(error));
                    REVOKED
                })?;
                self.check_io().map_err(|_| REVOKED)?;
                commit()
            })
            .unwrap_or(Err(REVOKED))
    }

    fn archive_check(&self) -> std::result::Result<(), BackupError> {
        self.check().map_err(|_| REVOKED)
    }

    fn copy_cache(
        &self,
        binding: &AccountStorageBinding,
        candidate: &CacheCandidate,
        mut destination: &mut dyn std::io::Write,
    ) -> std::result::Result<bool, BackupError> {
        let current = || {
            !binding.is_revoked()
                && self
                    .core
                    .host()
                    .bundled_cache_writer(candidate.producer.plugin())
        };
        self.archive_check()?;
        if !current() {
            return Ok(false);
        }
        let root = self.core.host().config().cache_dir(&candidate.account);
        let Some(name) = candidate.source.file_name() else {
            return Ok(false);
        };
        if binding.owner().account_id != candidate.account
            || binding.owner().plugin_id != candidate.producer.plugin()
            || binding.owner().created_at != candidate.account_created
            || candidate.source.as_os_str()
                != root
                    .join(candidate.producer.directory())
                    .join(name)
                    .as_os_str()
        {
            return Ok(false);
        }
        let mut file = match CacheFile::open_managed(self.core.data_dir(), &candidate.source) {
            Ok(file) => file,
            Err(
                CacheFileError::Missing
                | CacheFileError::UnsafeFile
                | CacheFileError::Changed
                | CacheFileError::InvalidPath,
            ) => return Ok(false),
            Err(_) => {
                return Err(BackupError::Invalid(
                    "could not validate an indexed cache file",
                ));
            }
        };
        if file.lock_shared().is_err() {
            return Ok(false);
        }
        let current_index = |file: &CacheFile| {
            self.core
                .ingest()
                .try_read_db(|db| archive_file_current(db.conn(), binding.owner(), candidate, file))
                .unwrap_or(false)
        };
        if !current_index(&file) {
            return Ok(false);
        }
        let result = file.copy_to(&mut destination, MAX_CACHE_FILE_BYTES, || {
            !current() || self.archive_check().is_err()
        });
        self.archive_check()?;
        if !current() {
            return Ok(false);
        }
        match result {
            Ok(_) => Ok(current_index(&file)),
            Err(
                CacheFileError::Missing
                | CacheFileError::UnsafeFile
                | CacheFileError::Changed
                | CacheFileError::InvalidPath,
            ) => Ok(false),
            Err(_) => Err(BackupError::Invalid("could not copy an indexed cache file")),
        }
    }

    async fn choose(
        &mut self,
        slot: &Arc<OwnedSemaphorePermit>,
        start: impl FnOnce(SaveDialogCallback),
    ) -> Result<Option<PathBuf>> {
        self.check()?;
        let (send, receive) = oneshot::channel();
        let actual = slot.clone();
        self.document
            .settle(|| {
                let _privacy = self.app_lock.try_access()?;
                self.check()?;
                start(Box::new(move |result| {
                    // A cancelled caller must not release the original reservation
                    // or start a second native request before settlement.
                    drop(actual);
                    let _ = send.send(result);
                }));
                Ok::<(), Failure>(())
            })
            .ok_or(Failure::Unavailable)??;
        let selection = tokio::select! {
            biased;
            _ = self.stop.cancelled() => return Err(Failure::Unavailable),
            _ = self.caller.cancelled() => return Err(Failure::Unavailable),
            _ = self.cancelled.cancelled() => return Err(Failure::Unavailable),
            _ = self.document.closed() => return Err(Failure::Unavailable),
            error = chooser_veto(self.changes.get_mut()) => return Err(error),
            _ = tokio::time::sleep(Duration::from_secs(60)) => return Err(Failure::Unavailable),
            answer = receive => answer.map_err(|_| Failure::Unavailable)?,
        };
        self.check()?;
        selection.map_err(|error| match error {
            SaveDialogError::Internal => Failure::Internal,
            SaveDialogError::Unavailable | SaveDialogError::Uncertain => Failure::Unavailable,
        })
    }

    fn output_directory(&self, path: &Path) -> Result<SelectedDirectory> {
        self.check_io()?;
        let selected = SelectedDirectory::open(path).map_err(backup_failure)?;
        let active = self.private_directory()?;
        if selected.is_within(&active).map_err(backup_failure)? {
            return Err(Failure::Invalid);
        }
        Ok(selected)
    }

    fn archive_output_directory(&self, path: &Path) -> Result<(SelectedDirectory, HeldFolder)> {
        let selected = self.output_directory(path)?;
        let folder =
            HeldFolder::capture(path, &[self.live_directory()?]).map_err(|_| Failure::Invalid)?;
        if folder.identity() != Some(selected.identity().map_err(backup_failure)?) {
            return Err(Failure::Conflict);
        }
        Ok((selected, folder))
    }

    fn private_directory(&self) -> Result<SelectedDirectory> {
        SelectedDirectory::open(&self.live_directory()?).map_err(backup_failure)
    }

    fn live_directory(&self) -> Result<PathBuf> {
        self.check_io()?;
        let root = self
            .core
            .data_dir()
            .canonicalize()
            .map_err(|_| Failure::Conflict)?;
        self.directory
            .0
            .check_for(&root)
            .map_err(|_| Failure::Conflict)?;
        Ok(root)
    }

    fn receipt(&self, result: std::result::Result<(), BackupError>) -> Result<bool> {
        match result {
            Ok(()) => Ok(true),
            Err(BackupError::Published(_)) => Ok(false),
            Err(error) => {
                self.check_io()?;
                Err(backup_failure(error))
            }
        }
    }
}

fn backup_failure(error: BackupError) -> Failure {
    match error {
        BackupError::Invalid(_) => Failure::Invalid,
        BackupError::Io(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            Failure::Conflict
        }
        BackupError::Io(_) => Failure::Unavailable,
        BackupError::Sqlite(_) | BackupError::Database(_) | BackupError::Published(_) => {
            Failure::Internal
        }
    }
}

fn restored_directory_name() -> Result<String> {
    let mut random = [0; 8];
    getrandom::fill(&mut random).map_err(|_| Failure::Internal)?;
    let mut name = String::from("contact-hub-restored-");
    for byte in random {
        write!(&mut name, "{byte:02x}").map_err(|_| Failure::Internal)?;
    }
    Ok(name)
}

impl App {
    /// Dedicated native-only route. Generic renderer and socket requests have
    /// no database backup variants and cannot supply paths or operation flags.
    #[doc(hidden)]
    pub async fn database_backup_request(
        &self,
        raw: String,
        caller: CancellationToken,
        document: FileImportOrigin,
    ) -> Value {
        if raw.len() > 256 {
            return Failure::Invalid.reply();
        }
        let Ok(request) = serde_json::from_str::<Request>(&raw) else {
            return Failure::Invalid.reply();
        };
        let params = request.params.get();
        if !params.starts_with('{') {
            return Failure::Invalid.reply();
        }
        let options = match &request.method {
            Operation::CreateProfileArchive => {
                let Ok(options) = serde_json::from_str::<ProfileOptions>(params) else {
                    return Failure::Invalid.reply();
                };
                Some(options)
            }
            Operation::RestoreProfileArchiveWithSignInData => {
                if !serde_json::from_str::<SignInReview>(params)
                    .is_ok_and(|review| review.confirmed)
                {
                    return Failure::Invalid.reply();
                }
                None
            }
            _ => {
                if !serde_json::from_str::<serde_json::Map<String, Value>>(params)
                    .is_ok_and(|map| map.is_empty())
                {
                    return Failure::Invalid.reply();
                }
                None
            }
        };
        match self
            .database_backup(request.method, options, caller, document)
            .await
        {
            Ok(value) => json!({"ok":true,"value":value}),
            Err(error) => error.reply(),
        }
    }

    async fn database_backup(
        &self,
        method: Operation,
        options: Option<ProfileOptions>,
        caller: CancellationToken,
        document: FileImportOrigin,
    ) -> Result<Value> {
        let cancelled = CancellationToken::new();
        let _dropped = cancelled.clone().drop_guard();
        let mut control = Control {
            caller,
            cancelled,
            document,
            stop: self.stop.clone(),
            app_lock: self.app_lock.clone(),
            core: self.core.clone(),
            directory: (self._lock.clone(), self._demo.clone()),
            changes: RefCell::new(self.changes.subscribe()),
            veto: Cell::new(None),
        };
        {
            let _privacy = self.app_lock.access().await?;
            control.check()?;
        }
        let slot = Arc::new(
            self.database_backup_slot
                .clone()
                .try_acquire_owned()
                .map_err(|_| Failure::Conflict)?,
        );
        let cancelled = || json!({"status":"cancelled"});
        let ingest = self.core.ingest();
        match method {
            Operation::CreateDatabaseBackup => {
                let original = self.core.backup_source().ok_or(Failure::Unsupported)?;
                let chooser = self.media.save_dialog().ok_or(Failure::Unsupported)?;
                let Some(path) = control
                    .choose(&slot, |callback| {
                        chooser.choose("contact-hub-backup.db".into(), callback);
                    })
                    .await?
                else {
                    return Ok(cancelled());
                };
                ingest
                    .with_ingest(move |ingest| {
                        let _slot = slot;
                        let parent =
                            control.output_directory(path.parent().ok_or(Failure::Invalid)?)?;
                        let scratch = control.private_directory()?;
                        let name = path.file_name().ok_or(Failure::Invalid)?;
                        let synced = control.receipt(backup::create_selected(
                            ingest.db().conn(),
                            &original,
                            &scratch,
                            &parent,
                            name,
                            |commit| control.publish(commit),
                        ))?;
                        Ok(json!({"status":"created","directorySynced":synced}))
                    })
                    .await?
            }
            Operation::RestoreDatabaseBackup => {
                let open = self
                    .ingress
                    .open_file_dialog()
                    .ok_or(Failure::Unsupported)?;
                let folder = self.folder_dialog().ok_or(Failure::Unsupported)?;
                let Some(path) = control
                    .choose(&slot, |callback| open.choose_open(callback))
                    .await?
                else {
                    return Ok(cancelled());
                };
                let original_directory = control.directory.clone();
                let live_database = control.core.data_dir().join(DB_FILE);
                let source = ingest
                    .with_metadata(move || {
                        let _directory = original_directory;
                        let source = SelectedSnapshot::open(&path).map_err(backup_failure)?;
                        if source.same_file(&live_database).map_err(backup_failure)? {
                            return Err(Failure::Invalid);
                        }
                        Ok(source)
                    })
                    .await??;
                let Some(path) = control
                    .choose(&slot, |callback| folder.choose_folder(callback))
                    .await?
                else {
                    return Ok(cancelled());
                };
                ingest.with_metadata(move || {
                    let _slot = slot;
                    let parent = control.output_directory(&path)?;
                    let scratch = control.private_directory()?;
                    let name = restored_directory_name()?;
                    let synced = control.receipt(backup::restore_selected(
                        source,
                        &scratch,
                        &parent,
                        OsStr::new(&name),
                        || control.check().map_err(|_| BackupError::Invalid("native backup request revoked")),
                        |commit| control.publish(commit),
                    ))?;
                    Ok(json!({"status":"restored","directoryName":name,"directorySynced":synced}))
                }).await?
            }
            Operation::CreateIndexedCacheBackup | Operation::CreateProfileArchive => {
                let original = self.core.backup_source().ok_or(Failure::Unsupported)?;
                let chooser = self.media.save_dialog().ok_or(Failure::Unsupported)?;
                let Some(path) = control
                    .choose(&slot, |callback| {
                        let filename = if options.is_some() {
                            "contact-hub-profile.chbackup"
                        } else {
                            "contact-hub-cache.chbackup"
                        };
                        chooser.choose(filename.into(), callback)
                    })
                    .await?
                else {
                    return Ok(cancelled());
                };
                let mut bindings = BTreeMap::new();
                for account in self.core.accounts().list().await? {
                    control.check()?;
                    if CacheProducer::from_plugin(&account.plugin_id).is_none()
                        || !self.core.host().bundled_cache_writer(&account.plugin_id)
                    {
                        continue;
                    }
                    let binding = self
                        .core
                        .accounts()
                        .storage_binding_for(&account.account_id)
                        .await?;
                    if binding.owner().created_at != account.created_at
                        || binding.owner().plugin_id != account.plugin_id
                    {
                        return Err(Failure::Conflict);
                    }
                    bindings.insert(account.account_id, binding);
                }
                let snapshot_source = original.clone();
                let ((snapshot, name), (parent, folder), control, slot) = ingest
                    .with_ingest(move |ingest| {
                        let parent = control
                            .archive_output_directory(path.parent().ok_or(Failure::Invalid)?)?;
                        let name = path.file_name().ok_or(Failure::Invalid)?.to_owned();
                        let scratch = control.private_directory()?;
                        let snapshot =
                            CacheSnapshot::capture(ingest.db().conn(), &snapshot_source, scratch);
                        control.check_io()?;
                        Ok::<_, Failure>((
                            (snapshot.map_err(backup_failure)?, name),
                            parent,
                            control,
                            slot,
                        ))
                    })
                    .await??;
                let app_lock = if options.is_some_and(|options| options.include_app_lock) {
                    let verifier = snapshot
                        .read_database(ArchivedAppLock::capture)
                        .map_err(|error| match error {
                            ch_db::Error::Invalid(_) => Failure::Invalid,
                            other => backup_failure(other.into()),
                        })?
                        .ok_or(Failure::Conflict)?;
                    Some(verifier)
                } else {
                    None
                };
                let sensitive = options
                    .filter(|options| options.include_sessions || options.include_credentials);
                let profile_accounts = match sensitive {
                    Some(_) => snapshot.profile_accounts().map_err(backup_failure)?,
                    None => Vec::new(),
                };
                let guard = if sensitive.is_some() {
                    let mut owners = Vec::with_capacity(profile_accounts.len());
                    for account in &profile_accounts {
                        let binding = bindings.get(&account.id).ok_or(Failure::Conflict)?;
                        if binding.owner().created_at != account.created_at
                            || binding.owner().plugin_id != account.producer.plugin()
                        {
                            return Err(Failure::Conflict);
                        }
                        owners.push(binding.observation());
                    }
                    let guard = self.core.accounts().hold_backup_accounts(owners)?;
                    snapshot.read_database(|database| guard.check(database))?;
                    ingest
                        .try_read_db(|db| guard.check(db.conn()))
                        .ok_or(Failure::Conflict)??;
                    Some(guard)
                } else {
                    None
                };
                let credentials = if options.is_some_and(|options| options.include_credentials) {
                    control.check()?;
                    let accounts = snapshot
                        .read_database(BackupCredentialAccounts::from_database)
                        .map_err(|_| Failure::Conflict)?;
                    let owner = guard.as_ref().ok_or(Failure::Conflict)?;
                    let check_source = || {
                        ingest.try_read_db(|db| {
                            original.check_connection(db.conn()).map_err(backup_failure)?;
                            owner.check_credential_source(db.conn()).map_err(|_| Failure::Conflict)
                        }).ok_or(Failure::Conflict)?
                    };
                    check_source()?;
                    let payload = owner
                        .capture_credentials(accounts)
                        .await
                        .map_err(|_| Failure::Unavailable)?;
                    control.check()?;
                    check_source()?;
                    Some(Zeroizing::new(
                        payload.encode().map_err(|_| Failure::Internal)?,
                    ))
                } else {
                    None
                };
                let result = ingest
                    .with_metadata(move || {
                        let _slot = slot;
                        let _readers = control
                            .core
                            .stage_mutations()
                            .read_scope()
                            .map_err(|_| Failure::Conflict)?;
                        let copied = RefCell::new(BTreeSet::new());
                        let check_source = |database: &ch_db::rusqlite::Connection| {
                            original.check_connection(database).map_err(|_| REVOKED)?;
                            if let Some(guard) = &guard {
                                let result = if credentials.is_some() {
                                    guard.check_credential_source(database)
                                } else {
                                    guard.check(database)
                                };
                                result.map_err(|_| REVOKED)?;
                            }
                            Ok::<_, BackupError>(())
                        };
                        let mut sessions = Vec::new();
                        if options.is_some_and(|options| options.include_sessions) {
                            control.core.ingest().try_read_db(|db| check_source(db.conn()))
                                .ok_or(Failure::Conflict)?
                                .map_err(backup_failure)?;
                            for account in profile_accounts {
                                control.check()?;
                                if let Some(session) =
                                    snapshot.capture_session(account).map_err(backup_failure)?
                                {
                                    sessions.push(session);
                                }
                            }
                        }
                        let copy_cache =
                            |candidate: &CacheCandidate, output: &mut dyn std::io::Write| {
                                let Some(binding) = bindings.get(&candidate.account) else {
                                    return Ok(false);
                                };
                                let included = control.copy_cache(binding, candidate, output)?;
                                if included {
                                    copied.borrow_mut().insert(candidate.account.clone());
                                }
                                Ok(included)
                            };
                        let check = || control.archive_check();
                        let publish = |commit: ArchivePublication<'_>| {
                            control.publish(Box::new(|| {
                                folder.validate().map_err(|_| REVOKED)?;
                                for account in copied.borrow().iter() {
                                    let binding = bindings.get(account).ok_or(REVOKED)?;
                                    if binding.is_revoked()
                                        || !control
                                            .core
                                            .host()
                                            .bundled_cache_writer(&binding.owner().plugin_id)
                                    {
                                        return Err(REVOKED);
                                    }
                                }
                                if guard.is_none() && app_lock.is_none() {
                                    return commit();
                                }
                                control.core.ingest().try_read_db(|db| {
                                    check_source(db.conn())?;
                                    if let Some(verifier) = &app_lock
                                        && !verifier.matches(db.conn()).map_err(|_| REVOKED)?
                                    {
                                        return Err(REVOKED);
                                    }
                                    commit()
                                }).ok_or(REVOKED)?
                            }))
                        };
                        let archive = match options {
                            Some(options) => snapshot.publish_profile(
                                &parent,
                                &name,
                                ProfileArchiveMembers {
                                    include_cache: options.include_cache,
                                    sessions,
                                    credentials: credentials.as_ref().map(|bytes| bytes.as_slice()),
                                    app_lock: app_lock.as_ref(),
                                },
                                copy_cache,
                                check,
                                publish,
                            ),
                            None => snapshot.publish(&parent, &name, copy_cache, check, publish),
                        };
                        let synced = control.receipt(archive)?;
                        Ok(json!({"status":"created","directorySynced":synced}))
                    })
                    .await?;
                result
            }
            operation @ (Operation::RestoreIndexedCacheBackup
            | Operation::RestoreProfileArchive
            | Operation::RestoreProfileArchiveWithSignInData) => {
                let open = self
                    .ingress
                    .open_file_dialog()
                    .ok_or(Failure::Unsupported)?;
                let folder = self.folder_dialog().ok_or(Failure::Unsupported)?;
                let Some(path) = control
                    .choose(&slot, |callback| open.choose_open(callback))
                    .await?
                else {
                    return Ok(cancelled());
                };
                let selected = ingest
                    .with_metadata(move || SelectedArchive::open(&path).map_err(backup_failure))
                    .await??;
                let Some(path) = control
                    .choose(&slot, |callback| folder.choose_folder(callback))
                    .await?
                else {
                    return Ok(cancelled());
                };
                ingest.with_metadata(move || {
                    let _slot = slot;
                    let (parent, folder) = control.archive_output_directory(&path)?;
                    let name = restored_directory_name()?;
                    let check = || control.archive_check();
                    let publish = |commit: ArchivePublication<'_>| control.publish(Box::new(|| {
                            folder.validate().map_err(|_| REVOKED)?;
                            commit()
                        }));
                    let restored = match operation {
                        Operation::RestoreIndexedCacheBackup => selected.restore(&parent, OsStr::new(&name), check, publish),
                        _ => {
                            let allow_sign_in = matches!(operation, Operation::RestoreProfileArchiveWithSignInData);
                            let can_install = control.core.accounts().can_install_profile_credentials();
                            let installer: Option<ProfileCredentialInstaller<'_>> = allow_sign_in.then(|| {
                                Box::new(move |stage: ch_db::backup::RestoreCredentialStage<'_>, payload: ProfileCredentialPayload| {
                                    if !can_install { return Err(BackupError::Invalid("profile keyring is unavailable")); }
                                    check()?;
                                    let mut bytes = Zeroizing::new(Vec::new());
                                    payload.read_verified(&mut bytes)?;
                                    let accounts = BackupCredentialAccounts::from_database(stage.database())
                                        .map_err(|_| BackupError::Invalid("invalid archived credential account scope"))?;
                                    let credentials = BackupCredentials::decode(&bytes, &accounts)
                                        .map_err(|_| BackupError::Invalid("invalid archived credentials"))?;
                                    check()?;
                                    install_backup_credentials(stage, credentials)
                                }) as ProfileCredentialInstaller<'_>
                            });
                            selected.restore_profile(&parent, OsStr::new(&name), allow_sign_in, installer, check, publish)
                        }
                    };
                    let synced = control.receipt(restored)?;
                    Ok(json!({"status":"restored","directoryName":name,"directorySynced":synced}))
                }).await?
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ch_core::{host::MemorySecretStore, runtime::CoreConfig};
    use tokio::sync::mpsc;

    struct DeferredSave(mpsc::UnboundedSender<SaveDialogCallback>);

    impl crate::SaveDialog for DeferredSave {
        fn choose(&self, _name: String, callback: SaveDialogCallback) {
            assert!(self.0.send(callback).is_ok());
        }
    }

    #[tokio::test]
    async fn database_backup_is_exact_and_native_only() {
        let temporary = tempfile::tempdir().unwrap();
        let mut config = CoreConfig::new(temporary.path(), Arc::new(MemorySecretStore::new()));
        config.autostart = false;
        let app = App::open(config, None).await.unwrap();
        let native = |raw: &str| {
            app.database_backup_request(
                raw.to_owned(),
                CancellationToken::new(),
                FileImportOrigin::default(),
            )
        };
        for raw in [
            r#"{"method":"createDatabaseBackup","params":{"path":"/tmp/synthetic"}}"#,
            r#"{"method":"createIndexedCacheBackup","params":{"includeSecrets":true}}"#,
            r#"{"method":"restoreIndexedCacheBackup","params":{"path":"/tmp/synthetic"}}"#,
            r#"{"method":"createProfileArchive","params":{"includeCache":true,"includeSessions":false}}"#,
            r#"{"method":"createProfileArchive","params":{"includeCache":true,"includeSessions":false,"includeCredentials":false,"includeCredentials":true}}"#,
            r#"{"method":"createProfileArchive","params":{"includeCache":"true","includeSessions":false,"includeCredentials":false}}"#,
            r#"{"method":"createProfileArchive","params":{"includeCache":false,"includeSessions":false,"includeCredentials":false,"includeAppLock":false}}"#,
            r#"{"method":"createProfileArchive","params":{"includeCache":false,"includeSessions":false,"includeCredentials":false,"includeAppLock":null}}"#,
            r#"{"method":"createProfileArchive","params":{"includeCache":false,"includeSessions":false,"includeCredentials":false,"includeAppLock":true,"includeAppLock":true}}"#,
            r#"{"method":"restoreProfileArchive","params":{"confirmed":true}}"#,
            r#"{"method":"restoreProfileArchiveWithSignInData","params":{}}"#,
            r#"{"method":"restoreProfileArchiveWithSignInData","params":{"confirmed":false}}"#,
            r#"{"method":"restoreDatabaseBackup","params":[]}"#,
            r#"{"method":"restoreDatabaseBackup","params":null}"#,
            r#"{"method":"restoreDatabaseBackup"}"#,
            r#"{"method":"createDatabaseBackup","method":"restoreDatabaseBackup","params":{}}"#,
        ] {
            assert_eq!(
                native(raw).await["error"]["code"],
                "invalid_request",
                "{raw}"
            );
        }
        for raw in [
            r#"{"method":"createDatabaseBackup","params":{}}"#,
            r#"{"method":"restoreDatabaseBackup","params":{}}"#,
            r#"{"method":"createIndexedCacheBackup","params":{}}"#,
            r#"{"method":"restoreIndexedCacheBackup","params":{}}"#,
            r#"{"method":"createProfileArchive","params":{"includeCache":true,"includeSessions":false,"includeCredentials":false}}"#,
            r#"{"method":"createProfileArchive","params":{"includeCache":false,"includeSessions":false,"includeCredentials":false,"includeAppLock":true}}"#,
            r#"{"method":"restoreProfileArchive","params":{}}"#,
            r#"{"method":"restoreProfileArchiveWithSignInData","params":{"confirmed":true}}"#,
        ] {
            assert_eq!(
                app.request_raw(raw.into()).await["error"]["code"],
                "invalid_request"
            );
            assert_eq!(native(raw).await["error"]["code"], "unsupported");
        }
        app.shutdown().await;
    }

    #[tokio::test]
    async fn closed_document_cannot_publish_from_a_late_native_reply() {
        let temporary = tempfile::tempdir().unwrap();
        let mut config = CoreConfig::new(
            temporary.path().join("live"),
            Arc::new(MemorySecretStore::new()),
        );
        config.autostart = false;
        let mut app = App::open(config, None).await.unwrap();
        let (send, mut replies) = mpsc::unbounded_channel();
        app.set_save_dialog(Arc::new(DeferredSave(send)));
        let app = Arc::new(app);
        let document = FileImportOrigin::default();
        let request = {
            let app = app.clone();
            let document = document.clone();
            tokio::spawn(async move {
                app.database_backup_request(
                    r#"{"method":"createDatabaseBackup","params":{}}"#.into(),
                    CancellationToken::new(),
                    document,
                )
                .await
            })
        };
        let callback = replies.recv().await.unwrap();
        document.close();
        assert_eq!(request.await.unwrap()["error"]["code"], "unavailable");
        assert!(
            app.database_backup_slot
                .clone()
                .try_acquire_owned()
                .is_err()
        );
        let chosen = temporary.path().join("unused.db");
        callback(Ok(Some(chosen.clone())));
        assert!(app.database_backup_slot.clone().try_acquire_owned().is_ok());
        assert!(!chosen.exists());
        app.shutdown().await;
    }
}
