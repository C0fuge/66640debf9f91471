//! Synchronous database helpers for the history service: thread windows by `(sent_at, rowid)`
//! key, gap edges resolved to keys, and gap row updates.

use ch_db::types::{HistoryGapRow, MessageRow};
use ch_db::{Millis, Result};
use rusqlite::{Connection, OptionalExtension, params};

/// Position of a message in a thread: `(sent_at, message.id)`, the order `list_messages` uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Key(pub Millis, pub i64);

impl Key {
    /// Just before every message sent at `at` (so `rows_older(Key::at(t))` = `sent_at < t`).
    pub fn at(at: Millis) -> Self {
        Self(at, i64::MIN)
    }
}

/// An open gap with its edges resolved. Messages strictly between `lo` and `hi` are incomplete.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedGap {
    pub row: HistoryGapRow,
    /// Key of `after_message_id` (the newest message known to precede the hole).
    pub lo: Key,
    /// Key of `before_message_id`; when that is absent (or gone) the hole is degenerate and
    /// sits right above `lo` (`hi = (lo.sent_at, lo.id + 1)`): nothing is hidden, but a marker is
    /// shown and the gap is still filled.
    pub hi: Key,
}

const WHERE_THREAD: &str = "conversation_id = ?1 AND (?2 IS NULL OR topic_id = ?2) \
    AND is_scheduled = 0 AND (?3 = 1 OR deleted_at IS NULL)";

fn load(conn: &Connection, ids: Vec<i64>) -> Result<Vec<MessageRow>> {
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        if let Some(m) = ch_db::get_message_by_id(conn, id)? {
            out.push(m);
        }
    }
    Ok(out)
}

