//! Additive folder definitions, semantic sharing null and original memberships.

use ch_db::migrations::{LATEST, has_column};
use ch_db::{Db, FolderRow, get_folder, list_folders, upsert_folder};
use ch_protocol::dto::{FolderKind, FolderMatching};

fn memberships(db: &Db) -> Vec<(String, String, String, String, String)> {
    db.conn()
        .prepare("SELECT folder_account_id,folder_id,account_id,chat_id,source FROM folder_chat ORDER BY 1,2,3,4,5")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn seed_v12(db: &Db) {
    db.migrate_to(12).unwrap();
    db.conn().execute_batch(
        "INSERT INTO folder(id,account_id,folder_id,title,emoticon,position,is_shared,ext_json,updated_at)
         VALUES(41,'owner','known-true','Literal <shared>','x',2,1,'{\"kept\":true}',17),
               (73,'owner','known-false','Ordinary',NULL,1,0,NULL,19);
         INSERT INTO folder_chat VALUES
           ('owner','known-true','owner','overlap','folder'),
           ('owner','known-true','owner','overlap','chat'),
           ('owner','known-true','owner','overlap','local'),
           ('owner','known-false','owner','explicit','folder'),
           ('','local','second','external','local');"
    ).unwrap();
}

#[test]
fn upgrade_reopen_and_atomic_null_known_updates_preserve_rows_and_all_sources() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("isolated.db");
    let db = Db::open_unmigrated(&path).unwrap();
    seed_v12(&db);
    let sources = memberships(&db);
    db.migrate_to(LATEST).unwrap();
    assert_eq!(db.schema_version().unwrap(), ch_db::migrations::LATEST);
    for (id, key, sharing) in [(41, "known-true", true), (73, "known-false", false)] {
        let row = get_folder(db.conn(), "owner", key).unwrap().unwrap();
        assert_eq!(row.id, id);
        assert_eq!(row.is_shared, Some(sharing));
        assert_eq!(row.kind, FolderKind::Custom);
        assert_eq!(row.matching, FolderMatching::Generic);
    }
    let original = get_folder(db.conn(), "owner", "known-true").unwrap().unwrap();
    assert_eq!(original.title, "Literal <shared>");
    assert_eq!(original.emoticon.as_deref(), Some("x"));
    assert_eq!(original.position, Some(2));
    assert_eq!(original.updated_at, 17);
    assert_eq!(original.ext.as_ref().unwrap().get("kept"), Some(&serde_json::json!(true)));
    assert_eq!(memberships(&db), sources);
    db.migrate_to(LATEST).unwrap();
    // A lower requested target never downgrades or replays the schema.
    db.migrate_to(12).unwrap();
    assert_eq!(db.schema_version().unwrap(), ch_db::migrations::LATEST);
    drop(db);
    let mut db = Db::open(&path).unwrap();
    assert_eq!(get_folder(db.conn(), "owner", "known-true").unwrap(), Some(original.clone()));
    assert_eq!(memberships(&db), sources);
    for sharing in [None, Some(false), Some(true)] {
        let row = FolderRow {
            is_shared: sharing,
            kind: FolderKind::Chatlist,
            matching: FolderMatching::Telegram,
            ..original.clone()
        };
        assert_eq!(upsert_folder(db.conn(), &row).unwrap(), 41);
        assert_eq!(get_folder(db.conn(), "owner", "known-true").unwrap(), Some(row));
        let flags: (i64, i64) = db.conn().query_row(
            "SELECT is_shared,share_known FROM folder WHERE id=41", [], |r| Ok((r.get(0)?, r.get(1)?)),
        ).unwrap();
        assert_eq!(flags, (i64::from(sharing.unwrap_or(false)), i64::from(sharing.is_some())));
        assert_eq!(memberships(&db), sources);
        drop(db);
        db = Db::open(&path).unwrap();
        assert_eq!(get_folder(db.conn(), "owner", "known-true").unwrap().unwrap().is_shared, sharing);
    }
    drop(db);
    let db = Db::open(&path).unwrap();
    assert_eq!(get_folder(db.conn(), "owner", "known-true").unwrap().unwrap().is_shared, Some(true));
    assert_eq!(memberships(&db), sources);
    assert!(db.integrity_ok().unwrap());
    db.conn().pragma_update(None, "user_version", LATEST + 1).unwrap();
    drop(db);
    assert!(matches!(Db::open(&path), Err(ch_db::Error::SchemaTooNew { found, supported })
        if found == LATEST + 1 && supported == LATEST));
    let untouched = Db::open_unmigrated(&path).unwrap();
    assert_eq!(memberships(&untouched), sources, "refusing a newer schema changes no sources");
    assert_eq!(get_folder(untouched.conn(), "owner", "known-true").unwrap().unwrap().id, 41);
}

