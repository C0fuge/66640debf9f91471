//! Cached additions to the chat-list row shared by every list source.
use crate::{
    service_timeline,
    wire::{Failure, Result, Thread},
};
use ch_db::{ConversationRow, rusqlite::Connection};
use ch_protocol::dto::{Media, ServiceAction};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{path::PathBuf, sync::OnceLock};

const PREVIEW_SCALARS: usize = 256;
const CHAT_BATCH: usize = 256;

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum ThumbnailKind {
    Photo,
    Video,
    Gif,
    VideoNote,
    Sticker,
}

#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ChatThumbnail {
    message_id: String,
    row_key: String,
    revision: String,
    kind: ThumbnailKind,
}

impl ChatThumbnail {
    pub(crate) fn valid(&self) -> bool {
        native_id(&self.message_id)
            && self
                .row_key
                .parse::<i64>()
                .is_ok_and(|id| id > 0 && id.to_string() == self.row_key)
            && self.revision.len() == 64
            && self
                .revision
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    }
}

impl ThumbnailKind {
    fn from_wire(kind: &str) -> Option<Self> {
        Some(match kind {
            "photo" => Self::Photo,
            "video" => Self::Video,
            "gif" => Self::Gif,
            "video_note" => Self::VideoNote,
            "sticker" => Self::Sticker,
            _ => return None,
        })
    }
}

fn native_id(id: &str) -> bool {
    ch_protocol::common::is_valid_id(id) && !id.starts_with("local:")
}

struct ThumbnailCandidate {
    token: ChatThumbnail,
    paths: Vec<PathBuf>,
}

fn thumbnail_paths(media: &Media, kind: ThumbnailKind) -> Vec<PathBuf> {
    let thumb = media.thumb_path.as_deref();
    let full_photo = (kind == ThumbnailKind::Photo)
        .then_some(media.path.as_deref())
        .flatten();
    [thumb, full_photo.filter(|path| Some(*path) != thumb)]
        .into_iter()
        .flatten()
        .filter(|path| path.len() <= 8192 && std::path::Path::new(path).is_absolute())
        .map(PathBuf::from)
        .collect()
}

fn thumbnail_revision(identity: &Value) -> Option<String> {
    static SECRET: OnceLock<Option<[u8; 32]>> = OnceLock::new();
    let key = SECRET
        .get_or_init(|| {
            let mut key = [0; 32];
            getrandom::fill(&mut key).ok().map(|()| key)
        })
        .as_ref()?;
    let mut digest = Sha256::new();
    digest.update(key);
    digest.update(identity.to_string().as_bytes());
    Some(format!("{:x}", digest.finalize()))
}

fn one_line(value: &str) -> Option<String> {
    let mut preview: String = value
        .split(|c: char| c.is_whitespace() || c == '\u{feff}')
        .filter(|word| !word.is_empty())
        .flat_map(|word| std::iter::once(' ').chain(word.chars()))
        .skip(1)
        .take(PREVIEW_SCALARS)
        .collect();
    if preview.ends_with(' ') {
        preview.pop();
    }
    (!preview.is_empty()).then_some(preview)
}

struct CachedFields {
    draft: Option<String>,
    message_id: Option<String>,
    direction: Option<String>,
    sender_id: Option<String>,
    sender_name: Option<String>,
    handle_name: Option<String>,
    sender_title: Option<String>,
    action: Option<String>,
    thumbnail: Option<ThumbnailCandidate>,
}

