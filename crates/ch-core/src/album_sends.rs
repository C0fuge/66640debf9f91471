//! One native MAX album from originally managed photo/video sources.
use crate::{
    host::{NativeProducer, PluginState},
    managed_stage::{PublicationIdentity, VerifiedStageBinding, manifest::Format},
    runtime::{AccountStorageBinding, Core, ManagedProofError},
    sticker_sends::Target,
};
use ch_protocol::{
    Capabilities, Flag,
    common::is_valid_id,
    dto::{Direction, Message},
    methods::{AlbumItem, FileKind, MessagesResult, MessagesSendAlbumParams},
};
use rusqlite::{Connection, OptionalExtension, params};
use std::{collections::BTreeSet, sync::Arc};
use tokio_util::sync::CancellationToken;

/// Maximum supported ordered photo/video entries.
pub const MAX_ITEMS: usize = 10;

/// Maximum MAX image upload size for an album member.
pub const MAX_PHOTO_BYTES: u64 = 16 * 1024 * 1024;

/// The exact upload kind of a supported staged file, with MAX's image ceiling.
pub fn item_kind(format: Format, size: u64) -> Option<FileKind> {
    match format {
        Format::Jpeg | Format::Png if size <= MAX_PHOTO_BYTES => Some(FileKind::Photo),
        Format::Mp4 => Some(FileKind::Video),
        _ => None,
    }
}

/// The exact native single-message album capability for this desktop flow.
pub fn album_limit(plugin: &str, state: &PluginState) -> Option<usize> {
    let PluginState::Running {
        api_version,
        capabilities,
        ..
    } = state
    else {
        return None;
    };
    if plugin != "max"
        || !api_version
            .split('.')
            .next()
            .is_some_and(|major| major == "1")
        || !api_version
            .split('.')
            .nth(1)
            .and_then(|minor| minor.parse::<u64>().ok())
            .is_some_and(|minor| minor >= 18)
    {
        return None;
    }
    capability_limit(capabilities)
}

fn capability_limit(capabilities: &Capabilities) -> Option<usize> {
    let Some(Flag::Params(params)) = capabilities.get("send.album") else {
        return None;
    };
    if params.len() != 2 || params.get("layout")?.as_str()? != "single_message" {
        return None;
    }
    let max = usize::try_from(params.get("max")?.as_u64()?).ok()?;
    (2..=MAX_ITEMS).contains(&max).then_some(max)
}

/// Refusal before dispatch or inability to prove the final result.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Sources or destination no longer match their originals.
    #[error("album sources or destination changed")]
    Conflict,
    /// The original producer, account or local service is unavailable.
    #[error("album sending is unavailable")]
    Unavailable,
    /// An attempt may have completed. Never replay it.
    #[error("album outcome unknown")]
    Unknown,
    /// Failure reading or writing durable evidence.
    #[error(transparent)]
    Storage(#[from] ch_db::Error),
}

type Result<T> = std::result::Result<T, Error>;

/// Cold display evidence. An absent row never grants permission to resend.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum StageStatus {
    /// No album attempt used this stage.
    Unused,
    /// The stage is permanently retained by an unconfirmed attempt.
    Unknown,
    /// The original result is known; only owned local disposal is allowed.
    Sent,
}

