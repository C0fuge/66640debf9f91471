use std::collections::BTreeMap;

use ch_protocol::{
    common::is_valid_id,
    dto::{Entity, FolderIncludeKind, FolderRules},
};
use rusqlite::{Connection, params};

use super::{BackupError, ImportReport, copy_rows, has_columns, real_table, row_count};

pub(super) fn import(
    read: &Connection,
    write: &Connection,
    report: &mut ImportReport,
) -> Result<(), BackupError> {
    import_folders(read, write, report)?;
    import_presence(read, write, report)?;
    import_drafts(read, write, report)?;
    import_message_metadata(read, write)
}

fn record(report: &mut ImportReport, table: &'static str, total: u64, imported: u64) {
    report.imported.insert(table, imported);
    report.skipped.insert(table, total - imported);
}

fn import_folders(
    read: &Connection,
    write: &Connection,
    report: &mut ImportReport,
) -> Result<(), BackupError> {
    if real_table(read, "folder")? {
        let total = row_count(read, "folder")?;
        let imported = if has_columns(
            read,
            "folder",
            &[
                "id",
                "platform",
                "platform_folder_id",
                "title",
                "sort_order",
            ],
        )? {
            copy_folders(read, write)?
        } else {
            0
        };
        record(report, "folder", total, imported);
    }
    if real_table(read, "conversation_folder")? {
        let total = row_count(read, "conversation_folder")?;
        let mut imported = 0;
        if has_columns(
            read,
            "conversation_folder",
            &["folder_id", "conversation_id"],
        )? {
            let mut query =
                read.prepare("SELECT folder_id, conversation_id FROM main.conversation_folder")?;
            let mut insert = write.prepare(
                "INSERT INTO folder_chat(folder_account_id,folder_id,account_id,chat_id,source)
                 SELECT f.account_id,f.folder_id,c.account_id,c.chat_id,
                        CASE WHEN f.account_id='' THEN 'local' ELSE 'folder' END
                 FROM folder f, conversation c
                 WHERE f.id=?1 AND c.id=?2 AND (f.account_id='' OR f.account_id=c.account_id)",
            )?;
            let mut rows = query.query([])?;
            while let Some(row) = rows.next()? {
                let folder: i64 = row.get(0)?;
                let conversation: i64 = row.get(1)?;
                imported += u64::from(insert.execute(params![folder, conversation])? != 0);
            }
        }
        record(report, "conversation_folder", total, imported);
    }
    Ok(())
}

fn optional_columns(
    source: &Connection,
    table: &str,
    alias: &str,
    fields: &[&str],
) -> rusqlite::Result<String> {
    // Both the alias and the field names come from fixed call sites below.
    let columns = fields
        .iter()
        .map(|field| {
            has_columns(source, table, &[field]).map(|found| {
                if found {
                    format!("{alias}.{field}")
                } else {
                    "NULL".into()
                }
            })
        })
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(columns.join(","))
}

fn folder_rules(
    kinds: Option<String>,
    states: [bool; 3],
    excludes: Option<String>,
    pins: Option<String>,
) -> Result<Option<FolderRules>, BackupError> {
    let kinds = string_list(kinds)?;
    let include_kinds = kinds
        .into_iter()
        .map(|kind| match kind.as_str() {
            "contacts" => Ok(FolderIncludeKind::Contacts),
            "non_contacts" => Ok(FolderIncludeKind::NonContacts),
            "groups" => Ok(FolderIncludeKind::Groups),
            "broadcasts" | "channels" => Ok(FolderIncludeKind::Channels),
            "bots" => Ok(FolderIncludeKind::Bots),
            _ => Err(BackupError::Invalid("unrecognized legacy folder rule")),
        })
        .collect::<Result<Vec<_>, _>>()?;
    let exclude_chat_ids = string_list(excludes)?;
    let pinned_chat_ids = string_list(pins)?;
    if exclude_chat_ids
        .iter()
        .chain(&pinned_chat_ids)
        .any(|id| !is_valid_id(id))
    {
        return Err(BackupError::Invalid(
            "invalid chat ID in legacy folder rule",
        ));
    }
    let [exclude_muted, exclude_read, exclude_archived] = states;
    let rules = FolderRules {
        include_kinds: (!include_kinds.is_empty()).then_some(include_kinds),
        exclude_muted,
        exclude_read,
        exclude_archived,
        exclude_chat_ids: (!exclude_chat_ids.is_empty()).then_some(exclude_chat_ids),
        pinned_chat_ids: (!pinned_chat_ids.is_empty()).then_some(pinned_chat_ids),
    };
    Ok((rules != FolderRules::default()).then_some(rules))
}

fn string_list(raw: Option<String>) -> Result<Vec<String>, BackupError> {
    match raw {
        None => Ok(Vec::new()),
        Some(raw) => serde_json::from_str(&raw)
            .map_err(|_| BackupError::Invalid("invalid legacy folder rule array")),
    }
}

