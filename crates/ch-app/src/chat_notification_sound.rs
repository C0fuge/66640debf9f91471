//! Local sound preferences. Selected paths stay in Rust and local SQLite.
use super::{
    App, Chat, Failure, Invalidation, Result, RevisionScope, SOUND_WHITESPACE, Thread,
    check_binding, read_chat, scope_revision, valid_revision, validated,
};
use crate::FileImportOrigin;
use ch_core::runtime::{AccountStorageBinding, AccountStorageObservation};
use ch_db::rusqlite::params;
use futures_util::FutureExt;
use serde_json::{Value, json};
use std::{fs::OpenOptions, io::Read, path::Path, time::Duration};
use tokio::sync::{broadcast, oneshot};
use tokio_util::sync::CancellationToken;

struct SoundState {
    custom: bool,
    revision: String,
}

impl SoundState {
    fn read(
        thread: &Thread,
        owner: &AccountStorageBinding,
        key: &[u8; 32],
        chat: &Chat,
    ) -> Result<Self> {
        let sound = chat.sound.as_deref();
        Ok(Self {
            custom: sound.is_some_and(|path| {
                !path
                    .trim_matches(|c| SOUND_WHITESPACE.contains(c))
                    .is_empty()
            }),
            revision: scope_revision(
                thread,
                owner,
                key,
                &chat.lineage,
                RevisionScope::Sound(sound),
            )?,
        })
    }

    fn render(self, thread: &Thread) -> Value {
        json!({"thread":thread,"customSound":self.custom,"revision":self.revision})
    }
}

// Read a bounded audio header using the existing media checks. The stored path
// is a local reference, so check the current file again before native delivery.
pub(crate) fn valid_sound_file(path: &Path) -> Option<&str> {
    let name = path.to_str()?;
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    if !path.is_absolute()
        || !matches!(extension.as_str(), "oga" | "ogg" | "wav" | "mp3" | "flac")
        || !path.symlink_metadata().ok()?.is_file()
    {
        return None;
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // A replaced leaf must not follow a symlink or block on a FIFO.
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path).ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() {
        return None;
    }
    let size = metadata.len();
    let mut header = Vec::new();
    file.take(size.min(64 * 1024))
        .read_to_end(&mut header)
        .ok()?;
    crate::cached_media::matches_audio_extension(&extension, &header, size).then_some(name)
}

pub(super) fn check_mutation(thread: &Thread, expected_revision: &str) -> Result<()> {
    validated(thread)?;
    if !valid_revision(expected_revision) {
        return Err(Failure::Invalid);
    }
    Ok(())
}

pub(super) async fn chooser_veto(changes: &mut broadcast::Receiver<Invalidation>) -> Failure {
    loop {
        match changes.recv().await {
            Ok(Invalidation::AppLockChanged) => return Failure::Locked,
            Ok(Invalidation::StorageUnavailable) => return Failure::StorageUnavailable,
            Err(_) => return Failure::Unavailable,
            Ok(_) => {}
        }
    }
}

impl App {
    async fn sound_state(&self, thread: Thread) -> Result<(AccountStorageObservation, SoundState)> {
        let owner = self
            .core
            .accounts()
            .storage_binding_for(&thread.account_id)
            .await?;
        let original = owner.observation();
        let key = self.relationship_keys.key(original.clone())?;
        let state = self
            .read(move |db| {
                let tx = db
                    .conn()
                    .unchecked_transaction()
                    .map_err(ch_db::Error::from)?;
                let chat = read_chat(&tx, &thread, &owner)?;
                let state = SoundState::read(&thread, &owner, &key, &chat)?;
                check_binding(&tx, &owner)?;
                Ok(state)
            })
            .await?;
        Ok((original, state))
    }

    pub(crate) async fn chat_notification_sound(&self, thread: Thread) -> Result<Value> {
        validated(&thread)?;
        if self.ingress.open_file_dialog().is_none() {
            return Err(Failure::Unsupported);
        }
        let (_, state) = self.sound_state(thread.clone()).await?;
        Ok(state.render(&thread))
    }

