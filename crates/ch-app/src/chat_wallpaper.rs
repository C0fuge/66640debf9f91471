//! Local whole-chat wallpaper choices and their trusted native file boundary.
use super::{
    App, Chat, Failure, Invalidation, Result, RevisionScope, Thread, check_binding, read_chat,
    scope_revision,
    sound::check_mutation,
    validated,
};
use crate::{
    FileImportOrigin,
    cached_media::{STATIC_IMAGE_MAX_BYTES, static_image_mime},
    file_dialog::chooser_veto,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use ch_core::runtime::{AccountStorageBinding, AccountStorageObservation};
use ch_db::rusqlite::{Connection, OptionalExtension, params};
use futures_util::FutureExt;
use serde::{
    Deserialize,
    de::value::{Error as DeserializeError, StrDeserializer},
};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Preset {
    Dune,
    Lagoon,
    Orchard,
    Dusk,
    Ember,
    Slate,
    Honey,
    Tide,
    Thicket,
    Paper,
}

impl Preset {
    fn key(self) -> &'static str {
        match self {
            Self::Dune => "dune",
            Self::Lagoon => "lagoon",
            Self::Orchard => "orchard",
            Self::Dusk => "dusk",
            Self::Ember => "ember",
            Self::Slate => "slate",
            Self::Honey => "honey",
            Self::Tide => "tide",
            Self::Thicket => "thicket",
            Self::Paper => "paper",
        }
    }

    fn from_legacy(value: Option<&str>) -> Option<&'static str> {
        let key = value?.strip_prefix("builtin:")?;
        Self::deserialize(StrDeserializer::<DeserializeError>::new(key))
            .ok()
            .map(Self::key)
    }
}

struct Image {
    bytes: Vec<u8>,
    mime: &'static str,
}

impl Image {
    fn render(&self) -> Value {
        json!({"mime": self.mime, "bytesBase64": STANDARD.encode(&self.bytes)})
    }
}

enum Selection {
    Preset(Option<Preset>),
    Image(Image),
}

#[derive(Default)]
struct Stored {
    version: i64,
    preset: Option<String>,
    has_image: bool,
}

impl Stored {
    fn read(conn: &Connection, conversation_id: i64) -> Result<Self> {
        Ok(conn
            .query_row(
                "SELECT version, preset, image IS NOT NULL FROM conversation_wallpaper WHERE conversation_id=?1",
                [conversation_id],
                |row| Ok(Self { version: row.get(0)?, preset: row.get(1)?, has_image: row.get(2)? }),
            )
            .optional()
            .map_err(ch_db::Error::from)?
            .unwrap_or_default())
    }

    fn preset<'a>(&'a self, chat: &'a Chat) -> Option<&'a str> {
        if self.version == 0 {
            return Preset::from_legacy(chat.wallpaper.as_deref());
        }
        self.preset.as_deref()
    }

    fn image(&self, conn: &Connection, conversation_id: i64) -> Result<Option<Image>> {
        if !self.has_image {
            return Ok(None);
        }
        let bytes: Option<Vec<u8>> = conn
            .query_row(
                "SELECT image FROM conversation_wallpaper
             WHERE conversation_id=?1 AND length(image) BETWEEN 1 AND ?2",
                params![conversation_id, STATIC_IMAGE_MAX_BYTES as i64],
                |row| row.get(0),
            )
            .optional()
            .map_err(ch_db::Error::from)?;
        Ok(bytes.and_then(|bytes| {
            let mime = static_image_mime(&bytes).ok()?;
            Some(Image { bytes, mime })
        }))
    }

    fn revision(
        &self,
        thread: &Thread,
        owner: &AccountStorageBinding,
        key: &[u8; 32],
        chat: &Chat,
    ) -> Result<String> {
        scope_revision(
            thread,
            owner,
            key,
            &chat.lineage,
            RevisionScope::Wallpaper {
                legacy: chat.wallpaper.as_deref(),
                version: self.version,
            },
        )
    }
}