fn copy_folders(read: &Connection, write: &Connection) -> Result<u64, BackupError> {
    let extra = optional_columns(
        read,
        "folder",
        "f",
        &[
            "emoticon",
            "filter_kind",
            "include_kinds",
            "exclude_muted",
            "exclude_read",
            "exclude_archived",
            "exclude_chat_ids",
            "pinned_chat_ids",
            "is_shared",
        ],
    )?;
    let mut query = read.prepare(&format!(
        "SELECT f.id,f.platform,f.platform_folder_id,f.title,f.sort_order,{extra}
         FROM main.folder f
         WHERE f.platform='hub' OR f.platform IN (SELECT platform FROM temp.legacy_account_map)"
    ))?;
    let mut insert = write.prepare(
        "INSERT INTO folder(id,account_id,folder_id,title,position,emoticon,rules_json,is_shared,
                            ext_json,updated_at,kind,matching)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,0,?10,?11)",
    )?;
    let mut rows = query.query([])?;
    let mut count = 0;
    while let Some(row) = rows.next()? {
        let id: i64 = row.get(0)?;
        let platform: String = row.get(1)?;
        let folder: String = row.get(2)?;
        if !is_valid_id(&folder) {
            continue;
        }
        let title: String = row.get(3)?;
        let order: Option<i64> = row.get(4)?;
        let emoticon: Option<String> = row.get(5)?;
        let filter: Option<String> = row.get(6)?;
        let rules = folder_rules(
            row.get(7)?,
            [
                row.get::<_, Option<bool>>(8)?.unwrap_or(false),
                row.get::<_, Option<bool>>(9)?.unwrap_or(false),
                row.get::<_, Option<bool>>(10)?.unwrap_or(false),
            ],
            row.get(11)?,
            row.get(12)?,
        )?;
        let shared = row.get::<_, Option<bool>>(13)?.unwrap_or(false);
        let account = if platform == "hub" {
            String::new()
        } else {
            format!("legacy-archive-{platform}")
        };
        let telegram = matches!(super::account_slot(&platform), Some(("telegram", _, _)));
        let matching = if telegram { "telegram" } else { "generic" };
        let kind = if telegram && shared {
            "chatlist"
        } else {
            "custom"
        };
        if telegram && folder == "0" {
            // The old connector skipped DialogFilterDefault. ID 0 is
            // reserved by the new Telegram matching path.
            continue;
        }
        let native_filter = match filter.as_deref() {
            None => None,
            Some("channel") if matches!(super::account_slot(&platform), Some(("max", _, _))) => {
                Some(2)
            }
            Some("group") if matches!(super::account_slot(&platform), Some(("max", _, _))) => {
                Some(3)
            }
            Some("dm") if matches!(super::account_slot(&platform), Some(("max", _, _))) => Some(4),
            Some(_) => return Err(BackupError::Invalid("unrecognized legacy folder filter")),
        };
        let rules = rules
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(crate::Error::from)?;
        let ext =
            native_filter.map(|filter| serde_json::json!({"max":{"filters":[filter]}}).to_string());
        insert.execute(params![
            id, account, folder, title, order, emoticon, rules, shared, ext, kind, matching
        ])?;
        count += 1;
    }
    Ok(count)
}

fn import_presence(
    read: &Connection,
    write: &Connection,
    report: &mut ImportReport,
) -> Result<(), BackupError> {
    if !real_table(read, "presence_log")? {
        return Ok(());
    }
    let total = row_count(read, "presence_log")?;
    let imported = if has_columns(
        read,
        "presence_log",
        &["id", "platform", "platform_user_id", "seen_at", "kind"],
    )? {
        copy_rows(read, write,
            "SELECT id,'legacy-archive-' || platform,platform_user_id,
                    CAST(round(unixepoch(seen_at,'subsec') * 1000) AS INTEGER),kind
             FROM main.presence_log
             WHERE platform IN (SELECT platform FROM temp.legacy_account_map)
               AND length(CAST(platform_user_id AS BLOB)) BETWEEN 1 AND 256
               AND kind IN ('online','offline_was_online','typing','message','edit','read','reaction')
               AND unixepoch(seen_at,'subsec') IS NOT NULL",
            "INSERT INTO presence_log(id,account_id,user_id,at,kind) VALUES (?1,?2,?3,?4,?5)",
        )?
    } else {
        0
    };
    record(report, "presence_log", total, imported);
    Ok(())
}

#[derive(serde::Deserialize)]
struct LegacyDraft {
    text: String,
    #[serde(default)]
    entities: Option<serde_json::Value>,
}

