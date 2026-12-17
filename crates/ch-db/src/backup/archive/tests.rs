use super::*;
use std::io::Cursor;

const ORIGINAL: &str =
    "/fixture/accounts/sample/cache/telegram-media/11111111111141118111111111111111.jpg";
const THUMB: &str =
    "/fixture/accounts/sample/cache/telegram-media/22222222222242228222222222222222.jpg";

fn archived(root: &Path) -> PathBuf {
    let source = root.join("source.db");
    let db = crate::Db::open(&source).unwrap();
    let conn = db.conn();
    conn.execute_batch(
        r#"INSERT INTO plugin(plugin_id,name,first_seen_at,last_seen_at) VALUES ('telegram','Fixture',0,0);
         INSERT INTO account(account_id,plugin_id,created_at,updated_at,enabled) VALUES ('sample','telegram',1,1,1);
         INSERT INTO conversation(id,account_id,chat_id,kind,created_at,updated_at,avatar_path)
            VALUES (1,'sample','chat','group',0,0,'/unavailable/avatar');
         INSERT INTO message(id,conversation_id,message_id,direction,sent_at,created_at,updated_at,link_preview_json)
            VALUES (1,1,'10','out',0,0,0,'{"url":"https://example.test","thumb_path":"/unavailable/link"}');
         INSERT INTO outbox(account_id,chat_id,client_id,kind,method,params_json,created_at,updated_at)
            VALUES ('sample','chat','pending','send_text','message.send','{}',0,0);
         INSERT INTO settings(key,value_json,updated_at) VALUES ('app.lock.v1','{"verifier":"fixture only"}',0);
         INSERT INTO settings(key,value_json,updated_at) VALUES ('local.profile-keyring.v1','"fixture old credential witness"',0);
         INSERT INTO settings(key,value_json,updated_at) VALUES ('app.cache.provenance.v1:fixture','{}',0);"#,
    ).unwrap();
    conn.execute(
        "UPDATE message SET media_json=json_object('kind','photo','path',?1,'thumb_path',?2)",
        [ORIGINAL, THUMB],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO media_file(path,account_id,kind,message_id,bytes,created_at,last_access_at)
         VALUES (?1,'sample','full',1,19,0,0),(?2,'sample','thumb',1,12,0,0)",
        [ORIGINAL, THUMB],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO settings(key,value_json,updated_at) VALUES (?1,'{}',0)",
        [format!(
            "{}{ORIGINAL}",
            crate::CACHE_PROVENANCE_SETTING_PREFIX
        )],
    )
    .unwrap();
    conn.execute_batch("ANALYZE").unwrap();
    let live = LiveDatabase::open(&source).unwrap();
    let directory = SelectedDirectory::open(root).unwrap();
    let snapshot =
        CacheSnapshot::capture(conn, &live, SelectedDirectory::open(root).unwrap()).unwrap();
    snapshot
        .publish(
            &directory,
            OsStr::new("fixture.chbackup"),
            |candidate, output| {
                assert_eq!(candidate.account, "sample");
                if candidate.source == Path::new(ORIGINAL) {
                    assert_eq!(candidate.indexed_bytes, Some(19));
                    assert!(candidate.matches_current_index(conn)?);
                    output.write_all(b"fixture photo bytes")?;
                    Ok(true)
                } else if candidate.source == Path::new(THUMB) {
                    assert_eq!(candidate.indexed_bytes, Some(12));
                    // This copy reports success but its declared index size is wrong.
                    output.write_all(b"wrong")?;
                    Ok(true)
                } else {
                    Ok(false)
                }
            },
            || Ok(()),
            |commit| commit(),
        )
        .unwrap();
    root.join("fixture.chbackup")
}

#[test]
fn restores_exact_cache_under_fresh_profile_and_drops_uncopied_refs_and_pending_sends() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let archive = archived(root);
    let bytes = fs::read(&archive).unwrap();
    assert!(
        !bytes
            .windows(ORIGINAL.len())
            .any(|window| window == ORIGINAL.as_bytes())
    );
    let witness = b"fixture old credential witness";
    assert!(!bytes.windows(witness.len()).any(|window| window == witness));
    let output = SelectedDirectory::open(root).unwrap();
    SelectedArchive::open(&archive)
        .unwrap()
        .restore(
            &output,
            OsStr::new("restored"),
            || Ok(()),
            |commit| commit(),
        )
        .unwrap();
    let restored = root.join("restored");
    let restored_directory = File::open(&restored).unwrap();
    assert!(
        crate::profile_keyring::ProfileKeyring::read(&restored_directory)
            .unwrap()
            .is_restored()
    );
    let copied =
        restored.join("accounts/sample/cache/telegram-media/11111111111141118111111111111111.jpg");
    assert_eq!(fs::read(&copied).unwrap(), b"fixture photo bytes");
    let db = super::super::open_read_only(&restored.join("hub.db")).unwrap();
    verify_accounts_disabled(&db).unwrap();
    verify_passcode_absent(&db).unwrap();
    let path: String = db
        .query_row("SELECT path FROM media_file", [], |row| row.get(0))
        .unwrap();
    assert_eq!(Path::new(&path), copied);
    let media: (String, Option<String>, Option<String>) = db
        .query_row(
            "SELECT json_extract(media_json,'$.path'), json_extract(media_json,'$.thumb_path'),
                json_type(link_preview_json,'$.media') FROM message",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(media, (path, None, None));
    for statement in [
        "SELECT count(*) FROM outbox",
        "SELECT count(*) FROM conversation WHERE avatar_path IS NOT NULL",
        "SELECT count(*) FROM settings WHERE key GLOB 'app.cache.*'",
    ] {
        assert_eq!(
            db.query_row(statement, [], |row| row.get::<_, i64>(0))
                .unwrap(),
            0
        );
    }
    assert!(
        SelectedArchive::open(&archive)
            .unwrap()
            .restore(
                &output,
                OsStr::new("restored"),
                || Ok(()),
                |commit| commit()
            )
            .is_err()
    );
    assert_eq!(fs::read(&copied).unwrap(), b"fixture photo bytes");
}

