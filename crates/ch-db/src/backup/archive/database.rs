use super::{
    CacheCandidate, CacheEntry, CacheProducer, INVALID, MAX_FILES, TOO_LARGE, member, safe_account,
};
use crate::backup::{
    BackupError, prepare_restored, verify_accounts_disabled, verify_passcode_absent,
};
use rusqlite::{Connection, OptionalExtension, params};
use std::path::{Path, PathBuf};

const FIRST_ARCHIVE_SCHEMA: i64 = 20;

pub(super) struct Mapping {
    pub account: String,
    pub source: String,
    pub destination: String,
    pub bytes: u64,
}

fn index_kind(kind: &str) -> bool {
    matches!(kind, "avatar" | "thumb" | "full")
        || kind
            .strip_prefix("attachment:")
            .is_some_and(|id| super::lower_hex(id, 64))
}

// Thumbnails and avatars have only a visible-reference/index observation.
// Downloads also require a durable producer receipt checked at the held FD.
const CURRENT_REFERENCE: &str = "(
    (m.kind='avatar' AND m.message_id IS NULL AND (
       EXISTS(SELECT 1 FROM main.conversation c WHERE c.account_id=m.account_id AND c.avatar_path=m.path)
       OR EXISTS(SELECT 1 FROM main.platform_handle h WHERE h.account_id=m.account_id AND h.avatar_path=m.path)
    ))
    OR EXISTS(
       SELECT 1 FROM main.message h JOIN main.conversation c ON c.id=h.conversation_id
       WHERE h.id=m.message_id AND c.account_id=m.account_id
       AND CASE m.kind
           WHEN 'thumb' THEN json_extract(h.media_json,'$.thumb_path')=m.path
           WHEN 'full' THEN json_extract(h.media_json,'$.path')=m.path
           ELSE m.kind GLOB 'attachment:*'
       END
    )
)";

pub(super) fn candidates(database: &Connection) -> Result<Vec<CacheCandidate>, BackupError> {
    let mut statement = database.prepare(&format!(
        "SELECT m.path,m.account_id,a.plugin_id,a.created_at,m.kind,m.message_id,m.bytes,
                CASE WHEN m.kind NOT IN ('avatar','thumb') THEN p.value_json END
         FROM main.media_file m JOIN main.account a USING(account_id)
         LEFT JOIN main.settings p ON p.key=?2||m.path AND length(CAST(p.value_json AS BLOB))<=2048
         WHERE a.plugin_id IN ('telegram','max')
         AND (m.kind IN ('avatar','thumb','full') OR m.kind GLOB 'attachment:*')
         AND length(CAST(m.path AS BLOB)) <= 4096
         AND NOT EXISTS (SELECT 1 FROM main.settings s WHERE key = ?1 || m.path)
         AND CASE WHEN m.kind IN ('avatar','thumb') THEN m.bytes>0 ELSE p.value_json IS NOT NULL END
         AND {CURRENT_REFERENCE}
         ORDER BY m.path LIMIT ?3",
    ))?;
    let mut rows = statement.query(params![
        crate::CACHE_EVICTION_SETTING_PREFIX,
        crate::CACHE_PROVENANCE_SETTING_PREFIX,
        (MAX_FILES + 1) as i64
    ])?;
    let mut result = Vec::new();
    let mut scanned = 0;
    while let Some(row) = rows.next()? {
        scanned += 1;
        if scanned > MAX_FILES {
            return Err(TOO_LARGE);
        }
        let source = PathBuf::from(row.get::<_, String>(0)?);
        let account: String = row.get(1)?;
        let producer = CacheProducer::from_plugin(&row.get::<_, String>(2)?).ok_or(INVALID)?;
        let kind: String = row.get(4)?;
        if !source.is_absolute()
            || !safe_account(&account)
            || !index_kind(&kind)
            || !source
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| producer.accepts_index_entry(&kind, name))
        {
            continue;
        }
        result.push(CacheCandidate {
            account,
            account_created: row.get(3)?,
            producer,
            source,
            kind,
            message: row.get(5)?,
            indexed_bytes: row.get(6)?,
            provenance: row.get(7)?,
        });
    }
    Ok(result)
}

pub(super) fn matches_current_index(
    database: &Connection,
    candidate: &CacheCandidate,
) -> Result<bool, BackupError> {
    Ok(database.query_row(
        &format!(
            "SELECT EXISTS(
               SELECT 1 FROM main.media_file m JOIN main.account a USING(account_id)
               LEFT JOIN main.settings p ON p.key=?10||m.path
               WHERE m.path=?1 AND m.account_id=?2 AND m.kind=?3
                 AND a.plugin_id=?4 AND a.created_at=?5 AND m.message_id IS ?6 AND m.bytes IS ?7
                 AND (m.kind IN ('avatar','thumb') OR p.value_json = ?8)
                 AND NOT EXISTS (SELECT 1 FROM main.settings s WHERE s.key=?9||m.path)
                 AND {CURRENT_REFERENCE}
             )",
        ),
        params![
            candidate.source.to_str().ok_or(INVALID)?,
            candidate.account,
            candidate.kind,
            candidate.producer.plugin(),
            candidate.account_created,
            candidate.message,
            candidate.indexed_bytes,
            candidate.provenance,
            crate::CACHE_EVICTION_SETTING_PREFIX,
            crate::CACHE_PROVENANCE_SETTING_PREFIX,
        ],
        |row| row.get(0),
    )?)
}