fn import_drafts(
    read: &Connection,
    write: &Connection,
    report: &mut ImportReport,
) -> Result<(), BackupError> {
    let columns = optional_columns(read, "conversation", "c", &["draft", "draft_json"])?;
    let mut read = read.prepare(&format!("SELECT c.id,{columns} FROM main.conversation c"))?;
    let mut target = write.prepare("SELECT EXISTS(SELECT 1 FROM conversation WHERE id=?1)")?;
    let mut rows = read.query([])?;
    let mut total = 0;
    let mut imported = 0;
    while let Some(row) = rows.next()? {
        let conversation_id: i64 = row.get(0)?;
        let plain: Option<String> = row.get(1)?;
        let json: Option<String> = row.get(2)?;
        if plain.is_none() && json.is_none() {
            continue;
        }
        let mut drafts: BTreeMap<String, serde_json::Value> = json
            .as_deref()
            .and_then(|value| serde_json::from_str(value).ok())
            .unwrap_or_default();
        if let Some(text) = plain {
            let kept = drafts
                .get("")
                .and_then(|entry| entry.get("text"))
                .and_then(serde_json::Value::as_str);
            if text.is_empty() {
                drafts.remove("");
            } else if kept != Some(&text) {
                drafts.insert(String::new(), serde_json::json!({"text": text}));
            }
        }
        let present: bool = target.query_row([conversation_id], |row| row.get(0))?;
        for (topic_id, value) in drafts {
            total += 1;
            if !present || (!topic_id.is_empty() && !is_valid_id(&topic_id)) {
                continue;
            }
            let Ok(draft) = serde_json::from_value::<LegacyDraft>(value) else {
                continue;
            };
            if draft.text.is_empty() {
                continue;
            }
            crate::set_draft(
                write,
                &crate::types::DraftRow {
                    conversation_id,
                    topic_id,
                    entities: entities(&draft.text, draft.entities),
                    text: draft.text,
                    ..Default::default()
                },
            )?;
            imported += 1;
        }
    }
    record(report, "draft", total, imported);
    Ok(())
}

fn entities(text: &str, value: Option<serde_json::Value>) -> Option<Vec<Entity>> {
    let spans: Vec<Entity> = serde_json::from_value(value?).ok()?;
    let mut offset = 0;
    let boundaries: std::collections::BTreeSet<_> = std::iter::once(0)
        .chain(text.chars().map(|c| {
            offset += c.len_utf16() as u64;
            offset
        }))
        .collect();
    Some(
        spans
            .into_iter()
            .filter(|span| {
                span.length > 0
                    && boundaries.contains(&span.offset)
                    && span
                        .offset
                        .checked_add(span.length)
                        .is_some_and(|end| boundaries.contains(&end))
            })
            .collect(),
    )
}

fn import_message_metadata(read: &Connection, write: &Connection) -> Result<(), BackupError> {
    let columns = optional_columns(
        read,
        "message",
        "m",
        &[
            "entities_json",
            "media_mime",
            "media_bytes",
            "media_filename",
            "music_title",
            "music_performer",
            "music_duration",
            "waveform",
            "has_spoiler",
        ],
    )?;
    let mut query = read.prepare(&format!("SELECT m.id,m.text,{columns} FROM main.message m"))?;
    let mut target = write.prepare("SELECT media_json FROM message WHERE id=?1")?;
    let mut update =
        write.prepare("UPDATE message SET entities_json=?2,media_json=?3 WHERE id=?1")?;
    let mut rows = query.query([])?;
    use rusqlite::OptionalExtension;
    while let Some(row) = rows.next()? {
        let id: i64 = row.get(0)?;
        let raw: Option<Option<String>> = target.query_row([id], |row| row.get(0)).optional()?;
        let Some(raw) = raw else {
            continue;
        };
        let text: Option<String> = row.get(1)?;
        let json: Option<String> = row.get(2)?;
        let spans = text.as_deref().and_then(|text| {
            entities(
                text,
                json.as_deref()
                    .and_then(|value| serde_json::from_str(value).ok()),
            )
        });
        let spans = spans
            .map(|spans| serde_json::to_string(&spans))
            .transpose()
            .map_err(crate::Error::from)?;
        let media = if let Some(raw) = raw {
            let mut media: ch_protocol::dto::Media =
                serde_json::from_str(&raw).map_err(crate::Error::from)?;
            media.mime = row.get(3)?;
            media.bytes = row
                .get::<_, Option<i64>>(4)?
                .and_then(|bytes| u64::try_from(bytes).ok());
            media.filename = row.get(5)?;
            media.title = row.get(6)?;
            media.performer = row.get(7)?;
            media.duration = row
                .get::<_, Option<i64>>(8)?
                .and_then(|duration| u64::try_from(duration).ok());
            media.waveform = row
                .get::<_, Option<String>>(9)?
                .and_then(|value| serde_json::from_str::<Vec<u8>>(&value).ok())
                .filter(|samples| samples.len() <= 4096);
            media.has_spoiler = row.get::<_, Option<bool>>(10)?.unwrap_or(false);
            Some(serde_json::to_string(&media).map_err(crate::Error::from)?)
        } else {
            None
        };
        if spans.is_some() || media.is_some() {
            update.execute(params![id, spans, media])?;
        }
    }
    Ok(())
}
