//! One native MAX or Telegram album from originally managed photo/video sources.
use crate::{
    host::{NativeProducer, PluginState},
    managed_stage::{PublicationIdentity, VerifiedStageBinding, manifest::{Format, Scope}},
    runtime::{AccountStorageBinding, AccountStorageObservation, Core, ManagedProofError},
    sticker_sends::Target,
};
use ch_protocol::{
    Capabilities, Flag,
    common::{Timestamp, is_valid_id},
    dto::{Delivery, Direction, Message},
    methods::{AlbumItem, FileKind, MessagesResult, MessagesSendAlbumParams, ReplyTarget},
};
use rusqlite::{Connection, OptionalExtension, params};
use std::{collections::BTreeSet, sync::Arc};
use tokio_util::sync::CancellationToken;

/// Maximum supported ordered photo/video entries.
pub const MAX_ITEMS: usize = 10;

/// Maximum MAX image upload size for an album member.
pub const MAX_PHOTO_BYTES: u64 = 16 * 1024 * 1024;

/// The exact upload kind of a supported staged file, with MAX's image ceiling.
pub fn item_kind(plugin: &str, format: Format, size: u64) -> Option<FileKind> {
    if !matches!(plugin, "max" | "telegram") {
        return None;
    }
    match format {
        Format::Jpeg | Format::Png if plugin == "telegram" || size <= MAX_PHOTO_BYTES => {
            Some(FileKind::Photo)
        }
        Format::Mp4 => Some(FileKind::Video),
        _ => None,
    }
}

/// The exact native album layout advertised for this desktop flow.
pub fn album_limit(plugin: &str, state: &PluginState) -> Option<usize> {
    let PluginState::Running {
        api_version,
        capabilities,
        ..
    } = state
    else {
        return None;
    };
    let (layout, minimum_minor) = match plugin {
        "max" => ("single_message", 18),
        "telegram" => ("grouped_messages", 17),
        _ => return None,
    };
    let mut version = api_version.split('.');
    if version.next() != Some("1")
        || version
            .next()
            .and_then(|minor| minor.parse::<u64>().ok())
            .is_none_or(|minor| minor < minimum_minor)
    {
        return None;
    }
    capability_limit(capabilities, layout)
}

