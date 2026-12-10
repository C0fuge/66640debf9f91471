//! Cached additions to the chat-list row shared by every list source.
use crate::wire::{Failure, Result};
use ch_db::{ConversationRow, rusqlite::Connection};
use serde_json::{Value, json};

const PREVIEW_SCALARS: usize = 256;
const CHAT_BATCH: usize = 256;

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
}

impl CachedFields {
    fn project(self, chat: ConversationRow) -> Value {
        let mut row = super::chat(chat);
        if let Some(draft) = self.draft.as_deref().and_then(one_line) {
            row["draftPreview"] = json!(draft);
        }
        let ordinary = self
            .message_id
            .as_deref()
            .is_some_and(|id| ch_protocol::common::is_valid_id(id) && !id.starts_with("local:"));
        if ordinary && self.direction.as_deref() == Some("out") {
            row["lastMessageFromSelf"] = json!(true);
        } else if ordinary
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
// and the sender joins on (account_id, user_id). No message JSON is read here.
// Mirror Ingest's preview_of for ordinary rows: media kind or "text", plus up
// to 160 text scalars. Embedded NUL is excluded because SQLite's substr stops
// there while the Rust preview does not. Without the summary's native message
// id, a timestamp tie or a gap that can cover that point prevents attribution.
const CACHED_CHAT_FIELDS: &str =
    "SELECT c.id, d.text, m.message_id, m.direction, m.sender_id, m.sender_name, h.display_name
       FROM json_each(?1) AS ids
       JOIN conversation AS c ON c.id=ids.value
       LEFT JOIN draft AS d ON d.conversation_id=c.id AND d.topic_id=''
       LEFT JOIN conversation_clear_state AS cleared ON cleared.conversation_id=c.id
       LEFT JOIN message AS m ON c.kind='group' AND NOT c.is_self_chat
          AND m.id=(SELECT top.id FROM message AS top
            WHERE top.conversation_id=c.id AND top.deleted_at IS NULL AND NOT top.is_scheduled
            ORDER BY top.sent_at DESC, top.id DESC LIMIT 1)
          AND m.sent_at=c.last_message_at AND m.action_json IS NULL
          AND (m.delivery IS NULL OR m.delivery NOT IN ('sending','failed'))
          AND COALESCE(m.media_kind,'text')=c.last_message_kind
          AND instr(COALESCE(m.text,''),char(0))=0
          AND NULLIF(substr(m.text,1,160),'') IS c.last_message_preview
          AND (COALESCE(cleared.watermark,0)=0
            OR (CAST(m.message_id AS INTEGER)>cleared.watermark
              AND CAST(m.message_id AS INTEGER)<=2147483647
              AND CAST(CAST(m.message_id AS INTEGER) AS TEXT)=m.message_id))
          AND NOT EXISTS(SELECT 1 FROM message AS tie
            WHERE tie.conversation_id=c.id AND tie.sent_at=m.sent_at AND tie.id<>m.id
              AND tie.deleted_at IS NULL AND NOT tie.is_scheduled)
          AND NOT EXISTS(SELECT 1 FROM history_gap AS gap
            WHERE gap.conversation_id=c.id
              AND NOT EXISTS(SELECT 1 FROM message AS bound
                WHERE bound.conversation_id=c.id AND bound.message_id=gap.before_message_id
                  AND (gap.topic_id='' OR bound.topic_id=gap.topic_id)
                  AND (bound.sent_at,bound.id)<=(m.sent_at,m.id)))
       LEFT JOIN platform_handle AS h ON h.account_id=c.account_id AND h.user_id=m.sender_id
       ORDER BY ids.key";

fn read_batch(conn: &Connection, ids: &[i64]) -> Result<Vec<(i64, CachedFields)>> {
    let ids = serde_json::to_string(ids).map_err(|_| Failure::Internal)?;
    let mut statement = conn
        .prepare_cached(CACHED_CHAT_FIELDS)
        .map_err(ch_db::Error::from)?;
    let rows = statement
        .query_map([ids], |row| {
            Ok((
                row.get(0)?,
                CachedFields {
                    draft: row.get(1)?,
                    message_id: row.get(2)?,
                    direction: row.get(3)?,
                    sender_id: row.get(4)?,
                    sender_name: row.get(5)?,
                    handle_name: row.get(6)?,
                },
            ))
        })
        .map_err(ch_db::Error::from)?;
    rows.collect::<ch_db::rusqlite::Result<_>>()
        .map_err(|e| ch_db::Error::from(e).into())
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
