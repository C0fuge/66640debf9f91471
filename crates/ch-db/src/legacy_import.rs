//! Offline import of the legacy Contact Hub cache into a fresh snapshot.

use std::{collections::BTreeMap, path::Path};

use ch_protocol::{
    common::is_valid_id,
    dto::{ServiceAction, ServiceActionKind},
};
use rusqlite::{Connection, params_from_iter, types::Value};

use crate::{
    backup::{self, BackupError},
    migrations, now_millis,
};

#[path = "legacy_import_metadata.rs"]
mod metadata;

/// Row counts from the consistent legacy database snapshot read by the importer.
#[derive(Debug, Default, serde::Serialize)]
pub struct ImportReport {
    /// Records carried into the new database, by table.
    pub imported: BTreeMap<&'static str, u64>,
    /// Records outside the implemented mapping, by legacy table.
    pub skipped: BTreeMap<&'static str, u64>,
    /// Number of disabled archive accounts created for imported platforms.
    pub archive_accounts: u64,
}

/// Copy the mapped legacy cache to a new private SQLite file.
///
/// The legacy file is opened read-only and no real account is started. The
/// output cannot be named `hub.db`. Its accounts are disabled and its outbox
/// is empty. The operation never copies session files, secrets or cached paths.
pub fn create(source: &Path, output: &Path) -> Result<ImportReport, BackupError> {
    backup::stage_database(output, |destination| {
        let source = backup::open_read_only(source)?;
        let read = source.unchecked_transaction()?;
        for table in [
            "person",
            "category",
            "person_category",
            "platform_handle",
            "conversation",
            "message",
        ] {
            if !real_table(&read, table)? {
                return Err(BackupError::Invalid(
                    "the legacy database is missing a required table",
                ));
            }
        }
        destination.pragma_update(None, "foreign_keys", "ON")?;
        migrations::run(destination, migrations::LATEST)?;
        let write = destination.transaction()?;
        let mut report = ImportReport::default();
        import_accounts(&read, &write, &mut report)?;
        for mapping in MAPPINGS {
            if mapping.optional && !real_table(&read, mapping.table)? {
                continue;
            }
            let total = row_count(&read, mapping.table)?;
            let imported = copy_rows(&read, &write, mapping.read, mapping.write)?;
            report.imported.insert(mapping.table, imported);
            report.skipped.insert(mapping.table, total - imported);
        }
        metadata::import(&read, &write, &mut report)?;
        import_wallpaper_presets(&read, &write)?;
        import_message_actions(&read, &write)?;
        write.commit()?;
        read.commit()?;
        Ok(report)
    })
}

fn account_slot(id: &str) -> Option<(&'static str, &'static str, u64)> {
    let (plugin, name, suffix) = if let Some(suffix) = id.strip_prefix("telegram") {
        ("telegram", "Telegram", suffix)
    } else {
        ("max", "MAX", id.strip_prefix("max")?)
    };
    if suffix.is_empty() {
        return Some((plugin, name, 1));
    }
    let slot = suffix.parse::<u64>().ok()?;
    (slot > 1 && slot.to_string() == suffix).then_some((plugin, name, slot))
}

fn import_accounts(
    read: &Connection,
    write: &Connection,
    report: &mut ImportReport,
) -> Result<(), BackupError> {
    // The transaction's source file is opened read-only. Track verified slot
    // names in a private SQLite temp table shared by all scope predicates.
    read.execute_batch("CREATE TEMP TABLE legacy_account_map(platform TEXT PRIMARY KEY)")?;
    let mut ids = std::collections::BTreeSet::new();
    for table in ["platform_handle", "conversation", "folder", "presence_log"] {
        if !has_columns(read, table, &["platform"])? {
            continue;
        }
        let mut stmt = read.prepare(&format!("SELECT DISTINCT platform FROM main.{table}"))?;
        for id in stmt.query_map([], |row| row.get::<_, Option<String>>(0))? {
            if let Some(id) = id? {
                ids.insert(id);
            }
        }
    }
    let now = now_millis();
    for id in ids {
        let Some((plugin, name, slot)) = account_slot(&id) else {
            continue;
        };
        let label = if slot == 1 {
            format!("{name} archive")
        } else {
            format!("{name} {slot} archive")
        };
        write.execute(
            "INSERT INTO plugin (plugin_id, name, enabled, installed, first_seen_at, last_seen_at)
             VALUES (?1, ?2, 0, 0, ?3, ?3) ON CONFLICT(plugin_id) DO NOTHING",
            rusqlite::params![plugin, name, now],
        )?;
        write.execute(
            "INSERT INTO account (account_id, plugin_id, label, enabled, created_at, updated_at)
             VALUES (?1, ?2, ?3, 0, ?4, ?4)",
            rusqlite::params![format!("legacy-archive-{id}"), plugin, label, now],
        )?;
        read.execute(
            "INSERT INTO temp.legacy_account_map(platform) VALUES (?1)",
            [&id],
        )?;
        report.archive_accounts += 1;
    }
    Ok(())
}