fn capability_limit(capabilities: &Capabilities, layout: &str) -> Option<usize> {
    let Some(Flag::Params(params)) = capabilities.get("send.album") else {
        return None;
    };
    if params.len() != 2 || params.get("layout")?.as_str()? != layout {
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
    /// A staged Telegram video has no valid video track metadata.
    #[error("album video has invalid metadata")]
    InvalidVideo,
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
            "SELECT CASE WHEN scheduled.attempt_id IS NULL OR (
                scheduled.result_ids_json IS NOT NULL AND scheduled.grouped_id IS NOT NULL
                AND json_extract(scheduled.result_ids_json,'$[0]')=attempt.message_id
                AND EXISTS(SELECT 1 FROM json_each(scheduled.stage_ids_json) WHERE value=member.stage_id)
             ) THEN attempt.message_id END FROM managed_album_member AS member
             JOIN managed_album_attempt AS attempt ON attempt.id=member.attempt_id
             LEFT JOIN managed_scheduled_album scheduled ON scheduled.attempt_id=attempt.id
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

/// Original connected scope and reviewed date, captured before file verification.
#[derive(Clone)]
pub struct Schedule {
    owner: AccountStorageObservation,
    scope: Scope,
    target: Target,
    connected: CancellationToken,
    producer: NativeProducer,
    date: Timestamp,
    reply_id: Option<String>,
}

impl Schedule {
    /// Capture the exact native producer and destination for one scheduled album.
    pub async fn capture(core: &Core, owner: AccountStorageObservation, scope: Scope, date: Timestamp,
        reply: Option<&Reply>) -> Result<Self> {
        let host = core.host();
        if scope.plugin != "telegram" || owner.owner().account_id != scope.account
            || owner.owner().plugin_id != scope.plugin || owner.owner().created_at != scope.account_created
            || !core.accounts().owns_storage_observation(&owner)
            || !crate::outbox::valid_text_schedule(date, ch_db::now_millis())
            || reply.is_some_and(|reply| reply.owner != owner || reply.scope != scope)
        {
            return Err(Error::Conflict);
        }
        let connected = host.connected_account_token(&scope.plugin, &scope.account).ok_or(Error::Unavailable)?;
        if !host.supports_album_schedule(&scope.plugin, &scope.account) { return Err(Error::Unavailable); }
        let producer = host.source_producer(&scope.plugin, &scope.account).await.map_err(|_| Error::Unavailable)?;
        if producer.account() != scope.account || producer.plugin() != scope.plugin || !producer.supports_album_schedule() {
            return Err(Error::Unavailable);
        }
        let target = {
            let ingest = core.ingest().shared_ingest();
            let ingest = ingest.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let db = ingest.db().conn().unchecked_transaction().map_err(ch_db::Error::from)?;
            if let Some(reply) = reply {
                reply.target.check_destination(&db, &scope.account).map_err(|_| Error::Conflict)?;
                reply.target.clone()
            } else {
                Target::capture(&db, &owner, &scope.chat, scope.topic.as_deref(), None).map_err(|_| Error::Conflict)?
            }
        };
        let reply_id = reply.map(|reply| reply.message_id.clone());
        let schedule = Self { owner, scope, target, connected, producer, date, reply_id };
        if !schedule.live() { return Err(Error::Unavailable); }
        Ok(schedule)
    }

    fn current(&self) -> bool {
        !self.connected.is_cancelled() && !self.owner.is_revoked() && self.producer.live()
    }

    /// The original schedule remains eligible for fresh dispatch.
    pub fn live(&self) -> bool {
        self.current() && crate::outbox::valid_text_schedule(self.date, ch_db::now_millis())
    }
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
    scheduled: Option<Schedule>,
}

impl Frame {
    pub(crate) fn params(&self) -> &MessagesSendAlbumParams {
        &self.params
    }
    pub(crate) fn producer(&self) -> &NativeProducer {
        &self.producer
    }

    pub(crate) fn is_scheduled(&self) -> bool { self.scheduled.is_some() }

    fn fresh(&self) -> bool {
        self.live() && self.scheduled.as_ref().is_none_or(Schedule::live)
    }

    fn live(&self) -> bool {
        let plugin = self.producer.plugin();
        !self.stop.is_cancelled()
            && !self.run.is_cancelled()
            && !self.owner.is_revoked()
            && self.producer.live()
            && self.scheduled.as_ref().is_none_or(|schedule| schedule.current()
                && !self.core.managed_sources().stopped().is_cancelled()
                && self.core.host().supports_album_schedule(plugin, &self.params.account_id))
            && (self.params.silent != Some(true) || self.producer.supports_silent())
            && self
                .core
                .host()
                .plugin_state(plugin)
                .as_ref()
                .and_then(|s| album_limit(plugin, s))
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
        let matches: bool = if let Some(schedule) = &self.scheduled {
            db.query_row(
                "SELECT EXISTS(SELECT 1 FROM managed_scheduled_album WHERE attempt_id=?1
                 AND account_created_at=?2 AND chat_id=?3 AND topic_id IS ?4 AND reply_id IS ?5
                 AND schedule_at=?6 AND stage_ids_json=?7 AND result_ids_json IS NULL)",
                params![self.attempt, schedule.scope.account_created, self.params.chat_id, self.params.topic_id,
                    self.params.reply_to.as_ref().map(|reply| reply.message_id.as_str()),
                    schedule.date.unix_millis(), self.stage_ids_json()?],
                |row| row.get(0),
            )
        } else {
            db.query_row(
                "SELECT NOT EXISTS(SELECT 1 FROM managed_scheduled_album WHERE attempt_id=?1)",
                [&self.attempt],
                |row| row.get(0),
            )
        }.map_err(ch_db::Error::from)?;
        if !matches { return Err(Error::Conflict); }
        Ok(())
    }

    fn stage_ids_json(&self) -> Result<String> {
        serde_json::to_string(&self.stages.iter().map(|stage| &stage.manifest().stage_id).collect::<Vec<_>>())
            .map_err(|_| Error::Conflict)
    }

    fn ready_to_publish(&self) -> bool {
        self.fresh() && self.stages.iter().all(|proof| proof.recheck_ready().is_ok())
    }

    // Keep the original account/destination and the locked ordered stages
    // checked in the actual first-write scope, including a pending pipe poll.
    pub(crate) fn with_scheduled_current<T>(&self, publish: impl FnOnce() -> T) -> Option<T> {
        if !self.is_scheduled() || !self.ready_to_publish() { return None; }
        let ingest = self.core.ingest().shared_ingest();
        let ingest = ingest.try_lock().ok()?;
        let db = ingest.db().conn().unchecked_transaction().ok()?;
        self.check(&db).and_then(|()| self.check_receipt(&db)).ok()?;
        self.fresh().then(publish)
    }

    // Called at the actual first byte of the original owned frame. No mutable
    // stage, destination or process selectors are accepted from the wire.
    pub(crate) fn can_publish(&self) -> bool {
        if !self.ready_to_publish() { return false; }
        let ingest = self.core.ingest().shared_ingest();
        let ingest = ingest
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let db = ingest.db().conn();
        self.check(db).and_then(|()| self.check_receipt(db)).is_ok()
    }

    pub(crate) fn confirmed(&self, raw: &[u8]) -> bool {
        serde_json::from_slice::<MessagesResult>(raw).is_ok_and(|result| {
            confirmed(self.producer.plugin(), &self.params, result.messages).is_some()
        })
    }
}