impl CachedFields {
    fn project(self, chat: ConversationRow) -> Value {
        let group = chat.kind == "group" && !chat.is_self_chat;
        let mut row = super::chat(chat);
        if let Some(draft) = self.draft.as_deref().and_then(one_line) {
            row["draftPreview"] = json!(draft);
        }
        let native_row = self.message_id.as_deref().is_some_and(native_id);
        if let Some(thumbnail) = self.thumbnail {
            row["lastMessageThumbnail"] = json!(thumbnail.token);
        }
        if let Some(action) = self.action {
            if native_row
                && let Some(direction @ ("out" | "in")) = self.direction.as_deref()
                && let Ok(action) = serde_json::from_str::<ServiceAction>(&action)
            {
                row["lastMessageKind"] = json!(format!(
                    "action:{}",
                    service_timeline::label_kind(&action.kind)
                ));
                row["lastMessageServiceAction"] = service_timeline::action_view(
                    &action,
                    direction,
                    self.sender_id.as_deref(),
                    self.sender_name
                        .as_deref()
                        .or(self.sender_title.as_deref())
                        .or(self.handle_name.as_deref()),
                );
            }
        } else if group && native_row && self.direction.as_deref() == Some("out") {
            row["lastMessageFromSelf"] = json!(true);
        } else if group
            && native_row
            && self.direction.as_deref() == Some("in")
            && self
                .sender_id
                .as_deref()
                .is_some_and(ch_protocol::common::is_valid_id)
            && let Some(sender) = self
                .handle_name
                .as_deref()
                .and_then(one_line)
                .or_else(|| self.sender_name.as_deref().and_then(one_line))
        {
            row["lastMessageSender"] = json!(sender);
        }
        row
    }
}

// One prepared query per bounded list batch. The top-message and timestamp-tie
// probes use ix_message_thread, the draft joins on (conversation_id, topic_id)
// and the sender joins on (account_id, user_id). Only the unique matched service
// candidate supplies bounded action JSON.
// Mirror Ingest's preview_of for ordinary rows: media kind or "text", plus up
// to 160 text scalars. Embedded NUL is excluded because SQLite's substr stops
// there while the Rust preview does not. A gap prevents attribution at that
// point. Service summaries only accept ties with rows of a different preview
// family, such as a same-second ordinary message cached by sparse navigation.
const CACHED_CHAT_FIELDS: &str =
    "SELECT c.id, d.text, m.message_id, m.direction, m.sender_id, m.sender_name, h.display_name,
            m.sender_title, m.action_json,
            CASE WHEN NOT c.is_gone AND m.action_json IS NULL
              AND m.media_kind IN ('photo','video','gif','video_note','sticker')
              AND length(CAST(m.media_json AS BLOB))<=32768 AND cleared.incarnation IS NOT NULL
              AND (m.topic_id IS NULL OR topic.id IS NOT NULL)
              THEN m.media_json END,
            m.id, m.created_at, m.updated_at, m.sent_at, c.created_at, a.created_at, a.plugin_id, a.me_user_id,
            cleared.incarnation, cleared.generation, cleared.watermark, c.account_id, c.chat_id, m.topic_id,
            c.last_message_kind, topic.id, topic.created_at
       FROM json_each(?1) AS ids
       JOIN conversation AS c ON c.id=ids.value
       JOIN account AS a ON a.account_id=c.account_id
       LEFT JOIN draft AS d ON d.conversation_id=c.id AND d.topic_id=''
       LEFT JOIN conversation_clear_state AS cleared ON cleared.conversation_id=c.id
       LEFT JOIN message AS m ON (c.last_message_kind='service' OR c.last_message_kind GLOB 'action:*'
            OR (c.kind='group' AND NOT c.is_self_chat)
            OR c.last_message_kind IN ('photo','video','gif','video_note','sticker'))
          AND m.id=(SELECT top.id FROM message AS top
            WHERE top.conversation_id=c.id AND top.deleted_at IS NULL AND NOT top.is_scheduled
              AND (NOT (c.last_message_kind='service' OR c.last_message_kind GLOB 'action:*')
                OR top.sent_at>c.last_message_at OR top.action_json IS NOT NULL)
            ORDER BY top.sent_at DESC, top.id DESC LIMIT 1)
          AND m.sent_at=c.last_message_at
          AND (m.delivery IS NULL OR m.delivery NOT IN ('sending','failed'))
          AND (CASE
            WHEN m.action_json IS NULL THEN ((c.kind='group' AND NOT c.is_self_chat)
              OR m.media_kind IN ('photo','video','gif','video_note','sticker'))
              AND COALESCE(m.media_kind,'text')=c.last_message_kind
              AND instr(COALESCE(m.text,''),char(0))=0
              AND NULLIF(substr(m.text,1,160),'') IS c.last_message_preview
            WHEN length(CAST(m.action_json AS BLOB))<=65536 AND json_valid(m.action_json) THEN
              (c.last_message_kind='service'
                AND instr(COALESCE(m.text,''),char(0))=0
                AND COALESCE(NULLIF(substr(m.text,1,160),''),json_extract(m.action_json,'$.text')) IS c.last_message_preview)
              OR (c.last_message_kind=('action:'||json_extract(m.action_json,'$.kind'))
                AND COALESCE(NULLIF(m.sender_name,''),NULLIF(m.sender_title,'')) IS c.last_message_preview)
            ELSE 0 END)
          AND (COALESCE(cleared.watermark,0)=0
            OR (CAST(m.message_id AS INTEGER)>cleared.watermark
              AND CAST(m.message_id AS INTEGER)<=2147483647
              AND CAST(CAST(m.message_id AS INTEGER) AS TEXT)=m.message_id))
          AND NOT EXISTS(SELECT 1 FROM message AS tie
            WHERE tie.conversation_id=c.id AND tie.sent_at=m.sent_at AND tie.id<>m.id
              AND (m.action_json IS NULL OR tie.action_json IS NOT NULL)
              AND tie.deleted_at IS NULL AND NOT tie.is_scheduled)
          AND NOT EXISTS(SELECT 1 FROM history_gap AS gap
            WHERE gap.conversation_id=c.id
              AND NOT EXISTS(SELECT 1 FROM message AS bound
                WHERE bound.conversation_id=c.id AND bound.message_id=gap.before_message_id
                  AND (gap.topic_id='' OR bound.topic_id=gap.topic_id)
                  AND (bound.sent_at,bound.id)<=(m.sent_at,m.id)))
       LEFT JOIN platform_handle AS h ON h.account_id=c.account_id AND h.user_id=m.sender_id
       LEFT JOIN topic ON topic.conversation_id=c.id AND topic.topic_id=m.topic_id AND NOT topic.is_gone
       ORDER BY ids.key";