fn real_table(connection: &Connection, name: &str) -> rusqlite::Result<bool> {
    connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_list WHERE schema='main' AND type='table' AND name=?1)",
        [name],
        |row| row.get(0),
    )
}

fn has_columns(connection: &Connection, table: &str, required: &[&str]) -> rusqlite::Result<bool> {
    if !real_table(connection, table)? {
        return Ok(false);
    }
    let mut query = connection.prepare_cached(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info(?1, 'main') WHERE name=?2)",
    )?;
    for column in required {
        if !query.query_row([table, column], |row| row.get::<_, bool>(0))? {
            return Ok(false);
        }
    }
    Ok(true)
}

fn row_count(connection: &Connection, table: &str) -> rusqlite::Result<u64> {
    // Names come only from the fixed mappings and the static omitted-table list.
    connection.query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
        let count = row.get::<_, i64>(0)?;
        u64::try_from(count).map_err(|_| rusqlite::Error::IntegralValueOutOfRange(0, count))
    })
}

fn copy_rows(
    source: &Connection,
    destination: &Connection,
    read: &str,
    write: &str,
) -> rusqlite::Result<u64> {
    let mut read = source.prepare(read)?;
    let mut write = destination.prepare(write)?;
    let width = read.column_count();
    let mut rows = read.query([])?;
    let mut count = 0;
    while let Some(row) = rows.next()? {
        let values = (0..width)
            .map(|column| row.get::<_, Value>(column))
            .collect::<rusqlite::Result<Vec<_>>>()?;
        write.execute(params_from_iter(values))?;
        count += 1;
    }
    Ok(count)
}

const MAX_ACTION_BYTES: i64 = 64 * 1024;

#[derive(serde::Deserialize)]
struct LegacyAction {
    kind: String,
    actor: Option<String>,
    targets: Option<Vec<String>>,
    extra: Option<LegacyActionExtra>,
}

#[derive(Default, serde::Deserialize)]
struct LegacyActionExtra {
    title: Option<String>,
    topic_title: Option<String>,
    msg_id: Option<String>,
    duration: Option<u64>,
    seconds: Option<u64>,
    video: Option<bool>,
    missed: Option<bool>,
}

fn legacy_action(raw: &str) -> Option<ServiceAction> {
    let LegacyAction {
        kind,
        actor,
        targets,
        extra,
    } = serde_json::from_str(raw).ok()?;
    if !is_valid_id(&kind) || kind.chars().any(char::is_control) || kind.trim().is_empty() {
        return None;
    }
    use ServiceActionKind as Kind;
    let kind = match Kind::from(kind) {
        Kind::Unknown(_) => Kind::Other,
        known => known,
    };
    let extra = extra.unwrap_or_default();
    let title = match kind {
        Kind::TopicCreated | Kind::TopicEdited => extra.topic_title,
        Kind::Other => None,
        _ => extra.title,
    };
    let seconds = match kind {
        Kind::TtlChanged => extra.seconds,
        Kind::Call => extra.duration,
        _ => None,
    };
    let message_id = if kind == Kind::Pinned {
        extra
            .msg_id
            .filter(|id| is_valid_id(id) && !id.starts_with("local:"))
    } else {
        None
    };
    let (video, missed) = if kind == Kind::Call {
        (extra.video, extra.missed)
    } else {
        (None, None)
    };
    Some(ServiceAction {
        kind,
        actor_id: actor.filter(|id| is_valid_id(id)),
        target_ids: targets.filter(|ids| ids.len() <= 256 && ids.iter().all(|id| is_valid_id(id))),
        title: title
            .filter(|title| !title.is_empty() && title.len() <= 4096 && !title.contains('\0')),
        message_id,
        seconds: seconds.filter(|seconds| u32::try_from(*seconds).is_ok()),
        video,
        missed,
        text: None,
    })
}