fn ids(conn: &Connection, sql: &str, p: &[&dyn rusqlite::ToSql]) -> Result<Vec<i64>> {
    let mut stmt = conn.prepare_cached(sql)?;
    let rows = stmt.query_map(p, |r| r.get::<_, i64>(0))?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// Messages with `floor <= key < below`, newest first.
#[allow(clippy::too_many_arguments)]
pub fn rows_older(
    conn: &Connection,
    conv: i64,
    topic: Option<&str>,
    below: Option<Key>,
    floor: Option<Key>,
    limit: u32,
    include_deleted: bool,
) -> Result<Vec<MessageRow>> {
    let sql = format!(
        "SELECT id FROM message WHERE {WHERE_THREAD}
           AND (?4 IS NULL OR sent_at < ?4 OR (sent_at = ?4 AND id < ?5))
           AND (?6 IS NULL OR sent_at > ?6 OR (sent_at = ?6 AND id >= ?7))
         ORDER BY sent_at DESC, id DESC LIMIT ?8"
    );
    let v = ids(
        conn,
        &sql,
        params![
            conv,
            topic,
            include_deleted,
            below.map(|k| k.0),
            below.map(|k| k.1),
            floor.map(|k| k.0),
            floor.map(|k| k.1),
            limit
        ],
    )?;
    load(conn, v)
}

/// Messages with `above < key <= ceil`, oldest first.
#[allow(clippy::too_many_arguments)]
pub fn rows_newer(
    conn: &Connection,
    conv: i64,
    topic: Option<&str>,
    above: Key,
    ceil: Option<Key>,
    limit: u32,
    include_deleted: bool,
) -> Result<Vec<MessageRow>> {
    let sql = format!(
        "SELECT id FROM message WHERE {WHERE_THREAD}
           AND (sent_at > ?4 OR (sent_at = ?4 AND id > ?5))
           AND (?6 IS NULL OR sent_at < ?6 OR (sent_at = ?6 AND id <= ?7))
         ORDER BY sent_at ASC, id ASC LIMIT ?8"
    );
    let v = ids(
        conn,
        &sql,
        params![
            conv,
            topic,
            include_deleted,
            above.0,
            above.1,
            ceil.map(|k| k.0),
            ceil.map(|k| k.1),
            limit
        ],
    )?;
    load(conn, v)
}

/// Key of a stored message by platform id.
pub fn key_of(
    conn: &Connection,
    conv: i64,
    topic: Option<&str>,
    message_id: &str,
) -> Result<Option<Key>> {
    Ok(conn
        .prepare_cached(
            "SELECT sent_at, id FROM message WHERE conversation_id = ?1 AND message_id = ?2 AND (?3 IS NULL OR topic_id = ?3)",
        )?
        .query_row(params![conv, message_id, topic], |r| Ok(Key(r.get(0)?, r.get(1)?)))
        .optional()?)
}

/// The newest platform message of a thread (local echoes and scheduled ones excluded,
/// tombstones included: they are known messages).
pub fn newest_platform(
    conn: &Connection,
    conv: i64,
    topic: Option<&str>,
) -> Result<Option<(Key, String)>> {
    Ok(conn
        .prepare_cached(
            "SELECT sent_at, id, message_id FROM message
             WHERE conversation_id = ?1 AND (?2 IS NULL OR topic_id = ?2) AND is_scheduled = 0
               AND message_id NOT LIKE 'local:%'
             ORDER BY sent_at DESC, id DESC LIMIT 1",
        )?
        .query_row(params![conv, topic], |r| {
            Ok((Key(r.get(0)?, r.get(1)?), r.get(2)?))
        })
        .optional()?)
}

/// The oldest platform message of a thread.
pub fn oldest_platform(
    conn: &Connection,
    conv: i64,
    topic: Option<&str>,
) -> Result<Option<(Key, String)>> {
    Ok(conn
        .prepare_cached(
            "SELECT sent_at, id, message_id FROM message
             WHERE conversation_id = ?1 AND (?2 IS NULL OR topic_id = ?2) AND is_scheduled = 0
               AND message_id NOT LIKE 'local:%'
             ORDER BY sent_at ASC, id ASC LIMIT 1",
        )?
        .query_row(params![conv, topic], |r| {
            Ok((Key(r.get(0)?, r.get(1)?), r.get(2)?))
        })
        .optional()?)
}

/// Open gaps with edges resolved inside their thread. Invalid edges are skipped, never
/// repaired or deleted by a read operation.
pub fn resolved_gaps(conn: &Connection, conv: i64, topic_key: &str) -> Result<Vec<ResolvedGap>> {
    let mut out = Vec::new();
    for row in ch_db::list_history_gaps(conn, conv, topic_key)? {
        let topic = (!topic_key.is_empty()).then_some(topic_key);
        let Some(lo) = key_of(conn, conv, topic, &row.after_message_id)? else {
            tracing::warn!(gap = row.id, "history gap has no lower edge in its thread");
            continue;
        };
        let hi = match &row.before_message_id {
            Some(b) => key_of(conn, conv, topic, b)?,
            None => None,
        }
        .filter(|hi| *hi > lo)
        .unwrap_or(Key(lo.0, lo.1.saturating_add(1)));
        out.push(ResolvedGap { row, lo, hi });
    }
    Ok(out)
}

/// One gap by id. Verify ownership before resolving edges; foreign or corrupt rows are
/// errors, and this function never writes to the database.
pub fn resolved_gap(
    conn: &Connection,
    gap_id: i64,
    expected_conv: Option<i64>,
    expected_topic: &str,
) -> Result<Option<ResolvedGap>> {
    let Some((conv, topic)): Option<(i64, String)> = conn
        .prepare_cached("SELECT conversation_id, topic_id FROM history_gap WHERE id = ?1")?
        .query_row([gap_id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?
    else {
        return Ok(None);
    };
    if expected_conv != Some(conv) || topic != expected_topic {
        return Err(ch_db::Error::Invalid(
            "history gap belongs to another thread".into(),
        ));
    }
    let gap = resolved_gaps(conn, conv, &topic)?
        .into_iter()
        .find(|g| g.row.id == gap_id);
    gap.map(Some)
        .ok_or_else(|| ch_db::Error::Invalid("history gap has no lower edge in its thread".into()))
}

/// Move a gap's edges and paging cursor.
pub fn update_gap(
    conn: &Connection,
    id: i64,
    after: &str,
    before: Option<&str>,
    cursor: Option<&str>,
    now: Millis,
) -> Result<()> {
    conn.prepare_cached(
        "UPDATE history_gap SET after_message_id = ?2, before_message_id = ?3, cursor = ?4, updated_at = ?5
         WHERE id = ?1",
    )?
    .execute(params![id, after, before, cursor, now])?;
    Ok(())
}

/// A background candidate carries the generation of its original listing.
pub struct GapCandidate {
    pub gap_id:i64,pub account_id:String,pub chat_id:String,pub topic_id:String,
    pub generation:ch_db::HistoryGeneration,
}
/// Every open gap, least recently worked on first, with original generation.
pub fn all_gaps(conn:&Connection)->Result<Vec<GapCandidate>> {
    let mut stmt=conn.prepare_cached("SELECT g.id,c.account_id,c.chat_id,g.topic_id,g.conversation_id,s.incarnation,s.generation,s.watermark
        FROM history_gap g JOIN conversation c ON c.id=g.conversation_id
        JOIN conversation_clear_state s ON s.conversation_id=c.id ORDER BY g.updated_at,g.id")?;
    let rows=stmt.query_map([],|r|Ok(GapCandidate {gap_id:r.get(0)?,account_id:r.get(1)?,chat_id:r.get(2)?,topic_id:r.get(3)?,
        generation:ch_db::HistoryGeneration {conversation_id:r.get(4)?,incarnation:r.get(5)?,generation:r.get(6)?,watermark:r.get(7)?}}))?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub struct CachedGapSides {
    pub containing: Option<ResolvedGap>,
    pub lower: Option<ResolvedGap>,
    pub upper: Option<ResolvedGap>,
}

/// The containing gap, or the nearest barrier on either side of an exact key.
/// At most three rows are materialized regardless of the account's gap count.
/// Resolution matches `resolved_gaps`: orphan lower edges are skipped; absent or
/// reversed upper edges retain a degenerate marker immediately above the lower.
pub fn cached_gap_sides(
    conn: &Connection,
    conv: i64,
    topic_key: &str,
    anchor: Key,
) -> Result<CachedGapSides> {
    fn one(
        conn: &Connection,
        conv: i64,
        topic_key: &str,
        anchor: Key,
        boundary: &str,
    ) -> Result<Option<ResolvedGap>> {
        let sql = format!(
            "WITH edges AS (
                SELECT g.id, g.conversation_id, g.topic_id, g.after_message_id,
                       g.before_message_id, g.cursor, g.created_at, g.updated_at,
                       lo.sent_at AS lo_at, lo.id AS lo_id,
                       CASE WHEN hi.sent_at > lo.sent_at OR (hi.sent_at = lo.sent_at AND hi.id > lo.id)
                            THEN hi.sent_at ELSE lo.sent_at END AS hi_at,
                       CASE WHEN hi.sent_at > lo.sent_at OR (hi.sent_at = lo.sent_at AND hi.id > lo.id)
                            THEN hi.id ELSE CASE WHEN lo.id = 9223372036854775807 THEN lo.id ELSE lo.id + 1 END END AS hi_id
                FROM history_gap g
                JOIN message lo ON lo.conversation_id = g.conversation_id
                    AND lo.message_id = g.after_message_id AND (?2 = '' OR lo.topic_id = ?2)
                LEFT JOIN message hi ON hi.conversation_id = g.conversation_id
                    AND hi.message_id = g.before_message_id AND (?2 = '' OR hi.topic_id = ?2)
                WHERE g.conversation_id = ?1 AND g.topic_id = ?2
             ) SELECT id, conversation_id, topic_id, after_message_id, before_message_id,
                      cursor, created_at, updated_at, lo_at, lo_id, hi_at, hi_id
               FROM edges {boundary} LIMIT 1"
        );
        Ok(conn.prepare_cached(&sql)?.query_row(params![conv, topic_key, anchor.0, anchor.1], |row| {
            Ok(ResolvedGap {
                row: HistoryGapRow { id: row.get(0)?, conversation_id: row.get(1)?, topic_id: row.get(2)?,
                    after_message_id: row.get(3)?, before_message_id: row.get(4)?, cursor: row.get(5)?,
                    created_at: row.get(6)?, updated_at: row.get(7)? },
                lo: Key(row.get(8)?, row.get(9)?), hi: Key(row.get(10)?, row.get(11)?),
            })
        }).optional()?)
    }
    let containing = one(conn, conv, topic_key, anchor,
        "WHERE (lo_at, lo_id) < (?3, ?4) AND (hi_at, hi_id) > (?3, ?4)
         ORDER BY lo_at DESC, lo_id DESC, hi_at, hi_id, id")?;
    if containing.is_some() { return Ok(CachedGapSides { containing, lower: None, upper: None }); }
    let lower = one(conn, conv, topic_key, anchor,
        "WHERE (hi_at, hi_id) <= (?3, ?4) AND (lo_at, lo_id) < (?3, ?4)
         ORDER BY hi_at DESC, hi_id DESC, lo_at DESC, lo_id DESC, id")?;
    let upper = one(conn, conv, topic_key, anchor,
        "WHERE (lo_at, lo_id) >= (?3, ?4) AND (hi_at, hi_id) > (?3, ?4)
         ORDER BY lo_at, lo_id, hi_at, hi_id, id")?;
    Ok(CachedGapSides { containing: None, lower, upper })
}

/// Resolve only the addressed ordinary cache scope; unrelated stored metadata
/// (drafts/ext/permissions) is not loaded or interpreted for this read.
pub fn cached_conversation(conn: &Connection, account: &str, chat: &str, topic: Option<&str>) -> Result<Option<i64>> {
    Ok(conn.prepare_cached(
        "SELECT c.id FROM conversation c WHERE c.account_id = ?1 AND c.chat_id = ?2 AND c.is_gone = 0
         AND (?3 IS NULL OR EXISTS (SELECT 1 FROM topic t
              WHERE t.conversation_id = c.id AND t.topic_id = ?3 AND t.is_gone = 0))",
    )?.query_row(params![account, chat, topic], |row| row.get(0)).optional()?)
}