fn read_thumbnail(
    row: &ch_db::rusqlite::Row<'_>,
    message: Option<&str>,
    direction: Option<&str>,
) -> ch_db::rusqlite::Result<Option<ThumbnailCandidate>> {
    if !cfg!(target_os = "linux") {
        return Ok(None);
    }
    let Some(message) = message
        .filter(|id| native_id(id))
        .filter(|_| matches!(direction, Some("in" | "out")))
    else {
        return Ok(None);
    };
    let Some(raw) = row.get::<_, Option<String>>(9)? else {
        return Ok(None);
    };
    let Ok(media) = serde_json::from_str::<Media>(&raw) else {
        return Ok(None);
    };
    let Some(kind) = ThumbnailKind::from_wire(media.kind.as_str()) else {
        return Ok(None);
    };
    if row.get::<_, Option<String>>(24)?.as_deref() != Some(media.kind.as_str()) {
        return Ok(None);
    }
    let paths = thumbnail_paths(&media, kind);
    if media.has_spoiler || paths.is_empty() {
        return Ok(None);
    }
    let row_id = row.get::<_, i64>(10)?;
    if row_id <= 0 {
        return Ok(None);
    }
    let topic = row.get::<_, Option<String>>(23)?;
    if topic.as_deref().is_some_and(|id| !native_id(id)) {
        return Ok(None);
    }
    let identity = json!([
        "chat-thumbnail-v1",
        row.get::<_, String>(21)?,
        row.get::<_, String>(22)?,
        row.get::<_, i64>(15)?,
        row.get::<_, String>(16)?,
        row.get::<_, Option<String>>(17)?,
        row.get::<_, i64>(0)?,
        row.get::<_, i64>(14)?,
        row.get::<_, i64>(18)?,
        row.get::<_, i64>(19)?,
        row.get::<_, i64>(20)?,
        row_id,
        message,
        row.get::<_, i64>(11)?,
        row.get::<_, i64>(12)?,
        row.get::<_, i64>(13)?,
        topic,
        row.get::<_, Option<i64>>(25)?,
        row.get::<_, Option<i64>>(26)?,
        direction,
        raw
    ]);
    Ok(
        thumbnail_revision(&identity).map(|revision| ThumbnailCandidate {
            token: ChatThumbnail {
                message_id: message.into(),
                row_key: row_id.to_string(),
                revision,
                kind,
            },
            paths,
        }),
    )
}

