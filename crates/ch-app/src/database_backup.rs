//! Database-only backup and restore, reachable exclusively through the native shell.

use crate::{
    App, DirectoryLifetime, FileImportOrigin, Invalidation, SaveDialogCallback, SaveDialogError,
    app_lock,
    chat_notification_sound::chooser_veto,
    wire::{Failure, Result},
};
use ch_core::runtime::{Core, DB_FILE};
use ch_db::backup::{self, BackupError, SelectedDirectory, SelectedSnapshot};
use futures_util::FutureExt;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    ffi::OsStr,
    fmt::Write,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::sync::{OwnedSemaphorePermit, broadcast, oneshot};
use tokio_util::sync::CancellationToken;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    method: Operation,
    params: serde_json::Map<String, Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum Operation {
    CreateDatabaseBackup,
    RestoreDatabaseBackup,
}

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
        const REVOKED: BackupError = BackupError::Invalid("native backup request revoked");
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
        if !request.params.is_empty() {
            return Failure::Invalid.reply();
        }
        match self.database_backup(request.method, caller, document).await {
            Ok(value) => json!({"ok":true,"value":value}),
            Err(error) => error.reply(),
        }
    }

    async fn database_backup(
        &self,
        method: Operation,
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