fn import_message_actions(read: &Connection, write: &Connection) -> Result<(), BackupError> {
    if !has_columns(read, "message", &["action_json"])? {
        return Ok(());
    }
    let mut query = read.prepare(
        "SELECT id, action_json FROM main.message
         WHERE typeof(action_json)='text' AND length(CAST(action_json AS BLOB)) BETWEEN 1 AND ?1",
    )?;
    // Archive message IDs already passed all platform, chat and message filters.
    let mut update = write.prepare("UPDATE message SET action_json=?2 WHERE id=?1")?;
    let mut rows = query.query([MAX_ACTION_BYTES])?;
    while let Some(row) = rows.next()? {
        let raw = row.get_ref(1)?;
        if let Some(action) = raw.as_str().ok().and_then(legacy_action) {
            let id: i64 = row.get(0)?;
            let encoded = serde_json::to_string(&action).map_err(crate::Error::from)?;
            update.execute(rusqlite::params![id, encoded])?;
        }
    }
    Ok(())
}

struct Mapping {
    table: &'static str,
    optional: bool,
    read: &'static str,
    write: &'static str,
}

// Legacy SQLAlchemy timestamps are UTC without a suffix in SQLite. Duplicate
// keys or missing required relationships abort the staged import. The same chat
// scope predicate is reused wherever child rows depend on an imported parent.
macro_rules! chat_scope {
    () => {
        "c.platform IN (SELECT platform FROM temp.legacy_account_map) AND c.kind IN ('dm','group','channel')
            AND length(CAST(c.platform_chat_id AS BLOB)) BETWEEN 1 AND 256"
    };
}

macro_rules! message_scope {
    () => {
        "m.platform = c.platform AND m.direction IN ('in','out')
            AND length(CAST(m.platform_message_id AS BLOB)) BETWEEN 1 AND 256
            AND m.platform_message_id NOT LIKE 'local:%'
            AND unixepoch(m.sent_at, 'subsec') IS NOT NULL"
    };
}

// Preserve only exact built-in choices from databases that have the optional
// legacy column. A legacy path grants no authority to copy or open a file.
fn import_wallpaper_presets(read: &Connection, write: &Connection) -> Result<(), BackupError> {
    if has_columns(read, "conversation", &["wallpaper"])? {
        copy_rows(
            read,
            write,
            concat!(
                "SELECT c.id, substr(c.wallpaper,9) FROM conversation c WHERE ",
                chat_scope!(),
                " AND c.wallpaper COLLATE BINARY IN ('builtin:dune','builtin:lagoon','builtin:orchard',
                    'builtin:dusk','builtin:ember','builtin:slate','builtin:honey','builtin:tide',
                    'builtin:thicket','builtin:paper')"
            ),
            "INSERT INTO conversation_wallpaper (conversation_id, version, preset) VALUES (?1,1,?2)",
        )?;
    }
    Ok(())
}