fn confirmed(
    plugin: &str,
    request: &MessagesSendAlbumParams,
    messages: Vec<Message>,
) -> Option<Vec<Message>> {
    match plugin {
        "max" => confirmed_max(request, messages).map(|message| vec![message]),
        "telegram" => confirmed_telegram(request, messages),
        _ => None,
    }
}

fn confirmed_reply(request: &MessagesSendAlbumParams, message: &Message, allow_topic: bool) -> bool {
    let explicit = request.reply_to.as_ref().map(|reply| &reply.message_id);
    match &message.reply_to {
        Some(reply) => {
            let expected = explicit.or(if allow_topic { request.topic_id.as_ref() } else { None });
            expected == Some(&reply.message_id)
                && reply.chat_id.as_ref().is_none_or(|chat| chat == &request.chat_id)
        }
        None => explicit.is_none(),
    }
}

fn confirmed_telegram(
    request: &MessagesSendAlbumParams,
    messages: Vec<Message>,
) -> Option<Vec<Message>> {
    if messages.len() != request.items.len() || messages.len() < 2 {
        return None;
    }
    let group = messages[0].grouped_id.as_deref()?;
    if group
        .parse::<i64>()
        .ok()
        .is_none_or(|value| value == 0 || value.to_string() != group)
    {
        return None;
    }
    let mut ids = BTreeSet::new();
    for (index, (message, item)) in messages.iter().zip(&request.items).enumerate() {
        let media = message.media.as_ref()?;
        let kind = match item.kind.as_ref()? {
            FileKind::Photo => "photo",
            FileKind::Video => "video",
            _ => return None,
        };
        let text = if index == 0 {
            request.caption.as_deref().unwrap_or_default()
        } else {
            ""
        };
        if message
            .id
            .parse::<i32>()
            .ok()
            .is_none_or(|value| value <= 0 || value.to_string() != message.id)
            || !ids.insert(&message.id)
            || message.direction != Direction::Out
            || message.chat_id != request.chat_id
            || message.topic_id != request.topic_id
            || message.grouped_id.as_deref() != Some(group)
            || match request.schedule_at {
                Some(date) => message.is_scheduled != Some(true) || message.sent_at != date
                    || media.has_spoiler || message.action.is_some() || message.forward_from.is_some()
                    || message.poll.is_some() || message.location.is_some() || message.contact_card.is_some() || message.dice.is_some()
                    || message.reply_to.as_ref().is_some_and(|reply| reply.quote_text.is_some() || reply.quote_offset.is_some())
                    || matches!(message.delivery, Some(Delivery::Sending | Delivery::Failed)),
                None => message.is_scheduled == Some(true),
            }
            || message.text.as_deref().unwrap_or_default() != text
            || !confirmed_reply(request, message, true)
            || media.kind.as_str() != kind
            || media.path.is_some()
            || media.thumb_path.is_some()
        {
            return None;
        }
    }
    Some(messages)
}