#[test]
fn rejects_mutated_payloads_trailing_entries_and_link_entries_before_publication() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let good = archived(root);
    let output = SelectedDirectory::open(root).unwrap();
    let bytes = fs::read(good).unwrap();
    let mut corrupt = bytes.clone();
    corrupt[512] ^= 0x40;
    let mut trailing = bytes.clone();
    trailing.extend_from_slice(&bytes);
    let mut duplicate = bytes[..1024].to_vec();
    duplicate.extend_from_slice(&bytes);
    let mut link = Vec::new();
    {
        let mut builder = Builder::new(&mut link);
        let mut header = Header::new_ustar();
        header.set_entry_type(EntryType::Symlink);
        header.set_size(0);
        builder
            .append_link(&mut header, "cache/000000", "../escape")
            .unwrap();
        builder.finish().unwrap();
    }
    let mut traversal = Vec::new();
    {
        let mut builder = Builder::new(&mut traversal);
        let mut header = Header::new_ustar();
        header.set_entry_type(EntryType::Regular);
        header.set_size(1);
        let name = b"../escape";
        header.as_mut_bytes()[..name.len()].copy_from_slice(name);
        header.set_cksum();
        builder.append(&header, Cursor::new([1])).unwrap();
        builder.finish().unwrap();
    }
    for (number, payload) in [corrupt, trailing, duplicate, link, traversal]
        .into_iter()
        .enumerate()
    {
        let selected = root.join(format!("invalid-{number}.chbackup"));
        fs::write(&selected, payload).unwrap();
        assert!(
            SelectedArchive::open(&selected)
                .unwrap()
                .restore(
                    &output,
                    OsStr::new("restored"),
                    || Ok(()),
                    |commit| commit()
                )
                .is_err()
        );
        assert!(!root.join("restored").exists());
        assert!(!root.join("escape").exists());
    }
}

#[test]
fn rejects_a_reserved_prefix_trigger_from_a_validly_hashed_on_disk_database() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let good = archived(root);
    let unpacked = root.join("unpacked");
    fs::create_dir(&unpacked).unwrap();
    let mut manifest = extract(&File::open(good).unwrap(), &unpacked, &|| Ok(())).unwrap();
    let database = unpacked.join("hub.db");
    {
        let db = Connection::open(&database).unwrap();
        db.execute_batch(
            "PRAGMA writable_schema=ON;
             INSERT INTO sqlite_schema(type,name,tbl_name,rootpage,sql) VALUES (
                 'trigger','sqlite_reserved_backdoor','plugin',0,
                 'CREATE TRIGGER sqlite_reserved_backdoor AFTER UPDATE ON plugin
                  BEGIN UPDATE account SET enabled=1; END'
             );
             PRAGMA writable_schema=OFF;",
        )
        .unwrap();
    }
    {
        let db = Connection::open(&database).unwrap();
        let tx = db.unchecked_transaction().unwrap();
        tx.execute("UPDATE plugin SET name=name", []).unwrap();
        let enabled: bool = tx
            .query_row("SELECT enabled FROM account", [], |row| row.get(0))
            .unwrap();
        assert!(
            enabled,
            "the archived trigger must actually execute after SQLite reopens"
        );
        tx.rollback().unwrap();
    }
    let mut database_file = File::open(database).unwrap();
    manifest.database =
        transfer(&mut database_file, io::sink(), MAX_FILE_BYTES, &|| Ok(())).unwrap();
    database_file.rewind().unwrap();
    let archive_path = root.join("reserved-trigger.chbackup");
    let mut file = File::create_new(&archive_path).unwrap();
    {
        let mut archive = Builder::new(&mut file);
        for (index, cache) in manifest.files.iter().enumerate() {
            append(
                &mut archive,
                &member(index),
                cache.contents.bytes,
                File::open(unpacked.join(index.to_string())).unwrap(),
            )
            .unwrap();
        }
        append(
            &mut archive,
            "hub.db",
            manifest.database.bytes,
            database_file,
        )
        .unwrap();
        let bytes = serde_json::to_vec(&manifest).unwrap();
        append(
            &mut archive,
            "manifest.json",
            bytes.len() as u64,
            bytes.as_slice(),
        )
        .unwrap();
        archive.finish().unwrap();
    }
    let output = SelectedDirectory::open(root).unwrap();
    let result = SelectedArchive::open(&archive_path).unwrap().restore(
        &output,
        OsStr::new("restored"),
        || Ok(()),
        |commit| commit(),
    );
    assert!(matches!(
        result,
        Err(BackupError::Invalid(
            "archive database schema differs from Contact Hub"
        ))
    ));
    assert!(!root.join("restored").exists());
}