    pub(crate) async fn choose_chat_notification_sound(
        &self,
        thread: Thread,
        expected_revision: String,
        caller: CancellationToken,
        document: Option<FileImportOrigin>,
    ) -> Result<Value> {
        check_mutation(&thread, &expected_revision)?;
        let document_liveness = document
            .as_ref()
            .map(FileImportOrigin::liveness)
            .unwrap_or_default();
        if document_liveness.is_cancelled() {
            return Err(Failure::Unavailable);
        }
        let provider = self
            .ingress
            .open_file_dialog()
            .ok_or(Failure::Unsupported)?;
        // Hold neither application privacy nor account storage leases while the
        // human chooser is open. An account removal or application lock can proceed.
        let mut changes = self.changes.subscribe();
        let original = {
            let _privacy = self.app_lock.access().await?;
            let (original, state) = self.sound_state(thread.clone()).await?;
            if state.revision != expected_revision {
                return Err(Failure::Conflict);
            }
            original
        };
        let revoked = original.revocation();
        if revoked.is_cancelled() {
            return Err(Failure::Conflict);
        }
        if self.stop.is_cancelled() || caller.is_cancelled() || document_liveness.is_cancelled() {
            return Err(Failure::Unavailable);
        }
        if let Some(error) = chooser_veto(&mut changes).now_or_never() {
            return Err(error);
        }

        let (send, receive) = oneshot::channel();
        provider.choose_open(Box::new(move |result| {
            let _ = send.send(result);
        }));
        let selection = tokio::select! {
            biased;
            _ = self.stop.cancelled() => return Err(Failure::Unavailable),
            _ = caller.cancelled() => return Err(Failure::Unavailable),
            _ = document_liveness.cancelled() => return Err(Failure::Unavailable),
            _ = revoked.cancelled() => return Err(Failure::Conflict),
            error = chooser_veto(&mut changes) => return Err(error),
            _ = tokio::time::sleep(Duration::from_secs(60)) => return Err(Failure::Unavailable),
            result = receive => result.map_err(|_| Failure::Unavailable)?.map_err(|_| Failure::Unavailable)?,
        };
        let Some(path) = selection else {
            return Ok(Value::Null);
        };
        let selected =
            tokio::task::spawn_blocking(move || valid_sound_file(&path).map(str::to_owned))
                .await
                .map_err(|_| Failure::Internal)?
                .ok_or(Failure::Invalid)?;
        let _privacy = self.app_lock.access().await?;
        if let Some(error) = chooser_veto(&mut changes).now_or_never() {
            return Err(error);
        }
        let owner = self
            .core
            .accounts()
            .storage_binding_for_observation(&original)
            .await
            .map_err(|error| match Failure::from(error) {
                Failure::Missing => Failure::Conflict,
                other => other,
            })?;
        self.apply_chat_notification_sound(
            thread,
            owner,
            expected_revision,
            Some(selected),
            caller,
            document,
        )
        .await
    }

    pub(crate) async fn reset_chat_notification_sound(
        &self,
        thread: Thread,
        expected_revision: String,
        caller: CancellationToken,
        document: Option<FileImportOrigin>,
    ) -> Result<Value> {
        check_mutation(&thread, &expected_revision)?;
        if document.as_ref().is_some_and(FileImportOrigin::is_closed) {
            return Err(Failure::Unavailable);
        }
        if self.ingress.open_file_dialog().is_none() {
            return Err(Failure::Unsupported);
        }
        let owner = self
            .core
            .accounts()
            .storage_binding_for(&thread.account_id)
            .await?;
        self.apply_chat_notification_sound(thread, owner, expected_revision, None, caller, document)
            .await
    }

    async fn apply_chat_notification_sound(
        &self,
        thread: Thread,
        owner: AccountStorageBinding,
        expected_revision: String,
        selected: Option<String>,
        caller: CancellationToken,
        document: Option<FileImportOrigin>,
    ) -> Result<Value> {
        let key = self.relationship_keys.key(owner.observation())?;
        let directory = (self._lock.clone(), self._demo.clone());
        let changes = self.changes.clone();
        let stop = self.stop.clone();
        let privacy = self.app_lock.clone();
        self.core
            .ingest()
            .with_ingest(move |ingest| {
                let _directory = directory;
                let current = || {
                    if stop.is_cancelled() || caller.is_cancelled() {
                        return Err(Failure::Unavailable);
                    }
                    if privacy.is_locked() {
                        return Err(Failure::Locked);
                    }
                    Ok(())
                };
                current()?;
                if document.as_ref().is_some_and(FileImportOrigin::is_closed) {
                    return Err(Failure::Unavailable);
                }
                let tx = ingest.db().transaction()?;
                let mut chat = read_chat(&tx, &thread, &owner).map_err(|error| match error {
                    Failure::Missing => Failure::Conflict,
                    other => other,
                })?;
                let before = SoundState::read(&thread, &owner, &key, &chat)?;
                if before.revision != expected_revision {
                    return Err(Failure::Conflict);
                }
                let changed = chat.sound != selected;
                if changed {
                    let count = tx
                        .execute(
                            "UPDATE conversation SET notify_sound=?1
                     WHERE id=?2 AND account_id=?3 AND chat_id=?4 AND is_gone=0",
                            params![
                                selected,
                                chat.lineage.row_id,
                                thread.account_id,
                                thread.chat_id
                            ],
                        )
                        .map_err(ch_db::Error::from)?;
                    if count != 1 {
                        return Err(Failure::Conflict);
                    }
                    chat.sound = selected;
                }
                let state = SoundState::read(&thread, &owner, &key, &chat)?;
                // Page navigation closes this origin under the same lock.
                // A commit either settles first or rolls back for the old document.
                let commit = || -> Result<()> {
                    check_binding(&tx, &owner)?;
                    current()?;
                    tx.commit().map_err(ch_db::Error::from)?;
                    Ok(())
                };
                match document.as_ref() {
                    Some(document) => document.settle(commit).ok_or(Failure::Unavailable)??,
                    None => commit()?,
                }
                if changed {
                    let _ = changes.send(Invalidation::ChatNotificationModeChanged {
                        account_id: thread.account_id.clone(),
                        chat_id: thread.chat_id.clone(),
                    });
                }
                Ok(state.render(&thread))
            })
            .await?
    }
}