fn confirmed_max(request: &MessagesSendAlbumParams, mut messages: Vec<Message>) -> Option<Message> {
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
        || !confirmed_reply(request, &message, false)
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
    plugin: &str,
    stages: &[VerifiedStageBinding],
) -> Result<(Vec<PublicationIdentity>, Vec<AlbumItem>)> {
    let mut ids = BTreeSet::new();
    let mut originals = Vec::with_capacity(stages.len());
    let mut items = Vec::with_capacity(stages.len());
    for proof in stages {
        proof.recheck_ready().map_err(|_| Error::Conflict)?;
        let manifest = proof.manifest();
        let kind = item_kind(plugin, manifest.format, manifest.size).ok_or(Error::Conflict)?;
        if plugin == "telegram"
            && manifest.format == Format::Mp4
            && !proof.valid_telegram_video().map_err(|_| Error::Conflict)?
        {
            return Err(Error::InvalidVideo);
        }
        if !ids.insert(&manifest.stage_id) {
            return Err(Error::Conflict);
        }
        let original = proof.original_publication().map_err(|_| Error::Conflict)?;
        items.push(AlbumItem {
            path: original.path().to_str().ok_or(Error::Conflict)?.into(),
            kind: Some(kind),
            filename: (plugin == "telegram").then(|| manifest.name.clone()),
            ..Default::default()
        });
        originals.push(original);
    }
    Ok((originals, items))
}

/// The original selected reply row and its chat/topic incarnation.
pub struct Reply {
    scope: Scope,
    owner: AccountStorageObservation,
    target: Target,
    message_id: String,
}

impl Reply {
    /// Capture the exact row before verifying staged file bytes.
    pub fn capture(db: &Connection, owner: AccountStorageObservation, scope: Scope,
        message_id: String, row: i64) -> Result<Self> {
        if owner.owner().account_id != scope.account || owner.owner().plugin_id != scope.plugin
            || owner.owner().created_at != scope.account_created || !is_valid_id(&message_id)
        {
            return Err(Error::Conflict);
        }
        let target = Target::capture(db, &owner, &scope.chat, scope.topic.as_deref(),
            Some((&message_id, row))).map_err(|_| Error::Conflict)?;
        Ok(Self { scope, owner, target, message_id })
    }
}

/// User-reviewed delivery options for an individual staged album.
pub struct Intent {
    pub caption: String,
    pub silent: bool,
    pub reply: Option<Reply>,
    pub schedule: Option<Schedule>,
}

/// Authenticated receipt for the distinct ordinary or scheduled album namespace.
pub enum Receipt {
    Sent { message_id: String },
    Scheduled { schedule_at: Timestamp, scheduled_message_ids: Vec<String> },
}