fn render(thread: &Thread, revision: String, preset: Option<&str>, image: Option<&Image>) -> Value {
    json!({"thread": thread, "revision": revision, "preset": preset, "image": image.map(Image::render)})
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

fn missing_to_conflict(error: Failure) -> Failure {
    match error {
        Failure::Missing => Failure::Conflict,
        other => other,
    }
}

impl App {
    pub(crate) async fn chat_wallpaper(
        &self,
        thread: Thread,
        caller: CancellationToken,
        document: Option<&FileImportOrigin>,
    ) -> Result<Value> {
        validated(&thread)?;
        check_caller(&self.stop, &caller, document)?;
        let owner = self
            .core
            .accounts()
            .storage_binding_for(&thread.account_id)
            .await?;
        let original = owner.observation();
        let key = self.relationship_keys.key(original.clone())?;
        let result = self
            .read(move |db| {
                let tx = db
                    .conn()
                    .unchecked_transaction()
                    .map_err(ch_db::Error::from)?;
                let chat = read_chat(&tx, &thread, &owner)?;
                let stored = Stored::read(&tx, chat.lineage.row_id)?;
                let revision = stored.revision(&thread, &owner, &key, &chat)?;
                let image = stored.image(&tx, chat.lineage.row_id)?;
                check_binding(&tx, &owner)?;
                Ok(render(
                    &thread,
                    revision,
                    stored.preset(&chat),
                    image.as_ref(),
                ))
            })
            .await?;
        check_caller(&self.stop, &caller, document)?;
        if self.app_lock.is_locked() {
            return Err(Failure::Locked);
        }
        if original.revocation().is_cancelled() {
            return Err(Failure::Conflict);
        }
        Ok(result)
    }

    pub(crate) async fn set_chat_wallpaper(
        &self,
        thread: Thread,
        expected_revision: String,
        preset: Option<Preset>,
        caller: CancellationToken,
        document: Option<FileImportOrigin>,
    ) -> Result<Value> {
        check_mutation(&thread, &expected_revision)?;
        check_caller(&self.stop, &caller, document.as_ref())?;
        let owner = self
            .core
            .accounts()
            .storage_binding_for(&thread.account_id)
            .await?;
        self.apply_chat_wallpaper(
            thread,
            owner,
            expected_revision,
            Selection::Preset(preset),
            caller,
            document,
        )
        .await
    }

    // Only the original account observation is retained across the chooser.
    async fn review_wallpaper_choice(
        &self,
        thread: Thread,
        expected_revision: String,
    ) -> Result<AccountStorageObservation> {
        let _privacy = self.app_lock.access().await?;
        let owner = self
            .core
            .accounts()
            .storage_binding_for(&thread.account_id)
            .await?;
        let original = owner.observation();
        let key = self.relationship_keys.key(original.clone())?;
        self.read(move |db| {
            let tx = db
                .conn()
                .unchecked_transaction()
                .map_err(ch_db::Error::from)?;
            let chat = read_chat(&tx, &thread, &owner)?;
            let stored = Stored::read(&tx, chat.lineage.row_id)?;
            if stored.revision(&thread, &owner, &key, &chat)? != expected_revision {
                return Err(Failure::Conflict);
            }
            check_binding(&tx, &owner)
        })
        .await?;
        Ok(original)
    }

    pub(crate) async fn choose_chat_wallpaper(
        &self,
        thread: Thread,
        expected_revision: String,
        caller: CancellationToken,
        document: Option<FileImportOrigin>,
    ) -> Result<Value> {
        check_mutation(&thread, &expected_revision)?;
        check_caller(&self.stop, &caller, document.as_ref())?;
        let provider = self
            .ingress
            .open_file_dialog()
            .ok_or(Failure::Unsupported)?;
        let mut changes = self.changes.subscribe();
        let original = self
            .review_wallpaper_choice(thread.clone(), expected_revision.clone())
            .await?;
        let revoked = original.revocation();
        if revoked.is_cancelled() {
            return Err(Failure::Conflict);
        }
        check_caller(&self.stop, &caller, document.as_ref())?;
        if let Some(error) = chooser_veto(&mut changes).now_or_never() {
            return Err(error);
        }

        let document_liveness = document
            .as_ref()
            .map(FileImportOrigin::liveness)
            .unwrap_or_default();
        let (send, receive) = oneshot::channel();
        provider.choose_open(Box::new(move |result| {
            let _ = send.send(result);
        }));
        let chosen = async {
            let selection = receive
                .await
                .map_err(|_| Failure::Unavailable)?
                .map_err(|_| Failure::Unavailable)?;
            let Some(path) = selection else {
                return Ok(None);
            };
            let cancel = CancellationToken::new();
            let _cancel_on_drop = cancel.clone().drop_guard();
            let (bytes, mime) = self.ingress.read_wallpaper_selection(path, cancel).await?;
            Ok::<_, Failure>(Some(Image { bytes, mime }))
        };
        let selection = tokio::select! {
            biased;
            _ = self.stop.cancelled() => return Err(Failure::Unavailable),
            _ = caller.cancelled() => return Err(Failure::Unavailable),
            _ = document_liveness.cancelled() => return Err(Failure::Unavailable),
            _ = revoked.cancelled() => return Err(Failure::Conflict),
            error = chooser_veto(&mut changes) => return Err(error),
            _ = tokio::time::sleep(Duration::from_secs(60)) => return Err(Failure::Unavailable),
            selection = chosen => selection?,
        };
        check_caller(&self.stop, &caller, document.as_ref())?;
        if revoked.is_cancelled() {
            return Err(Failure::Conflict);
        }
        if let Some(error) = chooser_veto(&mut changes).now_or_never() {
            return Err(error);
        }
        let Some(image) = selection else {
            return Ok(Value::Null);
        };
        let _privacy = self.app_lock.access().await?;
        if let Some(error) = chooser_veto(&mut changes).now_or_never() {
            return Err(error);
        }
        let owner = self
            .core
            .accounts()
            .storage_binding_for_observation(&original)
            .await
            .map_err(|error| missing_to_conflict(error.into()))?;
        let result = self
            .apply_chat_wallpaper(
                thread,
                owner,
                expected_revision,
                Selection::Image(image),
                caller.clone(),
                document.clone(),
            )
            .await?;
        check_caller(&self.stop, &caller, document.as_ref())?;
        if self.app_lock.is_locked() {
            return Err(Failure::Locked);
        }
        if revoked.is_cancelled() {
            return Err(Failure::Conflict);
        }
        Ok(result)
    }

    async fn apply_chat_wallpaper(
        &self,
        thread: Thread,
        owner: AccountStorageBinding,
        expected_revision: String,
        selected: Selection,
        caller: CancellationToken,
        document: Option<FileImportOrigin>,
    ) -> Result<Value> {
        let key = self.relationship_keys.key(owner.observation())?;
        let directory = (self._lock.clone(), self._demo.clone());
        let changes = self.changes.clone();
        let stop = self.stop.clone();
        let privacy = self.app_lock.clone();
        self.core.ingest().with_ingest(move |ingest| {
            let _directory = directory;
            let current = || {
                check_caller(&stop, &caller, document.as_ref())?;
                if privacy.is_locked() {
                    return Err(Failure::Locked);
                }
                Ok(())
            };
            current()?;
            let tx = ingest.db().transaction()?;
            let mut chat = read_chat(&tx, &thread, &owner).map_err(missing_to_conflict)?;
            let mut stored = Stored::read(&tx, chat.lineage.row_id)?;
            let before = stored.revision(&thread, &owner, &key, &chat)?;
            if before != expected_revision {
                return Err(Failure::Conflict);
            }
            let (preset, image) = match &selected {
                Selection::Preset(preset) => (preset.map(Preset::key), None),
                Selection::Image(image) => (None, Some(image)),
            };
            let changed = image.is_some() || stored.has_image || stored.preset(&chat) != preset
                || (preset.is_none() && chat.wallpaper.is_some());
            if changed {
                stored.version = stored.version.checked_add(1).ok_or(Failure::Internal)?;
                tx.execute(
                    "INSERT INTO conversation_wallpaper (conversation_id, version, preset, image)
                     VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT(conversation_id) DO UPDATE SET
                         version=excluded.version, preset=excluded.preset, image=excluded.image",
                    params![chat.lineage.row_id, stored.version, preset, image.map(|image| image.bytes.as_slice())],
                ).map_err(ch_db::Error::from)?;
                if chat.wallpaper.is_some() {
                    tx.execute("UPDATE conversation SET wallpaper=NULL WHERE id=?1", [chat.lineage.row_id])
                        .map_err(ch_db::Error::from)?;
                    chat.wallpaper = None;
                }
            }
            let revision = stored.revision(&thread, &owner, &key, &chat)?;
            let response = render(&thread, revision, preset, image);
            let commit = || -> Result<()> {
                check_binding(&tx, &owner)?;
                current()?;
                tx.commit().map_err(ch_db::Error::from)?;
                Ok(())
            };
            match document.as_ref() {
                Some(origin) => origin.settle(commit).ok_or(Failure::Unavailable)??,
                None => commit()?,
            }
            if changed {
                let _ = changes.send(Invalidation::ChatWallpaperChanged {
                    account_id: thread.account_id,
                    chat_id: thread.chat_id,
                });
            }
            Ok(response)
        }).await?
    }
}

#[cfg(test)]
#[path = "chat_wallpaper_tests.rs"]
mod tests;
