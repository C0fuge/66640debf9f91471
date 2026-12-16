use crate::{
    App, FileImportOrigin, SaveDialogError,
    events::Invalidation,
    file_dialog::chooser_veto,
    save_file::{FolderSelection, HeldFolder},
    wire::{Failure, Result},
};
use ch_core::runtime::Core;
use ch_db::{Error as DbError, rusqlite::OptionalExtension};
use futures_util::FutureExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{path::PathBuf, time::Duration};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

const KEY: &str = "app.download_destination.v1";
const MAX_STORED: i64 = 32 * 1024;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Stored {
    revision: u64,
    ask_every_time: bool,
    folder: Option<FolderSelection>,
}

impl Default for Stored {
    fn default() -> Self {
        Self {
            revision: 0,
            ask_every_time: true,
            folder: None,
        }
    }
}

pub(crate) struct DefaultFolder {
    revision: u64,
    pub(crate) selection: FolderSelection,
}

impl DefaultFolder {
    pub(crate) fn is_current(&self, conn: &ch_db::rusqlite::Connection) -> Result<bool> {
        let stored = Stored::read(conn)?;
        Ok(!stored.ask_every_time
            && stored.revision == self.revision
            && stored.folder.as_ref() == Some(&self.selection))
    }
}

impl Stored {
    pub(crate) fn default_folder(self) -> Option<DefaultFolder> {
        if self.ask_every_time {
            return None;
        }
        Some(DefaultFolder {
            revision: self.revision,
            selection: self.folder?,
        })
    }

    pub(crate) fn read(conn: &ch_db::rusqlite::Connection) -> Result<Self> {
        let row: Option<Option<String>> = conn
            .query_row(
                "SELECT CASE WHEN length(CAST(value_json AS BLOB)) <= ?2 THEN value_json END
             FROM settings WHERE key = ?1",
                ch_db::rusqlite::params![KEY, MAX_STORED],
                |row| row.get(0),
            )
            .optional()
            .map_err(DbError::from)?;
        Ok(row
            .flatten()
            .and_then(|value| serde_json::from_str(&value).ok())
            .unwrap_or_default())
    }