/// Admit an ordered album of original stages, send it once, and commit its exact
/// confirmed messages. Only a fresh invocation that commits all stages may send.
pub async fn execute(
    core: Arc<Core>,
    stages: Vec<VerifiedStageBinding>,
    intent: Intent,
    run: CancellationToken,
    stop: CancellationToken,
) -> Result<Receipt> {
    let Intent { caption, silent, reply, schedule } = intent;
    if !(2..=MAX_ITEMS).contains(&stages.len())
        || caption.len() > 4096
        || caption.chars().count() > 1024
    {
        return Err(Error::Conflict);
    }
    let scope = stages[0].manifest().scope.clone();
    let owner = stages[0].original_owner();
    let observed = owner.observation();
    if !matches!(scope.plugin.as_str(), "max" | "telegram")
        || (scope.plugin == "max" && scope.topic.is_some())
        || run.is_cancelled()
        || !core.accounts().owns_storage_observation(&observed)
        || reply.as_ref().is_some_and(|reply| reply.scope != scope || reply.owner != observed)
        || stages.iter().any(|stage| {
            stage.manifest().scope != scope || stage.original_owner().observation() != observed
        })
    {
        return Err(Error::Conflict);
    }
    let producer = if let Some(original) = &schedule {
        if silent || original.scope != scope || original.owner != observed || !original.live()
            || original.reply_id.as_deref() != reply.as_ref().map(|reply| reply.message_id.as_str())
            || reply.as_ref().is_some_and(|reply| original.target != reply.target)
        {
            return Err(Error::Conflict);
        }
        original.producer.clone()
    } else {
        core.host().source_producer(&scope.plugin, &scope.account).await.map_err(|_| Error::Unavailable)?
    };
    if run.is_cancelled() || producer.account() != scope.account || silent && !producer.supports_silent() {
        return Err(Error::Unavailable);
    }
    let plugin = scope.plugin.clone();
    let (stages, originals, items) = tokio::task::spawn_blocking(move || {
        let (originals, items) = preparation(&plugin, &stages)?;
        Ok::<_, Error>((stages, originals, items))
    })
    .await
    .map_err(|_| Error::Unavailable)??;
    let (reviewed_target, reply_to) = reply.map_or((None, None), |reply| {
        (Some(reply.target), Some(ReplyTarget { message_id: reply.message_id, ..Default::default() }))
    });
    let request = MessagesSendAlbumParams {
        account_id: scope.account,
        chat_id: scope.chat,
        topic_id: scope.topic,
        items,
        caption: (!caption.is_empty()).then_some(caption),
        silent: silent.then_some(true),
        reply_to,
        schedule_at: schedule.as_ref().map(|original| original.date),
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
            let target = match schedule.as_ref().map(|original| original.target.clone()).or(reviewed_target) {
                Some(target) => target,
                None => Target::capture(tx, &observed, &request.chat_id, request.topic_id.as_deref(), None)
                    .map_err(|_| Error::Conflict)?,
            };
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
                scheduled: schedule,
            };
            if !frame.fresh() { return Err(Error::Unavailable); }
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
            if let Some(schedule) = &frame.scheduled {
                tx.execute("INSERT INTO managed_scheduled_album (attempt_id,account_created_at,chat_id,topic_id,reply_id,schedule_at,stage_ids_json)
                    VALUES(?1,?2,?3,?4,?5,?6,?7)", params![frame.attempt, schedule.scope.account_created, frame.params.chat_id,
                    frame.params.topic_id, frame.params.reply_to.as_ref().map(|reply| &reply.message_id),
                    schedule.date.unix_millis(), frame.stage_ids_json()?]).map_err(ch_db::Error::from)?;
            }
            if !frame.fresh() { return Err(Error::Unavailable); }
            frame.check(tx)?;
            frame.check_receipt(tx)?;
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
        .call_album_once(frame.clone(), send.clone())
        .await
        .map_err(|_| Error::Unknown)?;
    let telegram = frame.producer.plugin() == "telegram";
    let messages = serde_json::from_value::<MessagesResult>(value)
        .ok()
        .and_then(|result| confirmed(frame.producer.plugin(), &frame.params, result.messages))
        .ok_or(Error::Unknown)?;
    let message_id = messages[0].id.clone();
    if let Some(schedule_at) = frame.params.schedule_at {
        let grouped_id = messages[0].grouped_id.clone().ok_or(Error::Unknown)?;
        let scheduled_message_ids: Vec<_> = messages.into_iter().map(|message| message.id).collect();
        let result_ids = serde_json::to_string(&scheduled_message_ids).map_err(|_| Error::Unknown)?;
        core.managed_proofs().with_transaction(move |full| {
            let db = full.transaction();
            frame.check(db)?;
            frame.check_receipt(db)?;
            if db.execute("UPDATE managed_scheduled_album SET result_ids_json=?2,grouped_id=?3
                WHERE attempt_id=?1 AND result_ids_json IS NULL", params![frame.attempt,result_ids,grouped_id])
                .map_err(ch_db::Error::from)? != 1 || db.execute(
                "UPDATE managed_album_attempt SET message_id=?2 WHERE id=?1 AND message_id IS NULL",
                params![frame.attempt,message_id]).map_err(ch_db::Error::from)? != 1
            {
                return Err(Error::Unknown);
            }
            frame.check(db)?;
            Ok(())
        }).await.map_err(|_| Error::Unknown)?.map_err(|_| Error::Unknown)?;
        drop(send);
        return Ok(Receipt::Scheduled { schedule_at, scheduled_message_ids });
    }
    let receipt_id = message_id.clone();
    let applied = core
        .managed_proofs()
        .with_transaction(move |full| {
            let db = full.transaction();
            frame.check(db)?;
            frame.check_receipt(db)?;
            let owner = frame.owner.observation();
            let conversation = if telegram {
                Some(
                    ch_db::get_conversation(db, &frame.params.account_id, &frame.params.chat_id)?
                        .ok_or(Error::Unknown)?
                        .id,
                )
            } else {
                None
            };
            let mut applied = Vec::with_capacity(messages.len());
            for message in &messages {
                let same_content = |existing: &ch_db::MessageRow| {
                    existing.ext == message.ext
                        && (!telegram
                            || (!existing.is_scheduled
                                && existing.grouped_id == message.grouped_id
                                && existing.text.as_deref().unwrap_or_default()
                                    == message.text.as_deref().unwrap_or_default()
                                && existing.media.as_ref().map(|media| &media.kind)
                                    == message.media.as_ref().map(|media| &media.kind)))
                };
                if let Some(conversation) = conversation
                    && ch_db::history_message_suppressed(db, conversation, &message.id, false)?
                {
                    return Err(Error::Unknown);
                }
                let item = full
                    .ingest()
                    .apply_confirmed_send_in(
                        db,
                        (&owner, &frame.owner),
                        &frame.target,
                        message,
                        "local.album_sent",
                        same_content,
                    )
                    .map_err(|_| Error::Unknown)?;
                if let Some(conversation) = conversation {
                    let stored = ch_db::get_message(db, conversation, &message.id)?;
                    if !stored.is_some_and(|row| {
                        row.direction == "out"
                            && row.deleted_at.is_none()
                            && row.topic_id == message.topic_id
                            && row.sent_at == message.sent_at.unix_millis()
                            && row
                                .sender_id
                                .as_ref()
                                .zip(message.sender_id.as_ref())
                                .is_none_or(|(cached, confirmed)| cached == confirmed)
                            && same_content(&row)
                    }) {
                        return Err(Error::Unknown);
                    }
                }
                applied.push(item);
            }
            let changed = db.execute(
                "UPDATE managed_album_attempt SET message_id=?2 WHERE id=?1 AND message_id IS NULL",
                params![frame.attempt, receipt_id],
            ).map_err(ch_db::Error::from)?;
            if changed != 1 {
                return Err(Error::Unknown);
            }
            frame.check(db)?;
            Ok(applied)
        })
        .await
        .map_err(|_| Error::Unknown)?
        .map_err(|_: Error| Error::Unknown)?;
    for item in applied {
        core.bus().publish_local("album_send", item);
    }
    // A clear may capture the thread only after the actual send AND cache publication.
    drop(send);
    Ok(Receipt::Sent { message_id })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn scheduled_telegram_receipt_requires_every_item_at_the_reviewed_date_and_reply() {
        let date = Timestamp::parse("2030-01-01T00:00:00.000Z").unwrap();
        let request = MessagesSendAlbumParams {
            account_id: "fixture".into(), chat_id: "chat".into(), topic_id: Some("41".into()),
            caption: Some("Queued album".into()), schedule_at: Some(date),
            reply_to: Some(ReplyTarget { message_id: "42".into(), ..Default::default() }),
            items: vec![AlbumItem { kind: Some(FileKind::Photo), ..Default::default() },
                AlbumItem { kind: Some(FileKind::Video), ..Default::default() }],
            ..Default::default()
        };
        let member = |id, kind, text| -> Message {
            serde_json::from_value(json!({"id":id,"chat_id":"chat","topic_id":"41","direction":"out",
                "sent_at":date,"is_scheduled":true,"grouped_id":"-5","text":text,
                "media":{"kind":kind},"reply_to":{"message_id":"42"}})).unwrap()
        };
        let photo = member("210", "photo", "Queued album");
        let video = member("209", "video", "");
        assert_eq!(confirmed("telegram", &request, vec![photo.clone(), video.clone()]).unwrap()[0].id, "210");
        assert!(confirmed("telegram", &request, vec![video.clone(), photo.clone()]).is_none());
        for (field, invalid) in [("is_scheduled", json!(false)), ("sent_at", json!("2030-01-01T00:00:01.000Z")),
            ("reply_to", json!({"message_id":"43"})), ("grouped_id", json!("-6"))] {
            let mut changed = serde_json::to_value(&video).unwrap();
            changed[field] = invalid;
            assert!(confirmed("telegram", &request, vec![photo.clone(), serde_json::from_value(changed).unwrap()]).is_none());
        }
    }

    #[test]
    fn telegram_receipt_requires_every_original_ordered_member_in_its_scope() {
        let request = MessagesSendAlbumParams {
            account_id: "fixture".into(),
            chat_id: "-1000000000008".into(),
            topic_id: Some("42".into()),
            caption: Some("Album".into()),
            items: vec![
                AlbumItem {
                    kind: Some(FileKind::Video),
                    ..Default::default()
                },
                AlbumItem {
                    kind: Some(FileKind::Photo),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let member = |id, kind, text| -> Message {
            serde_json::from_value(json!({
                "id": id, "chat_id": request.chat_id, "topic_id": "42", "direction": "out",
                "sent_at": "2026-01-01T00:00:00.000Z", "grouped_id": "-99",
                "text": text, "media": {"kind":kind},
            }))
            .unwrap()
        };
        let first = member("201", "video", "Album");
        let second = member("202", "photo", "");
        assert_eq!(
            confirmed("telegram", &request, vec![first.clone(), second.clone()]).unwrap()[1].id,
            "202"
        );
        assert!(confirmed("telegram", &request, vec![first.clone()]).is_none());
        assert!(confirmed("telegram", &request, vec![second.clone(), first.clone()]).is_none());
        for (field, value) in [
            ("id", json!("201")),
            ("chat_id", json!("-1000000000009")),
            ("topic_id", json!("43")),
            ("grouped_id", json!("-100")),
            ("direction", json!("in")),
            ("is_scheduled", json!(true)),
            ("text", json!("Album")),
            ("media", json!({"kind":"photo","path":"/fixture"})),
        ] {
            let mut item = serde_json::to_value(&second).unwrap();
            item[field] = value;
            let wrong = serde_json::from_value(item).unwrap();
            assert!(
                confirmed("telegram", &request, vec![first.clone(), wrong]).is_none(),
                "{field}"
            );
        }

        let mut replied = request;
        replied.reply_to = Some(ReplyTarget { message_id: "17".into(), ..Default::default() });
        let mut members = vec![first, second];
        assert!(confirmed("telegram", &replied, members.clone()).is_none());
        for member in &mut members {
            member.reply_to = Some(serde_json::from_value(json!({"message_id":"17"})).unwrap());
        }
        assert!(confirmed("telegram", &replied, members.clone()).is_some());
        members[1].reply_to.as_mut().unwrap().message_id = "42".into();
        assert!(confirmed("telegram", &replied, members).is_none());
    }
}
