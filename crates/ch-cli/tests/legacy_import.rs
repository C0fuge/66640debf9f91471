#![cfg(target_os = "linux")]

use ch_db::rusqlite::{Connection, params};
use ch_protocol::dto::ServiceAction;
use serde_json::{Value, json};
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

const LEGACY_EXTRA: &str = r#"
    ALTER TABLE conversation ADD COLUMN wallpaper TEXT COLLATE NOCASE;
    UPDATE conversation SET wallpaper='builtin:dune' WHERE id=1;
    UPDATE conversation SET wallpaper='/fixture/old-wallpaper.png' WHERE id=2;
    UPDATE conversation SET wallpaper='builtin:paper' WHERE id=3;

    DROP TABLE folder;
    CREATE TABLE folder(id INTEGER PRIMARY KEY,platform TEXT,platform_folder_id TEXT,title TEXT,
        emoticon TEXT,sort_order INTEGER,filter_kind TEXT,include_kinds TEXT,
        exclude_muted INTEGER,exclude_read INTEGER,exclude_archived INTEGER,
        exclude_chat_ids TEXT,pinned_chat_ids TEXT,is_shared INTEGER);
    CREATE TABLE conversation_folder(conversation_id INTEGER,folder_id INTEGER,
        PRIMARY KEY(conversation_id,folder_id));
    CREATE TABLE presence_log(id INTEGER PRIMARY KEY,platform TEXT,platform_user_id TEXT,seen_at TEXT,kind TEXT);
    ALTER TABLE conversation ADD COLUMN draft TEXT;
    ALTER TABLE conversation ADD COLUMN draft_json TEXT;
    ALTER TABLE message ADD COLUMN entities_json TEXT;
    ALTER TABLE message ADD COLUMN media_mime TEXT;
    ALTER TABLE message ADD COLUMN media_filename TEXT;
    ALTER TABLE message ADD COLUMN media_bytes INTEGER;
    ALTER TABLE message ADD COLUMN has_spoiler INTEGER;

    INSERT INTO platform_handle(id,platform,platform_user_id,person_id,display_name,first_seen,last_seen)
    VALUES (4,'telegram2','5',1,'TG 2 contact','2026-01-02 03:04:05','2026-01-02 03:04:05'),
           (5,'max3','5',1,'MAX 3 contact','2026-01-02 03:04:05','2026-01-02 03:04:05'),
           (6,'max03','5',1,'Invalid slot','2026-01-02 03:04:05','2026-01-02 03:04:05');
    INSERT INTO conversation (id,platform,platform_chat_id,kind,title,handle_id) VALUES
        (4,'telegram2','42','dm','TG 2 thread',4),(5,'max3','42','dm','MAX 3 thread',5),
        (6,'max03','42','dm','Invalid slot',6),(7,'telegram1','42','dm','Invalid alias',NULL);
    UPDATE conversation SET wallpaper='builtin:DUNE' WHERE id=4;
    INSERT INTO message (id,conversation_id,platform,platform_message_id,direction,sent_at,handle_id,text)
    VALUES (5,4,'telegram2','9','in','2026-01-02 03:04:05',4,'second account'),
           (6,5,'max3','9','in','2026-01-02 03:04:05',5,'third account');
    INSERT INTO folder VALUES
        (1,'telegram2','5','Telegram folder','📁',2,NULL,'["broadcasts","groups"]',1,0,1,'["8"]','["42","6"]',0),
        (2,'max3','chat.channel.folder','Channels',NULL,0,'channel',NULL,0,0,0,NULL,NULL,0),
        (3,'hub','local-1','Mixed contacts',NULL,1,NULL,NULL,NULL,NULL,NULL,NULL,NULL,0),
        (4,'telegram4','5','Empty folder',NULL,0,NULL,NULL,0,0,0,NULL,NULL,0),
        (5,'max03','5','Invalid folder',NULL,0,NULL,NULL,0,0,0,NULL,NULL,0);
    INSERT INTO conversation_folder VALUES (4,1),(5,1),(4,3),(5,3),(6,3),(7,5);
    INSERT INTO presence_log VALUES
        (1,'max4','5','2026-01-02 03:04:05.321','typing'),
        (2,'telegram2','5','2026-01-02 03:04:05.321','read'),
        (3,'max03','5','2026-01-02 03:04:05.321','reaction');
    UPDATE conversation SET draft='New chat draft', draft_json='{
        "":{"text":"Stale chat draft","entities":[{"type":"italic","offset":0,"length":5}]},
        "7":{"text":"🙂topic draft","entities":[{"type":"bold","offset":2,"length":5}]}
    }' WHERE id=1;
    UPDATE conversation SET draft='Other account draft' WHERE id=4;
    UPDATE message SET text='🙂 caption', entities_json='[
        {"type":"bold","offset":3,"length":7},
        {"type":"italic","offset":1,"length":3}
    ]', media_mime='image/jpeg',media_filename='picture.jpg',media_bytes=12345,has_spoiler=1 WHERE id=1;
