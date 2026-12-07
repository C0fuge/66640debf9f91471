#![cfg(target_os = "linux")]

use ch_db::{Db, rusqlite::Connection};
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::Path,
    process::{Command, Output},
};

fn backup(cwd: &Path, source: &str, output: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ch"))
        .current_dir(cwd)
        .args(["backup-db", "--source", source, "--output", output])
        .output()
        .unwrap()
}

#[test]
fn cli_publishes_private_standalone_copy_of_committed_wal_data() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let db = Db::open(root.join("hub.db")).unwrap();
    db.conn()
        .pragma_update(None, "wal_autocheckpoint", 0)
        .unwrap();
    db.checkpoint().unwrap();
    db.conn()
        .execute(
            "INSERT INTO settings (key, value_json, updated_at) VALUES ('fixture', '1', 42)",
            [],
        )
        .unwrap();
    assert!(root.join("hub.db-wal").metadata().unwrap().len() > 32);
    let uncommitted = db.transaction().unwrap();
    uncommitted
        .execute(
            "UPDATE settings SET value_json = '2' WHERE key = 'fixture'",
            [],
        )
        .unwrap();
    fs::write(root.join("fixture.session"), b"synthetic session").unwrap();

    let result = backup(root, "hub.db", "backup.sqlite");
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        root.join("backup.sqlite")
            .metadata()
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    assert!(!root.join("backup.sqlite-wal").exists());
    assert!(!root.join("backup.sqlite-shm").exists());
    let offline = tempfile::tempdir().unwrap();
    let copy_path = offline.path().join("only.sqlite");
    fs::copy(root.join("backup.sqlite"), &copy_path).unwrap();
    let copy = Connection::open(&copy_path).unwrap();
    let read = |conn: &Connection| {
        conn.query_row(
            "SELECT value_json FROM settings WHERE key='fixture'",
            [],
            |row| row.get::<_, String>(0),
        )
        .unwrap()
    };
    assert_eq!(read(&copy), "1");
    assert_eq!(read(&uncommitted), "2");
    assert_eq!(
        ch_db::migrations::current_version(&copy).unwrap(),
        ch_db::migrations::LATEST
    );
    let names = fs::read_dir(root)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect::<Vec<_>>();
    assert!(
        names
            .iter()
            .all(|name| !name.to_string_lossy().starts_with(".ch-backup-"))
    );
    assert_eq!(
        fs::read(root.join("fixture.session")).unwrap(),
        b"synthetic session"
    );
}

#[test]
fn cli_refuses_existing_paths_sidecars_and_unrecognized_sources() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let db = Db::open(root.join("hub.db")).unwrap();
    fs::write(root.join("existing.sqlite"), b"keep these bytes").unwrap();
    symlink("uncreated.sqlite", root.join("pointer.sqlite")).unwrap();
    fs::write(root.join("orphan.sqlite-wal"), b"do not remove").unwrap();
    for rejected in [
        "existing.sqlite",
        "pointer.sqlite",
        "orphan.sqlite",
        "hub.db",
    ] {
        assert!(!backup(root, "hub.db", rejected).status.success());
    }
    assert_eq!(
        fs::read(root.join("existing.sqlite")).unwrap(),
        b"keep these bytes"
    );
    assert!(
        root.join("pointer.sqlite")
            .symlink_metadata()
            .unwrap()
            .is_symlink()
    );
    assert!(!root.join("uncreated.sqlite").exists());
    assert!(!root.join("orphan.sqlite").exists());
    assert_eq!(
        fs::read(root.join("orphan.sqlite-wal")).unwrap(),
        b"do not remove"
    );

    symlink("hub.db", root.join("linked.sqlite")).unwrap();
    fs::hard_link(root.join("hub.db"), root.join("alias.sqlite")).unwrap();
    let other = Connection::open(root.join("other.sqlite")).unwrap();
    other
        .pragma_update(None, "user_version", ch_db::migrations::LATEST)
        .unwrap();
    for source in [
        "missing.sqlite",
        "linked.sqlite",
        "alias.sqlite",
        "other.sqlite",
    ] {
        assert!(
            !backup(root, source, "failed.sqlite").status.success(),
            "{source}"
        );
        assert!(!root.join("failed.sqlite").exists());
    }
    assert!(!root.join("missing.sqlite").exists());
    assert!(db.integrity_ok().unwrap());
}