pub(super) fn verify_schema(database: &Connection) -> Result<(), BackupError> {
    // An archive may hold data from another host. Its SQLite file must have the
    // supported application schema, with no supplied triggers, views or columns.
    // Validate before applying any updates or making this database a live profile.
    let version = crate::migrations::current_version(database)?;
    if !(FIRST_ARCHIVE_SCHEMA..=crate::migrations::LATEST).contains(&version) {
        return Err(BackupError::Invalid("unsupported archive database schema"));
    }
    let reference = Connection::open_in_memory()?;
    crate::migrations::run(&reference, version)?;
    let read = |connection: &Connection| -> Result<Vec<_>, rusqlite::Error> {
        // ANALYZE can create these exact optimizer tables in a valid profile.
        // Every other record, including reserved-prefix names, must match.
        let mut statement = connection.prepare(
            "SELECT type,name,tbl_name,sql FROM main.sqlite_schema
             WHERE NOT (
                type='table' AND name=tbl_name AND (
                    (name='sqlite_stat1' AND sql IS 'CREATE TABLE sqlite_stat1(tbl,idx,stat)')
                    OR (name='sqlite_stat4' AND sql IS 'CREATE TABLE sqlite_stat4(tbl,idx,neq,nlt,ndlt,sample)')
                )
             )
             ORDER BY type,name",
        )?;
        statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<String>>(3)?,
                ))
            })?
            .collect()
    };
    if read(database)? != read(&reference)? {
        return Err(BackupError::Invalid(
            "archive database schema differs from Contact Hub",
        ));
    }
    let mut statement = database.prepare("SELECT account_id FROM main.account")?;
    let mut accounts = statement.query([])?;
    while let Some(row) = accounts.next()? {
        if !safe_account(&row.get::<_, String>(0)?) {
            return Err(INVALID);
        }
    }
    Ok(())
}

pub(super) fn validate_manifest(
    database: &Connection,
    files: &[CacheEntry],
    destination: &Path,
) -> Result<Vec<Mapping>, BackupError> {
    let count: i64 =
        database.query_row("SELECT count(*) FROM main.media_file", [], |row| row.get(0))?;
    if count != files.len() as i64 {
        return Err(INVALID);
    }
    let mut indexed = database.prepare(
        "SELECT m.kind,m.bytes FROM main.media_file m JOIN main.account a USING(account_id)
         WHERE m.path=?1 AND m.account_id=?2 AND a.plugin_id=?3
          AND (m.message_id IS NULL OR EXISTS(
             SELECT 1 FROM main.message h JOIN main.conversation c ON c.id=h.conversation_id
             WHERE h.id=m.message_id AND c.account_id=m.account_id))",
    )?;
    files
        .iter()
        .enumerate()
        .map(|(index, file)| {
            let source = member(index);
            let exact = indexed
                .query_row(
                    params![source, file.account, file.producer.plugin()],
                    |row| {
                        let kind: String = row.get(0)?;
                        Ok(index_kind(&kind)
                            && file.producer.accepts_index_entry(&kind, &file.name)
                            && row.get::<_, Option<i64>>(1)? == Some(file.contents.bytes as i64))
                    },
                )
                .optional()?;
            if exact != Some(true) {
                return Err(INVALID);
            }
            Ok(Mapping {
                account: file.account.clone(),
                source,
                destination: destination
                    .join(file.relative_path())
                    .to_str()
                    .ok_or(INVALID)?
                    .to_owned(),
                bytes: file.contents.bytes,
            })
        })
        .collect()
}