"#;

#[test]
fn import_preserves_slots_folders_presence_drafts_and_safe_attachment_metadata() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let old = Connection::open(root.join("legacy.db")).unwrap();
    old.pragma_update(None, "journal_mode", "WAL").unwrap();
    old.pragma_update(None, "wal_autocheckpoint", 0).unwrap();
    old.execute_batch(LEGACY).unwrap();
    old.execute_batch(LEGACY_EXTRA).unwrap();
    let original = fs::read(root.join("legacy.db")).unwrap();
    let original_wal = fs::read(root.join("legacy.db-wal")).unwrap();
    let result = import(root);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let report: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(report["archive_accounts"], 6);
    for (table, imported, skipped) in [
        ("folder", 4, 1),
        ("conversation_folder", 3, 3),
        ("presence_log", 2, 1),
        ("draft", 3, 0),
        ("message", 4, 2),
    ] {
        assert_eq!(report["imported"][table], imported, "{table}");
        assert_eq!(report["skipped"][table], skipped, "{table}");
    }
    assert_eq!(fs::read(root.join("legacy.db")).unwrap(), original);
    assert_eq!(fs::read(root.join("legacy.db-wal")).unwrap(), original_wal);
    let archive = Connection::open(root.join("review.sqlite")).unwrap();
    let count = |sql| {
        archive
            .query_row(sql, [], |row| row.get::<_, i64>(0))
            .unwrap()
    };
    assert_eq!(
        count(
            "SELECT count(*) FROM account WHERE enabled=0 AND state='disconnected' AND settings_json='{}'"
        ),
        6
    );
    assert_eq!(
        count(
            "SELECT count(*) FROM account WHERE account_id IN ('legacy-archive-max03','legacy-archive-telegram1')"
        ),
        0
    );
    assert_eq!(
        count("SELECT count(*) FROM platform_handle WHERE person_id=1 AND avatar_path IS NULL"),
        4
    );
    assert_eq!(
        count("SELECT count(DISTINCT account_id) FROM conversation WHERE chat_id='42'"),
        4
    );
    assert_eq!(count("SELECT count(*) FROM conversation_wallpaper"), 1);
    assert_eq!(
        count("SELECT count(*) FROM conversation_wallpaper w JOIN conversation c ON c.id=w.conversation_id
               WHERE c.account_id='legacy-archive-telegram' AND c.chat_id='42'
                 AND w.preset='dune' AND w.image IS NULL AND c.wallpaper IS NULL"),
        1
    );
    assert_eq!(count("SELECT count(*) FROM folder_chat WHERE folder_account_id='' AND folder_id='local-1' AND source='local'
            AND account_id IN ('legacy-archive-telegram2','legacy-archive-max3') AND chat_id='42'"), 2);
    assert_eq!(count("SELECT count(*) FROM folder_chat WHERE folder_account_id='legacy-archive-telegram2'
            AND folder_id='5' AND account_id='legacy-archive-telegram2' AND chat_id='42' AND source='folder'"), 1);
    assert_eq!(count("SELECT count(*) FROM folder WHERE account_id='legacy-archive-telegram2' AND folder_id='5'
            AND matching='telegram' AND position=2 AND emoticon='📁'
            AND json_extract(rules_json,'$.include_kinds[0]')='channels'
            AND json_extract(rules_json,'$.exclude_muted')=1
            AND json_extract(rules_json,'$.exclude_chat_ids[0]')='8'
            AND json_extract(rules_json,'$.pinned_chat_ids[1]')='6'"), 1);
    assert_eq!(
        count(
            "SELECT count(*) FROM folder WHERE account_id='legacy-archive-max3'
            AND folder_id='chat.channel.folder' AND json_extract(ext_json,'$.max.filters[0]')=2"
        ),
        1
    );
    assert_eq!(
        count(
            "SELECT count(*) FROM presence_log WHERE account_id='legacy-archive-max4'
            AND at=1767323045321 AND kind='typing'"
        ),
        1
    );
    assert_eq!(
        count(
            "SELECT count(*) FROM draft WHERE conversation_id=1 AND topic_id=''
            AND text='New chat draft' AND entities_json IS NULL"
        ),
        1
    );
    assert_eq!(
        count(
            "SELECT count(*) FROM draft WHERE conversation_id=1 AND topic_id='7'
            AND json_extract(entities_json,'$[0].offset')=2"
        ),
        1
    );
    assert_eq!(
        count(
            "SELECT count(*) FROM draft WHERE conversation_id=4 AND topic_id=''
            AND text='Other account draft'"
        ),
        1
    );
    assert_eq!(count("SELECT count(*) FROM message WHERE id=1
            AND json_array_length(entities_json)=1 AND json_extract(entities_json,'$[0].type')='bold'
            AND json_type(media_json,'$.path') IS NULL AND json_type(media_json,'$.thumb_path') IS NULL
            AND json_extract(media_json,'$.bytes')=12345 AND json_extract(media_json,'$.mime')='image/jpeg'
            AND json_extract(media_json,'$.filename')='picture.jpg' AND json_extract(media_json,'$.has_spoiler')=1"), 1);
    assert_eq!(count("SELECT count(*) FROM outbox"), 0);
    assert_eq!(count("SELECT count(*) FROM pragma_foreign_key_check"), 0);
}

#[test]
fn malformed_known_folder_rule_refuses_to_publish_partial_archive() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let old = Connection::open(root.join("legacy.db")).unwrap();
    old.execute_batch(LEGACY).unwrap();
    old.execute_batch(LEGACY_EXTRA).unwrap();
    old.execute("UPDATE folder SET include_kinds='{' WHERE id=1", [])
        .unwrap();
    let result = import(root);
    assert!(!result.status.success());
    assert!(!root.join("review.sqlite").exists());
    assert_eq!(
        old.query_row("SELECT include_kinds FROM folder WHERE id=1", [], |row| row
            .get::<_, String>(0))
            .unwrap(),
        "{"
    );
}

#[test]
fn import_preserves_typed_service_actions_and_keeps_malformed_message_data() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let old = Connection::open(root.join("legacy.db")).unwrap();
    old.pragma_update(None, "journal_mode", "WAL").unwrap();
    old.pragma_update(None, "wal_autocheckpoint", 0).unwrap();
    old.execute_batch(LEGACY).unwrap();
    old.execute_batch(
        "ALTER TABLE message ADD COLUMN action_json TEXT;
         UPDATE message SET action_json='{' WHERE id=1;
         UPDATE message SET action_json=x'FF' WHERE id=2;
         UPDATE message SET action_json='{\"kind\":\"joined\"}' WHERE id=3;",
    )
    .unwrap();

    let cases = [
        (
            "telegram",
            1,
            json!({"kind":"joined","actor":"5","targets":["6","7"],"extra":{}}),
            Some(json!({"kind":"joined","actor_id":"5","target_ids":["6","7"]})),
        ),
        (
            "max",
            2,
            json!({"kind":"title_changed","actor":"5","targets":[],"extra":{"title":"Назва́ние <🦊>","raw":"TITLE_CHANGE"}}),
            Some(
                json!({"kind":"title_changed","actor_id":"5","target_ids":[],"title":"Назва́ние <🦊>"}),
            ),
        ),
        (
            "telegram",
            1,
            json!({"kind":"topic_edited","actor":null,"targets":[],"extra":{"topic_title":"Тема","closed":true}}),
            Some(json!({"kind":"topic_edited","target_ids":[],"title":"Тема"})),
        ),
        (
            "telegram",
            1,
            json!({"kind":"pinned","actor":"5","extra":{"msg_id":"9"}}),
            Some(json!({"kind":"pinned","actor_id":"5","message_id":"9"})),
        ),
        (
            "max",
            2,
            json!({"kind":"call","actor":"5","targets":["6"],"extra":{"duration":127,"video":true,"missed":false}}),
            Some(
                json!({"kind":"call","actor_id":"5","target_ids":["6"],"seconds":127,"video":true,"missed":false}),
            ),
        ),
        (
            "telegram",
            1,
            json!({"kind":"ttl_changed","extra":{"seconds":0}}),
            Some(json!({"kind":"ttl_changed","seconds":0})),
        ),
        (
            "telegram",
            1,
            json!({"kind":"MessageActionFutureSecret","actor":"5","extra":{"raw":"MessageActionHidden","title":"Not a known action title"}}),
            Some(json!({"kind":"other","actor_id":"5"})),
        ),
        (
            "max",
            2,
            json!({"kind":"pinned","actor":"x".repeat(257),"targets":["y".repeat(257)],"extra":{"msg_id":"local:pending"}}),
            Some(json!({"kind":"pinned"})),
        ),
        (
            "telegram",
            1,
            json!({"kind":"call","extra":{"duration":-1}}),
            None,
        ),
        (
            "telegram",
            1,
            json!({"kind":"created","unknown":"x".repeat(65536)}),
            None,
        ),
        ("telegram", 1, json!({"actor":"5","targets":[]}), None),
    ];
    for (index, (platform, conversation, action, _)) in cases.iter().enumerate() {
        let id = (10 + index) as i64;
        old.execute(
            "INSERT INTO message(id,conversation_id,platform,platform_message_id,topic_id,direction,sent_at,text,action_json)
             VALUES(?1,?2,?3,?4,?5,'in','2026-01-02 03:04:05','original text',?6)",
            params![id, conversation, platform, id.to_string(), (platform == &"telegram").then_some("7"), action.to_string()],
        ).unwrap();
    }
    let original = fs::read(root.join("legacy.db")).unwrap();
    let wal = fs::read(root.join("legacy.db-wal")).unwrap();
    let result = import(root);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(fs::read(root.join("legacy.db")).unwrap(), original);
    assert_eq!(fs::read(root.join("legacy.db-wal")).unwrap(), wal);

    let archive = Connection::open(root.join("review.sqlite")).unwrap();
    for (index, (_, _, _, expected)) in cases.iter().enumerate() {
        let (raw, text): (Option<String>, String) = archive
            .query_row(
                "SELECT action_json,text FROM message WHERE id=?1",
                [(10 + index) as i64],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        let action = raw
            .as_deref()
            .map(|value| serde_json::from_str::<ServiceAction>(value).unwrap());
        assert_eq!(
            action
                .as_ref()
                .map(|value| serde_json::to_value(value).unwrap())
                .as_ref(),
            expected.as_ref()
        );
        assert_eq!(text, "original text");
    }
    let ordinary: i64 = archive
        .query_row(
            "SELECT count(*) FROM message WHERE action_json IS NULL AND (
           (id=1 AND text='Telegram snapshot' AND media_kind='photo' AND reply_to_id='8') OR
           (id=2 AND text='MAX snapshot')
         )",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(ordinary, 2);
    assert_eq!(
        archive
            .query_row(
                "SELECT count(*) FROM message WHERE id IN (3,4)",
                [],
                |row| row.get::<_, i64>(0)
            )
            .unwrap(),
        0
    );
}