    fn render(self, private: &[PathBuf], choose_folder: bool) -> Value {
        let folder = self.folder.map(|folder| {
            let name: String = folder.display_name().chars()
                .filter(|&ch| !ch.is_control() && !matches!(ch, '/' | '\\' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
                .take(100).collect();
            let bounded = name.floor_char_boundary(240.min(name.len()));
            let name = name[..bounded].trim();
            json!({"name":if matches!(name, "" | "." | "..") {"…"} else {name}, "available":folder.available(private)})
        });
        json!({"askEveryTime":self.ask_every_time,"folder":folder,"chooseFolder":choose_folder})
    }
}

pub(crate) fn private_roots(core: &Core) -> Vec<PathBuf> {
    let config = core.host().config();
    [
        Some(&config.data_dir),
        Some(&config.user_plugins_dir),
        config.builtin_plugins_dir.as_ref(),
        config.plugin_log_dir.as_ref(),
    ]
    .into_iter()
    .flatten()
    .cloned()
    .collect()
}

enum Edit {
    Ask(bool),
    Clear,
    Choose { revision: u64, folder: HeldFolder },
}

fn check_caller(
    stop: &CancellationToken,
    caller: &CancellationToken,
    document: Option<&FileImportOrigin>,
) -> Result<()> {
    if stop.is_cancelled()
        || caller.is_cancelled()
        || document.is_some_and(FileImportOrigin::is_closed)
    {
        return Err(Failure::Unavailable);
    }
    Ok(())
}

impl App {
    pub(crate) async fn download_destination(&self) -> Result<Value> {
        let stored = self.read(|db| Stored::read(db.conn())).await?;
        let private = private_roots(&self.core);
        let choose_folder = self.folder_dialog().is_some();
        tokio::task::spawn_blocking(move || stored.render(&private, choose_folder))
            .await
            .map_err(|_| Failure::Internal)
    }

    pub(crate) async fn set_ask_download_path(
        &self,
        enabled: bool,
        caller: CancellationToken,
        document: Option<FileImportOrigin>,
    ) -> Result<Value> {
        self.edit_download_destination(Edit::Ask(enabled), caller, document)
            .await
    }

    pub(crate) async fn clear_download_folder(
        &self,
        caller: CancellationToken,
        document: Option<FileImportOrigin>,
    ) -> Result<Value> {
        self.edit_download_destination(Edit::Clear, caller, document)
            .await
    }

    pub(crate) async fn choose_download_folder(
        &self,
        caller: CancellationToken,
        document: Option<FileImportOrigin>,
    ) -> Result<Value> {
        check_caller(&self.stop, &caller, document.as_ref())?;
        let provider = self.folder_dialog().ok_or(Failure::Unsupported)?;
        let mut changes = self.changes.subscribe();
        let original = self.read(|db| Stored::read(db.conn())).await?;
        check_caller(&self.stop, &caller, document.as_ref())?;
        if self.app_lock.is_locked() {
            return Err(Failure::Locked);
        }
        if let Some(error) = chooser_veto(&mut changes).now_or_never() {
            return Err(error);
        }

        let document_liveness = document
            .as_ref()
            .map(FileImportOrigin::liveness)
            .unwrap_or_default();
        let private = private_roots(&self.core);
        let (send, receive) = oneshot::channel();
        provider.choose_folder(Box::new(move |result| {
            // Anchor the exact selection at the trusted provider handoff,
            // before a receiver or queued worker can observe a replacement.
            if send.is_closed() {
                return;
            }
            let held = result.and_then(|path| {
                path.map(|path| {
                    HeldFolder::capture(&path, &private).map_err(|_| SaveDialogError::Unavailable)
                })
                .transpose()
            });
            let _ = send.send(held);
        }));
        // The native provider owns its reservation up to its actual terminal
        // reply, even after this request stops waiting for it.
        let selection = tokio::select! {
            biased;
            _ = self.stop.cancelled() => return Err(Failure::Unavailable),
            _ = caller.cancelled() => return Err(Failure::Unavailable),
            _ = document_liveness.cancelled() => return Err(Failure::Unavailable),
            error = chooser_veto(&mut changes) => return Err(error),
            _ = tokio::time::sleep(Duration::from_secs(60)) => return Err(Failure::Unavailable),
            answer = receive => answer.map_err(|_| Failure::Unavailable)?.map_err(|_| Failure::Unavailable)?,
        };
        let _privacy = self.app_lock.access().await?;
        check_caller(&self.stop, &caller, document.as_ref())?;
        if let Some(error) = chooser_veto(&mut changes).now_or_never() {
            return Err(error);
        }
        let Some(folder) = selection else {
            return self.download_destination().await;
        };
        self.edit_download_destination(
            Edit::Choose {
                revision: original.revision,
                folder,
            },
            caller,
            document,
        )
        .await
    }

    async fn edit_download_destination(
        &self,
        edit: Edit,
        caller: CancellationToken,
        document: Option<FileImportOrigin>,
    ) -> Result<Value> {
        let directory = (self._lock.clone(), self._demo.clone());
        let changes = self.changes.clone();
        let stop = self.stop.clone();
        let privacy = self.app_lock.clone();
        let core = self.core.clone();
        let policy = self.media.destination_policy.clone();
        self.core
            .ingest()
            .with_ingest(move |ingest| {
                // Capture the data-directory lock and the demo root together.
                let (directory_lock, _demo) = directory;
                let current = || {
                    check_caller(&stop, &caller, document.as_ref())?;
                    if privacy.is_locked() {
                        return Err(Failure::Locked);
                    }
                    if core.storage_failed() || directory_lock.check_current().is_err() {
                        return Err(Failure::StorageUnavailable);
                    }
                    Ok(())
                };
                let _policy = policy
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                current()?;
                let tx = ingest.db().transaction()?;
                let mut stored = Stored::read(&tx)?;
                let held = match edit {
                    Edit::Ask(enabled) => {
                        stored.ask_every_time = enabled;
                        None
                    }
                    Edit::Clear => {
                        stored.folder = None;
                        None
                    }
                    Edit::Choose { revision, folder } => {
                        if stored.revision != revision {
                            return Err(Failure::Conflict);
                        }
                        stored.folder = Some(folder.selection().clone());
                        Some(folder)
                    }
                };
                // Even clearing an empty slot supersedes a chooser still in flight.
                stored.revision = stored.revision.checked_add(1).ok_or(Failure::Internal)?;
                ch_db::set_setting(&tx, KEY, &stored)?;
                let commit = || -> Result<()> {
                    if let Some(folder) = &held {
                        folder.validate().map_err(|_| Failure::Conflict)?;
                    }
                    current()?;
                    tx.commit().map_err(DbError::from)?;
                    Ok(())
                };
                match document.as_ref() {
                    Some(origin) => origin.settle(commit).ok_or(Failure::Unavailable)??,
                    None => commit()?,
                }
                let _ = changes.send(Invalidation::Preferences);
                Ok::<_, Failure>(())
            })
            .await??;
        self.download_destination().await
    }
}
