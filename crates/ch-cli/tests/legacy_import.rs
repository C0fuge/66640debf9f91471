#![cfg(target_os = "linux")]

use ch_db::rusqlite::Connection;
use serde_json::Value;
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

// Subset of the tracked SQLAlchemy schema with the mapped columns and two
// unrelated path/payload columns deliberately left out of the new database.
const LEGACY: &str = "
    CREATE TABLE person(id INTEGER PRIMARY KEY, display_name TEXT, notes TEXT, created_at TEXT, updated_at TEXT);
    CREATE TABLE category(id INTEGER PRIMARY KEY, name TEXT, color TEXT, sort_order INTEGER);
    CREATE TABLE person_category(person_id INTEGER, category_id INTEGER);
    CREATE TABLE platform_handle(id INTEGER PRIMARY KEY, platform TEXT, platform_user_id TEXT,
        person_id INTEGER, display_name TEXT, username TEXT, phone TEXT, is_bot INTEGER, is_contact INTEGER,
        first_seen TEXT, last_seen TEXT, avatar_path TEXT);
    CREATE TABLE conversation(id INTEGER PRIMARY KEY, platform TEXT, platform_chat_id TEXT, kind TEXT,
        title TEXT, handle_id INTEGER, is_archived INTEGER DEFAULT 0, is_muted INTEGER DEFAULT 0,
        is_pinned INTEGER DEFAULT 0, unread_count INTEGER DEFAULT 0, unread_mentions INTEGER DEFAULT 0,
        unread_reactions INTEGER DEFAULT 0, forced_unread INTEGER DEFAULT 0, read_max_id TEXT, mute_until TEXT,
        last_message_at TEXT, last_read_at TEXT, is_self_chat INTEGER DEFAULT 0, member_count INTEGER,
        can_post INTEGER, is_forum INTEGER, is_gone INTEGER DEFAULT 0, notify_override TEXT,
        last_message_preview TEXT, last_message_kind TEXT);
    CREATE TABLE topic(id INTEGER PRIMARY KEY, conversation_id INTEGER, platform_topic_id TEXT, title TEXT,
        icon_emoji TEXT, icon_color INTEGER, is_general INTEGER DEFAULT 0, unread_count INTEGER DEFAULT 0,
        is_pinned INTEGER DEFAULT 0, is_closed INTEGER DEFAULT 0, last_message_at TEXT, last_message_preview TEXT);
    CREATE TABLE message(id INTEGER PRIMARY KEY, conversation_id INTEGER, platform TEXT, platform_message_id TEXT,
        topic_id TEXT, direction TEXT, sent_at TEXT, handle_id INTEGER, sender_label TEXT, sender_title TEXT,
        text TEXT, media_type TEXT, media_path TEXT, reply_to_platform_id TEXT, is_edited INTEGER DEFAULT 0,
        delivery_status TEXT, is_pinned INTEGER DEFAULT 0, is_deleted INTEGER DEFAULT 0, mentioned INTEGER,
        grouped_id TEXT, views INTEGER, replies_count INTEGER, raw_json TEXT);
    CREATE TABLE message_version(id INTEGER PRIMARY KEY, message_id INTEGER, text TEXT, replaced_at TEXT);
    CREATE TABLE folder(id INTEGER PRIMARY KEY);

    INSERT INTO person VALUES (1,'Synthetic contact','notes','2026-01-02 03:04:05.123456','2026-01-02 03:04:05.123456');
    INSERT INTO category VALUES (1,'Friends','#000000',0);
    INSERT INTO person_category VALUES (1,1);
    INSERT INTO platform_handle VALUES
        (1,'telegram','5',1,'TG contact',NULL,NULL,0,1,'2026-01-02 03:04:05','2026-01-02 03:04:05','/fixture/old-avatar'),
        (2,'max','5',1,'MAX contact',NULL,NULL,0,1,'2026-01-02 03:04:05','2026-01-02 03:04:05',NULL),
        (3,'other','5',1,'Unsupported contact',NULL,NULL,0,1,'2026-01-02 03:04:05','2026-01-02 03:04:05',NULL);
    INSERT INTO conversation (id,platform,platform_chat_id,kind,title,handle_id,is_forum) VALUES
        (1,'telegram','42','group','TG thread',1,1),(2,'max','42','dm','MAX thread',2,0),
        (3,'other','42','dm','Unsupported thread',3,0);
    INSERT INTO topic (id,conversation_id,platform_topic_id,title) VALUES (10,1,'7','Topic');
    INSERT INTO message (id,conversation_id,platform,platform_message_id,topic_id,direction,sent_at,handle_id,
                         text,media_type,media_path,reply_to_platform_id,is_edited,delivery_status,is_deleted,raw_json) VALUES
        (1,1,'telegram','9','7','in','2026-01-02 03:04:05.123456',1,'Telegram snapshot','photo','/fixture/old-file','8',1,'read',1,'{}'),
        (2,2,'max','9',NULL,'out','2026-01-02 03:04:05.123456',2,'MAX snapshot',NULL,NULL,NULL,0,'sent',0,'{}'),
        (3,3,'other','9',NULL,'in','2026-01-02 03:04:05',3,'Unsupported message',NULL,NULL,NULL,0,'read',0,'{}'),
        (4,1,'max','10',NULL,'in','2026-01-02 03:04:05',2,'Mismatched platform',NULL,NULL,NULL,0,'read',0,'{}');
    INSERT INTO message_version VALUES (1,1,'previous Telegram text','2026-01-02 03:05:06');
    INSERT INTO folder VALUES (1);
