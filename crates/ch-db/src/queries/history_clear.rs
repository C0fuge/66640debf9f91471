//! Durable ordinary-history suppression and per-incarnation page generations.
use crate::{Error, Result};
use rusqlite::{Connection, params};

/// A captured local generation. Descriptive only; it grants no clear authority.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct HistoryGeneration {
    /// Original conversation row.
    pub conversation_id: i64,
    /// Nonreusable database incarnation.
    pub incarnation: i64,
    /// Monotone local History generation.
    pub generation: i64,
    /// Greatest acknowledged positive signed32 canonical ID.
    pub watermark: i32,
}
/// Capture current durable state without creating a conversation.
pub fn history_generation(conn: &Connection, conversation_id: i64) -> Result<HistoryGeneration> {
    Ok(conn.query_row("SELECT incarnation,generation,watermark FROM conversation_clear_state WHERE conversation_id=?1",
        [conversation_id],|r|Ok(HistoryGeneration {conversation_id,incarnation:r.get(0)?,generation:r.get(1)?,watermark:r.get(2)?}))?)
}
/// Check a captured generation on the actual database connection.
pub fn check_history_generation(conn: &Connection, original: &HistoryGeneration) -> Result<()> {
    if history_generation(conn, original.conversation_id)? != *original {
        return Err(Error::Invalid("history generation changed".into()));
    }
    Ok(())
}
/// Strict positive signed32 decimal platform ID, without coercion or aliases.
pub fn canonical_history_id(id: &str) -> Option<i32> {
    id.parse::<i32>()
        .ok()
        .filter(|n| *n > 0 && n.to_string() == id)
}
/// Whether an ordinary observation must be suppressed by this incarnation.
/// Scheduled and local records are independent of ordinary history.
pub fn history_message_suppressed(
    conn: &Connection,
    conv: i64,
    id: &str,
    scheduled: bool,
) -> Result<bool> {
    if scheduled || id.starts_with("local:") {
        return Ok(false);
    }
    let state = history_generation(conn, conv)?;
    Ok(state.watermark > 0 && canonical_history_id(id).is_none_or(|id| id <= state.watermark))
}
/// Refuse unsupported cached scope and all unresolved outgoing work. Retained
/// successful deliveries and scheduled/local records are never deleted here.
pub fn history_clear_preflight(conn: &Connection, conv: i64) -> Result<()> {
    let row = super::get_conversation_by_id(conn, conv)?
        .ok_or_else(|| Error::Invalid("chat disappeared".into()))?;
    let busy:bool=conn.query_row("SELECT
      EXISTS(SELECT 1 FROM outbox WHERE account_id=?1 AND chat_id=?2 AND state NOT IN ('sent','cancelled'))
      OR EXISTS(SELECT 1 FROM sticker_send WHERE account_id=?1 AND (json_extract(target_json,'$.chat.remote') IS NULL OR json_extract(target_json,'$.chat.remote')=?2) AND phase IN ('queued','sending','unknown'))
      OR EXISTS(SELECT 1 FROM topic WHERE conversation_id=?3)
      OR EXISTS(SELECT 1 FROM message WHERE conversation_id=?3 AND topic_id IS NOT NULL)
      OR EXISTS(SELECT 1 FROM message WHERE conversation_id=?3 AND is_scheduled=0 AND message_id LIKE 'local:%')",
      params![row.account_id,row.chat_id,conv],|r|r.get(0))?;
    if busy {
        return Err(Error::Invalid(
            "chat has unresolved outgoing work or unsupported topics".into(),
        ));
    }
    let mut ids = conn.prepare_cached(
        "SELECT message_id FROM message WHERE conversation_id=?1 AND is_scheduled=0",
    )?;
    let ids = ids.query_map([conv], |r| r.get::<_, String>(0))?;
    for id in ids {
        if canonical_history_id(&id?).is_none() {
            return Err(Error::Invalid("noncanonical ordinary history ID".into()));
        }
    }
    Ok(())
}
/// Transactional storage primitive, NOT an ACK grant. Core calls this only from
/// its sealed original-owner ACK transaction under the real send fence. All
/// deletions use the existing canonical helper (cascade/FTS/reference clocks).
pub fn clear_history_in_transaction(
    conn: &Connection,
    original: &HistoryGeneration,
    boundary: i32,
) -> Result<Vec<String>> {
    if conn.is_autocommit() || boundary <= 0 {
        return Err(Error::Invalid(
            "clear requires an original writer transaction and positive boundary".into(),
        ));
    }
    check_history_generation(conn, original)?;
    history_clear_preflight(conn, original.conversation_id)?;
    let rows = super::collect(
        conn,
        "SELECT id,message_id FROM message WHERE conversation_id=?1 AND is_scheduled=0 AND message_id NOT LIKE 'local:%' AND CAST(message_id AS INTEGER)<=?2",
        &[&original.conversation_id, &boundary],
        |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)),
    )?;
    for (id, _) in &rows {
        super::delete_message(conn, *id)?;
    }
    conn.execute(
        "DELETE FROM history_gap WHERE conversation_id=?1",
        [original.conversation_id],
    )?;
    conn.execute(
        "DELETE FROM history_state WHERE conversation_id=?1",
        [original.conversation_id],
    )?;
    if conn.execute("UPDATE conversation_clear_state SET watermark=max(watermark,?2),generation=generation+1 WHERE incarnation=?1 AND generation=?3",
        params![original.incarnation,boundary,original.generation])?!=1 {
        return Err(Error::Invalid("history clear owner changed".into()));
    }
    Ok(rows.into_iter().map(|(_, id)| id).collect())
}