#[test]
fn partial_alter_failure_rolls_back_columns_and_version_without_rebuilding_data() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open_unmigrated(dir.path().join("isolated.db")).unwrap();
    seed_v12(&db);
    let sources = memberships(&db);
    // Force the second ALTER to fail after the first really executed. This is
    // deliberately malformed synthetic schema, not a production repair path.
    db.conn().execute_batch("ALTER TABLE folder ADD COLUMN matching TEXT;").unwrap();
    assert!(db.migrate_to(13).is_err());
    assert_eq!(db.schema_version().unwrap(), 12);
    assert!(!has_column(db.conn(), "folder", "kind").unwrap());
    assert!(!has_column(db.conn(), "folder", "share_known").unwrap());
    assert!(has_column(db.conn(), "folder", "matching").unwrap());
    let ids: Vec<i64> = db.conn().prepare("SELECT id FROM folder ORDER BY id").unwrap()
        .query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap();
    assert_eq!(ids, [41, 73]);
    assert_eq!(memberships(&db), sources);
}

#[test]
fn typed_defaults_unknown_literals_and_whole_replacement_keep_semantic_null() {
    let db = Db::open_in_memory().unwrap();
    let row = FolderRow { folder_id: "local".into(), title: "Literal".into(), ..Default::default() };
    assert_eq!(row.is_shared, Some(false));
    assert_eq!(row.kind, FolderKind::Custom);
    assert_eq!(row.matching, FolderMatching::Generic);
    let id = upsert_folder(db.conn(), &row).unwrap();
    let unknown = FolderRow {
        id,
        kind: FolderKind::Unknown("future-kind".into()),
        matching: FolderMatching::Unknown("future-matcher".into()),
        is_shared: None,
        ..row
    };
    assert_eq!(upsert_folder(db.conn(), &unknown).unwrap(), id);
    assert_eq!(get_folder(db.conn(), "", "local").unwrap(), Some(unknown));
    assert_eq!(list_folders(db.conn(), "").unwrap().len(), 1);
}

#[test]
fn malformed_sharing_flags_are_refused_instead_of_coerced() {
    let db = Db::open_in_memory().unwrap();
    let id = upsert_folder(db.conn(), &FolderRow { folder_id: "f".into(), ..Default::default() }).unwrap();
    assert!(db.conn().execute("UPDATE folder SET share_known=2 WHERE id=?1", [id]).is_err());
    db.conn().execute_batch("PRAGMA ignore_check_constraints=ON").unwrap();
    db.conn().execute("UPDATE folder SET share_known=2 WHERE id=?1", [id]).unwrap();
    assert!(get_folder(db.conn(), "", "f").is_err());
    assert!(list_folders(db.conn(), "").is_err());
    db.conn().execute("UPDATE folder SET share_known=1,is_shared=-1 WHERE id=?1", [id]).unwrap();
    assert!(get_folder(db.conn(), "", "f").is_err());
    db.conn().execute("UPDATE folder SET share_known=0,is_shared=2 WHERE id=?1", [id]).unwrap();
    assert!(get_folder(db.conn(), "", "f").is_err());
}