fn read_batch(conn: &Connection, ids: &[i64]) -> Result<Vec<(i64, CachedFields)>> {
    let ids = serde_json::to_string(ids).map_err(|_| Failure::Internal)?;
    let mut statement = conn
        .prepare_cached(CACHED_CHAT_FIELDS)
        .map_err(ch_db::Error::from)?;
    let rows = statement
        .query_map([ids], |row| {
            let message_id: Option<String> = row.get(2)?;
            let direction: Option<String> = row.get(3)?;
            let thumbnail = read_thumbnail(row, message_id.as_deref(), direction.as_deref())?;
            Ok((
                row.get(0)?,
                CachedFields {
                    draft: row.get(1)?,
                    message_id,
                    direction,
                    sender_id: row.get(4)?,
                    sender_name: row.get(5)?,
                    handle_name: row.get(6)?,
                    sender_title: row.get(7)?,
                    action: row.get(8)?,
                    thumbnail,
                },
            ))
        })
        .map_err(ch_db::Error::from)?;
    rows.collect::<ch_db::rusqlite::Result<_>>()
        .map_err(|e| ch_db::Error::from(e).into())
}

pub(crate) fn chat_thumbnail_paths(
    conn: &Connection,
    thread: &Thread,
    thumbnail: &ChatThumbnail,
) -> Result<Vec<PathBuf>> {
    let chat = ch_db::get_conversation(conn, &thread.account_id, &thread.chat_id)?
        .filter(|chat| !chat.is_gone)
        .ok_or(Failure::Missing)?;
    let (id, fields) = read_batch(conn, &[chat.id])?
        .pop()
        .ok_or(Failure::Missing)?;
    let candidate = fields
        .thumbnail
        .filter(|item| id == chat.id && item.token == *thumbnail)
        .ok_or(Failure::Conflict)?;
    Ok(candidate.paths)
}

pub(crate) fn cached_chats(conn: &Connection, chats: Vec<ConversationRow>) -> Result<Vec<Value>> {
    let mut rows = Vec::with_capacity(chats.len());
    let mut chats = chats.into_iter();
    loop {
        let batch: Vec<_> = chats.by_ref().take(CHAT_BATCH).collect();
        if batch.is_empty() {
            return Ok(rows);
        }
        let ids: Vec<_> = batch.iter().map(|chat| chat.id).collect();
        let fields = read_batch(conn, &ids)?;
        if fields.len() != batch.len() {
            return Err(Failure::Conflict);
        }
        for (chat, (id, fields)) in batch.into_iter().zip(fields) {
            if chat.id != id {
                return Err(Failure::Conflict);
            }
            rows.push(fields.project(chat));
        }
    }
}

/// Folder membership streams its own bounded and byte-budgeted results.
pub(crate) fn cached_chat(conn: &Connection, chat: ConversationRow) -> Result<Value> {
    let (id, fields) = read_batch(conn, &[chat.id])?
        .pop()
        .ok_or(Failure::Conflict)?;
    if id != chat.id {
        return Err(Failure::Conflict);
    }
    Ok(fields.project(chat))
}

#[cfg(test)]
#[path = "chat_rows_tests.rs"]
mod tests;