";

fn import(root: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ch"))
        .current_dir(root)
        .args([
            "import-legacy",
            "--source",
            "legacy.db",
            "--output",
            "review.sqlite",
        ])
        .output()
        .unwrap()
}

#[test]
fn imports_platform_separated_archive_and_keeps_source_unchanged() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let old = Connection::open(root.join("legacy.db")).unwrap();
    old.execute_batch(LEGACY).unwrap();
    old.close().unwrap();
    let original = fs::read(root.join("legacy.db")).unwrap();
    let result = import(root);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let report: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(report["archive_accounts"], 2);
    assert_eq!(report["imported"]["message"], 2);
    assert_eq!(report["skipped"]["message"], 2);
    assert_eq!(report["skipped"]["folder"], 1);
    assert_eq!(fs::read(root.join("legacy.db")).unwrap(), original);

    let archive_path = root.join("review.sqlite");
    let archive = Connection::open(&archive_path).unwrap();
    let count = |sql| {
        archive
            .query_row(sql, [], |row| row.get::<_, i64>(0))
            .unwrap()
    };
    assert_eq!(
        count(
            "SELECT count(*) FROM account WHERE enabled=0 AND state='disconnected' AND settings_json='{}'"
        ),
        2
    );
    assert_eq!(count("SELECT count(*) FROM outbox"), 0);
    assert_eq!(
        count("SELECT count(*) FROM platform_handle WHERE person_id=1 AND avatar_path IS NULL"),
        2
    );
    assert_eq!(
        count("SELECT count(*) FROM person_category WHERE person_id=1 AND category_id=1"),
        1
    );
    assert_eq!(
        count("SELECT count(DISTINCT account_id) FROM conversation WHERE chat_id='42'"),
        2
    );
    assert_eq!(
        count("SELECT count(*) FROM message_fts WHERE message_fts MATCH 'snapshot'"),
        2
    );
    assert_eq!(
        count(
            "SELECT count(*) FROM message_version WHERE message_id=1 AND text='previous Telegram text'"
        ),
        1
    );
    assert_eq!(
        count("SELECT count(*) FROM topic WHERE conversation_id=1 AND topic_id='7'"),
        1
    );
    assert_eq!(count("SELECT count(*) FROM message WHERE id=1 AND topic_id='7' AND deleted_at IS NOT NULL
                     AND json_extract(reply_to_json,'$.message_id')='8' AND json_type(media_json,'$.path') IS NULL
                     AND sent_at=1767323045123"), 1);
    let before = fs::read(&archive_path).unwrap();
    assert!(!import(root).status.success());
    assert_eq!(fs::read(archive_path).unwrap(), before);
}

#[test]
fn duplicate_target_chat_stops_import_before_publication() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let old = Connection::open(root.join("legacy.db")).unwrap();
    old.execute_batch(LEGACY).unwrap();
    old.execute("INSERT INTO conversation (id,platform,platform_chat_id,kind) VALUES (10,'telegram','42','dm')", []).unwrap();
    let result = import(root);
    assert!(!result.status.success());
    assert!(!root.join("review.sqlite").exists());
    assert_eq!(
        old.query_row("SELECT count(*) FROM conversation", [], |row| row
            .get::<_, i64>(0))
            .unwrap(),
        4
    );
}