const MAPPINGS: &[Mapping] = &[
    Mapping {
        table: "person", optional: false,
        read: "SELECT id, display_name, notes, CAST(round(unixepoch(created_at,'subsec') * 1000) AS INTEGER),
                CAST(round(unixepoch(updated_at,'subsec') * 1000) AS INTEGER) FROM person",
        write: "INSERT INTO person (id, display_name, notes, created_at, updated_at) VALUES (?1,?2,?3,?4,?5)",
    },
    Mapping {
        table: "category", optional: false,
        read: "SELECT id, name, color, sort_order FROM category",
        write: "INSERT INTO category (id, name, color, sort_order) VALUES (?1,?2,?3,?4)",
    },
    Mapping {
        table: "person_category", optional: false,
        read: "SELECT person_id, category_id FROM person_category",
        write: "INSERT INTO person_category (person_id, category_id) VALUES (?1,?2)",
    },
    Mapping {
        table: "platform_handle", optional: false,
        read: "SELECT id, 'legacy-archive-' || platform, platform_user_id, person_id, display_name,
                username, phone, is_bot, is_contact,
                CAST(round(unixepoch(first_seen,'subsec') * 1000) AS INTEGER),
                CAST(round(unixepoch(last_seen,'subsec') * 1000) AS INTEGER)
               FROM platform_handle WHERE platform IN (SELECT platform FROM temp.legacy_account_map)
                 AND length(CAST(platform_user_id AS BLOB)) BETWEEN 1 AND 256",
        write: "INSERT INTO platform_handle (id, account_id, user_id, person_id, display_name, username,
                    phone, is_bot, is_contact, first_seen_at, last_seen_at)
                VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
    },
    Mapping {
        table: "conversation", optional: false,
        read: concat!("SELECT c.id, 'legacy-archive-' || c.platform, c.platform_chat_id, c.kind, c.title,
                    h.platform_user_id, c.is_archived, c.is_muted, c.is_pinned, c.unread_count,
                    c.unread_mentions, c.unread_reactions, c.forced_unread, c.read_max_id,
                    CAST(round(unixepoch(c.mute_until,'subsec') * 1000) AS INTEGER),
                    CAST(round(unixepoch(c.last_message_at,'subsec') * 1000) AS INTEGER),
                    CAST(round(unixepoch(c.last_read_at,'subsec') * 1000) AS INTEGER),
                    c.is_self_chat, c.member_count, c.can_post, c.is_forum, c.is_gone,
                    c.notify_override, c.last_message_preview, c.last_message_kind
               FROM conversation c LEFT JOIN platform_handle h ON h.id = c.handle_id
               AND h.platform = c.platform AND length(CAST(h.platform_user_id AS BLOB)) BETWEEN 1 AND 256
               WHERE ", chat_scope!()),
        write: "INSERT INTO conversation (id, account_id, chat_id, kind, title, peer_user_id, archived,
                   muted, pinned, unread_count, unread_mentions, unread_reactions, marked_unread,
                   read_inbox_max_id, mute_until, last_message_at, local_read_at, is_self_chat, member_count,
                   can_post, is_forum, is_gone, notify_override, last_message_preview, last_message_kind,
                   created_at, updated_at)
                VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25,0,0)",
    },
    Mapping {
        table: "topic", optional: true,
        read: concat!("SELECT t.id, t.conversation_id, t.platform_topic_id, t.title, t.icon_emoji, t.icon_color,
                   t.is_general, t.unread_count, t.is_pinned, t.is_closed,
                   CAST(round(unixepoch(t.last_message_at,'subsec') * 1000) AS INTEGER), t.last_message_preview
               FROM topic t JOIN conversation c ON c.id=t.conversation_id WHERE ", chat_scope!(),
               " AND length(CAST(t.platform_topic_id AS BLOB)) BETWEEN 1 AND 256"),
        write: "INSERT INTO topic (id,conversation_id,topic_id,title,icon_emoji,icon_color,is_general,
                    unread_count,pinned,closed,last_message_at,last_message_preview,created_at,updated_at)
                VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,0,0)",
    },
    Mapping {
        table: "message", optional: false,
        read: concat!("SELECT m.id,m.conversation_id,m.platform_message_id,nullif(m.topic_id,''),m.direction,
                  CAST(round(unixepoch(m.sent_at,'subsec') * 1000) AS INTEGER),
                  h.platform_user_id,coalesce(h.display_name,m.sender_label),m.sender_title,m.text,
                  CASE WHEN m.media_type IN ('photo','video','gif','sticker','voice','video_note','music','document','other')
                       THEN m.media_type WHEN m.media_type IS NOT NULL THEN 'other' END,
                  CASE WHEN m.reply_to_platform_id IS NOT NULL AND m.reply_to_platform_id != ''
                       THEN m.reply_to_platform_id END,
                  m.is_edited, CASE WHEN m.delivery_status IN ('sent','delivered','read') THEN m.delivery_status END,
                  m.is_pinned,m.is_deleted,m.mentioned,m.grouped_id,m.views,m.replies_count
               FROM message m JOIN conversation c ON c.id=m.conversation_id
               LEFT JOIN platform_handle h ON h.id=m.handle_id AND h.platform=m.platform
               AND length(CAST(h.platform_user_id AS BLOB)) BETWEEN 1 AND 256
               WHERE ", chat_scope!(), " AND ", message_scope!()),
        write: "INSERT INTO message (id,conversation_id,message_id,topic_id,direction,sent_at,sender_id,
                    sender_name,sender_title,text,media_kind,media_json,reply_to_id,reply_to_json,edited,
                    delivery,is_pinned,deleted_at,mentioned,grouped_id,views,replies_count,created_at,updated_at)
                VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,
                    CASE WHEN ?11 IS NOT NULL THEN json_object('kind',?11) END,
                    ?12,CASE WHEN ?12 IS NOT NULL THEN json_object('message_id',?12) END,
                    ?13,?14,?15,CASE WHEN ?16=1 THEN 0 END,?17,?18,?19,?20,?6,?6)",
    },
    Mapping {
        table: "message_version", optional: true,
        read: concat!("SELECT v.id,v.message_id,v.text,CAST(round(unixepoch(v.replaced_at,'subsec') * 1000) AS INTEGER)
               FROM message_version v JOIN message m ON m.id=v.message_id JOIN conversation c ON c.id=m.conversation_id
               WHERE ", chat_scope!(), " AND ", message_scope!()),
        write: "INSERT INTO message_version (id,message_id,text,replaced_at) VALUES (?1,?2,?3,?4)",
    },
];