/// Use before presenting an old Ready stage or handing it to a single-file claim.
pub fn stage_status(
    db: &Connection,
    account_id: &str,
    stage_id: &str,
) -> ch_db::Result<StageStatus> {
    let receipt: Option<Option<String>> = db
        .query_row(
            "SELECT attempt.message_id FROM managed_album_member AS member
         JOIN managed_album_attempt AS attempt ON attempt.id=member.attempt_id
         WHERE member.stage_id=?1 AND attempt.account_id=?2",
            params![stage_id, account_id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(match receipt {
        None => StageStatus::Unused,
        Some(None) => StageStatus::Unknown,
        Some(Some(_)) => StageStatus::Sent,
    })
}

/// Only an original committed attempt plus the full set of actual verified file
/// descriptors/flocks can reach the private Host path. Never serialized.
pub(crate) struct Frame {
    stages: Vec<VerifiedStageBinding>,
    owner: AccountStorageBinding,
    core: Arc<Core>,
    target: Target,
    params: MessagesSendAlbumParams,
    producer: NativeProducer,
    stop: CancellationToken,
    run: CancellationToken,
    attempt: String,
}

impl Frame {
    pub(crate) fn params(&self) -> &MessagesSendAlbumParams {
        &self.params
    }
    pub(crate) fn producer(&self) -> &NativeProducer {
        &self.producer
    }

    fn live(&self) -> bool {
        !self.stop.is_cancelled()
            && !self.run.is_cancelled()
            && !self.owner.is_revoked()
            && self.producer.live()
            && self
                .core
                .host()
                .plugin_state("max")
                .as_ref()
                .and_then(|s| album_limit("max", s))
                .is_some_and(|max| self.stages.len() <= max)
    }

    fn check(&self, db: &Connection) -> Result<()> {
        let owner = self.owner.owner();
        if !self.live()
            || !ch_db::get_account(db, &owner.account_id)?.is_some_and(|row| row.enabled)
        {
            return Err(Error::Unavailable);
        }
        self.owner
            .observation()
            .check(db)
            .map_err(|_| Error::Conflict)?;
        self.target
            .check_destination(db, &owner.account_id)
            .map_err(|_| Error::Conflict)?;
        Ok(())
    }

    fn check_receipt(&self, db: &Connection) -> Result<()> {
        let matched: i64 = db
            .query_row(
                "SELECT count(*) FROM managed_album_member AS member
             JOIN managed_album_attempt AS attempt ON attempt.id=member.attempt_id
             WHERE attempt.id=?1 AND attempt.account_id=?2 AND attempt.message_id IS NULL",
                params![self.attempt, self.params.account_id],
                |row| row.get(0),
            )
            .map_err(ch_db::Error::from)?;
        if usize::try_from(matched) != Ok(self.stages.len()) {
            return Err(Error::Conflict);
        }
        let mut query = db
            .prepare_cached("SELECT attempt_id FROM managed_album_member WHERE stage_id=?1")
            .map_err(ch_db::Error::from)?;
        for stage in &self.stages {
            let saved = query
                .query_row([&stage.manifest().stage_id], |row| row.get::<_, String>(0))
                .map_err(ch_db::Error::from)?;
            if saved != self.attempt {
                return Err(Error::Conflict);
            }
        }
        Ok(())
    }

    // Called at the actual first byte of the original owned frame. No mutable
    // stage, destination or process selectors are accepted from the wire.
    pub(crate) fn can_publish(&self) -> bool {
        if !self.live()
            || self
                .stages
                .iter()
                .any(|proof| proof.recheck_ready().is_err())
        {
            return false;
        }
        let ingest = self.core.ingest().shared_ingest();
        let ingest = ingest
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let db = ingest.db().conn();
        self.check(db).and_then(|()| self.check_receipt(db)).is_ok()
    }

    pub(crate) fn confirmed(&self, raw: &[u8]) -> bool {
        serde_json::from_slice::<MessagesResult>(raw)
            .is_ok_and(|result| confirmed(&self.params, result.messages).is_some())
    }
}

fn confirmed(request: &MessagesSendAlbumParams, mut messages: Vec<Message>) -> Option<Message> {
    if messages.len() != 1 {
        return None;
    }
    let message = messages.pop()?;
    if !is_valid_id(&message.id)
        || message.id.starts_with("local:")
        || message.direction != Direction::Out
        || message.chat_id != request.chat_id
        || message.topic_id != request.topic_id
        || message.is_scheduled == Some(true)
        || message.text.as_deref().unwrap_or_default()
            != request.caption.as_deref().unwrap_or_default()
        || message.media.is_some()
        || message.grouped_id.is_some()
        || message.reply_to.is_some()
    {
        return None;
    }
    let attachments = message
        .ext
        .as_ref()?
        .get("max")?
        .get("attachments")?
        .as_array()?;
    if attachments.len() != request.items.len() {
        return None;
    }
    let mut ids = BTreeSet::new();
    for (attachment, item) in attachments.iter().zip(&request.items) {
        let id = attachment.get("id")?.as_str()?;
        let media = attachment.get("media")?.as_object()?;
        let kind = match item.kind.as_ref()? {
            FileKind::Photo => "photo",
            FileKind::Video => "video",
            _ => return None,
        };
        let native_id = id.strip_prefix(kind)?.strip_prefix(':')?;
        if native_id
            .parse::<i64>()
            .ok()
            .is_none_or(|value| value == 0 || value.to_string() != native_id)
            || !ids.insert(id)
            || media.get("kind")?.as_str()? != kind
            || media.contains_key("path")
            || media.contains_key("thumb_path")
        {
            return None;
        }
    }
    Some(message)
}

fn preparation(
    stages: &[VerifiedStageBinding],
) -> Result<(Vec<PublicationIdentity>, Vec<AlbumItem>)> {
    let mut ids = BTreeSet::new();
    let mut originals = Vec::with_capacity(stages.len());
    let mut items = Vec::with_capacity(stages.len());
    for proof in stages {
        proof.recheck_ready().map_err(|_| Error::Conflict)?;
        let manifest = proof.manifest();
        let kind = item_kind(manifest.format, manifest.size).ok_or(Error::Conflict)?;
        if !ids.insert(&manifest.stage_id) {
            return Err(Error::Conflict);
        }
        let original = proof.original_publication().map_err(|_| Error::Conflict)?;
        items.push(AlbumItem {
            path: original.path().to_str().ok_or(Error::Conflict)?.into(),
            kind: Some(kind),
            ..Default::default()
        });
        originals.push(original);
    }
    Ok((originals, items))
}

/// Admit an ordered album of original stages, send it once, and commit its exact
/// confirmed message. Only a fresh invocation that commits all members may send.
pub async fn execute(
    core: Arc<Core>,
    stages: Vec<VerifiedStageBinding>,
    caption: String,
    run: CancellationToken,
    stop: CancellationToken,
) -> Result<String> {
    if !(2..=MAX_ITEMS).contains(&stages.len())
        || caption.len() > 4096
        || caption.chars().count() > 1024
    {
        return Err(Error::Conflict);
    }
    let scope = stages[0].manifest().scope.clone();
    let owner = stages[0].original_owner();
    let observed = owner.observation();
    if scope.plugin != "max"
        || scope.topic.is_some()
        || run.is_cancelled()
        || !core.accounts().owns_storage_observation(&observed)
        || stages.iter().any(|stage| {
            stage.manifest().scope != scope || stage.original_owner().observation() != observed
        })
    {
        return Err(Error::Conflict);
    }
    let producer = core
        .host()
        .source_producer("max", &scope.account)
        .await
        .map_err(|_| Error::Unavailable)?;
    if run.is_cancelled() || producer.account() != scope.account {
        return Err(Error::Unavailable);
    }
    let (originals, items) = preparation(&stages)?;
    let request = MessagesSendAlbumParams {
        account_id: scope.account,
        chat_id: scope.chat,
        items,
        caption: (!caption.is_empty()).then_some(caption),
        ..Default::default()
    };
    let attempt = crate::host::managed_nonce().ok_or(Error::Unavailable)?;
    let db_core = core.clone();
    let (frame, send) = core
        .managed_proofs()
        .with_transaction(move |full| {
            let tx = full.transaction();
            let send = Arc::new(
                full.ingest()
                    .ordinary_send_fence()
                    .send(&request.account_id, &request.chat_id)
                    .map_err(|_| Error::Conflict)?,
            );
            let target = Target::capture(tx, &observed, &request.chat_id, None, None)
                .map_err(|_| Error::Conflict)?;
            let frame = Frame {
                stages,
                owner,
                core: db_core,
                target,
                params: request,
                producer,
                stop,
                run,
                attempt,
            };
            frame.check(tx)?;
            for original in &originals {
                original
                    .require_unlinked_in(tx)
                    .map_err(|_| Error::Conflict)?;
            }
            tx.execute(
                "INSERT INTO managed_album_attempt(id, account_id) VALUES(?1, ?2)",
                params![frame.attempt, frame.params.account_id],
            )
            .map_err(ch_db::Error::from)?;
            for original in &originals {
                tx.execute(
                    "INSERT INTO managed_album_member(stage_id, attempt_id) VALUES(?1, ?2)",
                    params![original.manifest().stage_id, frame.attempt],
                )
                .map_err(ch_db::Error::from)?;
            }
            frame.check(tx)?;
            Ok::<_, Error>((Arc::new(frame), send))
        })
        .await
        .map_err(|error| match error {
            ManagedProofError::CommitUnknown(_)
            | ManagedProofError::RollbackUnknown(_)
            | ManagedProofError::TaskFailed => Error::Unknown,
            _ => Error::Unavailable,
        })??;
    let value = core
        .host()
        .call_album_once(frame.clone(), send)
        .await
        .map_err(|_| Error::Unknown)?;
    let message = serde_json::from_value::<MessagesResult>(value)
        .ok()
        .and_then(|result| confirmed(&frame.params, result.messages))
        .ok_or(Error::Unknown)?;
    let message_id = message.id.clone();
    let applied = core.managed_proofs().with_transaction(move |full| {
        let db = full.transaction();
        frame.check(db)?;
        frame.check_receipt(db)?;
        let applied = full.ingest().apply_confirmed_send_in(
            db, (&frame.owner.observation(), &frame.owner), &frame.target, &message, "local.album_sent",
            |existing| existing.ext == message.ext,
        ).map_err(|_| Error::Unknown)?;
        let changed = db.execute("UPDATE managed_album_attempt SET message_id=?2 WHERE id=?1 AND message_id IS NULL",
            params![frame.attempt, message.id]).map_err(ch_db::Error::from)?;
        if changed != 1 { return Err(Error::Unknown); }
        frame.check(db)?;
        Ok(applied)
    }).await.map_err(|_| Error::Unknown)?.map_err(|_: Error| Error::Unknown)?;
    core.bus().publish_local("album_send", applied);
    Ok(message_id)
}