pub(super) fn sanitize(database: &Connection, files: &[Mapping]) -> Result<(), BackupError> {
    prepare_restored(database, false)?;
    let tx = database.unchecked_transaction()?;
    tx.execute_batch(
        "CREATE TEMP TABLE archive_path (
            source TEXT PRIMARY KEY, destination TEXT NOT NULL UNIQUE,
            account TEXT NOT NULL, bytes INTEGER NOT NULL
         ) WITHOUT ROWID;",
    )?;
    {
        let mut insert = tx.prepare("INSERT INTO temp.archive_path VALUES (?1,?2,?3,?4)")?;
        for file in files {
            insert.execute(params![
                file.source,
                file.destination,
                file.account,
                i64::try_from(file.bytes).map_err(|_| TOO_LARGE)?
            ])?;
        }
    }
    tx.execute_batch(
        "DELETE FROM main.media_file
         WHERE NOT EXISTS (SELECT 1 FROM temp.archive_path p WHERE p.source=media_file.path AND p.account=media_file.account_id);
         UPDATE main.media_file AS m
         SET (path,bytes) = (SELECT p.destination,p.bytes FROM temp.archive_path p
                             WHERE p.source=m.path AND p.account=m.account_id);
         UPDATE main.conversation AS c SET avatar_path=(
             SELECT destination FROM temp.archive_path WHERE source=c.avatar_path AND account=c.account_id
         ) WHERE c.avatar_path IS NOT NULL;
         UPDATE main.platform_handle AS h SET avatar_path=(
             SELECT destination FROM temp.archive_path WHERE source=h.avatar_path AND account=h.account_id
         ) WHERE h.avatar_path IS NOT NULL;
         UPDATE main.plugin SET install_dir=NULL, icon_path=NULL;
         UPDATE main.message SET delivery='failed'
             WHERE message_id GLOB 'local:*' AND delivery IN ('sending','pending');

         DELETE FROM main.managed_outbox_dispatch;
         DELETE FROM main.outbox;
         DELETE FROM main.sticker_send;
         DELETE FROM main.managed_scheduled_album;
         DELETE FROM main.managed_album_member;
         DELETE FROM main.managed_album_attempt;
         DELETE FROM main.managed_sent_receipt;
         DELETE FROM main.managed_ready_receipt;
         DELETE FROM main.managed_ready_retirement;
         DELETE FROM main.managed_ready_retained;
         DELETE FROM main.managed_stage_publication;
         DELETE FROM main.managed_source_retirement;
         DELETE FROM main.managed_source_retained;
         DELETE FROM main.managed_ref;
         DELETE FROM main.managed_ref_row;
         UPDATE main.managed_ref_clock SET revision=0 WHERE singleton=1;
         DELETE FROM main.managed_ref_coverage;
         INSERT INTO main.managed_ref_coverage(consumer_kind) VALUES
             ('message'),('message_version'),('outbox'),('media_file'),
             ('conversation'),('platform_handle'),('plugin');
         DELETE FROM main.managed_retirement;
         DELETE FROM main.managed_dispatch;
         DELETE FROM main.managed_producer;
         DELETE FROM main.managed_source;",
    )?;
    tx.execute(
        "DELETE FROM main.settings WHERE key IN ('app.download_destination.v1','local.profile-keyring.v1')
           OR substr(key,1,length(?1))=?1 OR substr(key,1,length(?2))=?2",
        params![
            crate::CACHE_EVICTION_SETTING_PREFIX,
            crate::CACHE_PROVENANCE_SETTING_PREFIX
        ],
    )?;
    // Optimizer samples can contain old indexed cache paths. Keep the native
    // table definitions, and let SQLite regenerate samples for the new paths.
    for table in ["sqlite_stat1", "sqlite_stat4"] {
        let present: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM main.sqlite_schema WHERE type='table' AND name=?1)",
            [table],
            |row| row.get(0),
        )?;
        if present {
            tx.execute(&format!("DELETE FROM main.{table}"), [])?;
        }
    }
    rewrite_json_paths(
        &tx,
        "message",
        "media_json",
        "(SELECT c.account_id FROM main.conversation c WHERE c.id=record.conversation_id)",
        &["$.path", "$.thumb_path"],
    )?;
    rewrite_json_paths(
        &tx,
        "message",
        "link_preview_json",
        "(SELECT c.account_id FROM main.conversation c WHERE c.id=record.conversation_id)",
        &["$.thumb_path", "$.media.path", "$.media.thumb_path"],
    )?;
    rewrite_json_paths(
        &tx,
        "message_version",
        "media_json",
        "(SELECT c.account_id FROM main.message m JOIN main.conversation c ON c.id=m.conversation_id WHERE m.id=record.message_id)",
        &["$.path", "$.thumb_path"],
    )?;
    tx.execute_batch("DROP TABLE temp.archive_path")?;
    tx.commit()?;
    super::super::scrub_passcode(database)?;
    super::super::require_canonical_triggers(database)?;
    verify_accounts_disabled(database)?;
    verify_passcode_absent(database)?;
    let orphan: bool = database.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_foreign_key_check)",
        [],
        |r| r.get(0),
    )?;
    if orphan {
        return Err(INVALID);
    }
    Ok(())
}

fn rewrite_json_paths(
    database: &Connection,
    table: &str,
    column: &str,
    account: &str,
    slots: &[&str],
) -> Result<(), BackupError> {
    // Only the known local path slots are rewritten. Other message/media
    // metadata survives unchanged, and an uncopied local path becomes null.
    let mut arguments = vec![format!("record.{column}")];
    let mut conditions = Vec::new();
    for slot in slots {
        arguments.push(format!("'{slot}'"));
        arguments.push(format!(
            "(SELECT destination FROM temp.archive_path WHERE source=json_extract(record.{column},'{slot}') AND account={account})"
        ));
        conditions.push(format!("json_type(record.{column},'{slot}') IS NOT NULL"));
    }
    let statement = format!(
        "UPDATE main.{table} AS record SET {column}=json_replace({}) WHERE {}",
        arguments.join(","),
        conditions.join(" OR "),
    );
    database.execute(&statement, [])?;
    Ok(())
}
