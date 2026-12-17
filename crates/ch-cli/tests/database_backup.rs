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

#[test]
fn cli_restores_into_a_new_private_directory_with_accounts_disabled() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let source = Db::open(root.join("hub.db")).unwrap();
    source.conn().execute_batch("INSERT INTO plugin (plugin_id,name,first_seen_at,last_seen_at)
        VALUES ('fixture','Fixture',0,0);
        INSERT INTO account (account_id,plugin_id,enabled,state,created_at,updated_at)
        VALUES ('owner','fixture',1,'connected',0,0);
        INSERT INTO settings (key,value_json,updated_at) VALUES ('fixture','true',0);").unwrap();
    assert!(backup(root, "hub.db", "backup.sqlite").status.success());
    let restore = |destination| Command::new(env!("CARGO_BIN_EXE_ch"))
        .current_dir(root)
        .args(["restore-db", "--source", "backup.sqlite", "--data-dir", destination])
        .output().unwrap();
    let response = restore("restored");
    assert!(response.status.success(), "{}", String::from_utf8_lossy(&response.stderr));
    let directory = root.join("restored");
    let file = directory.join("hub.db");
    assert_eq!(directory.metadata().unwrap().permissions().mode() & 0o777, 0o700);
    assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    let restored = Connection::open(file).unwrap();
    let account = |conn: &Connection| conn.query_row("SELECT enabled,state FROM account WHERE account_id='owner'", [],
        |row| Ok((row.get::<_, bool>(0)?, row.get::<_, String>(1)?))).unwrap();
    assert_eq!(account(&restored), (false, "disconnected".into()));
    assert_eq!(account(source.conn()), (true, "connected".into()));
    assert_eq!(restored.query_row("SELECT value_json FROM settings WHERE key='fixture'", [],
        |row| row.get::<_, String>(0)).unwrap(), "true");
    let namespace = |path: &Path| ch_db::profile_keyring::ProfileKeyring::read(&fs::File::open(path).unwrap())
        .unwrap().namespace().unwrap();
    let first = namespace(&directory);
    assert_eq!(first.len(), 32);
    assert!(restore("another-restored").status.success());
    assert_ne!(first, namespace(&root.join("another-restored")));
    assert!(!restore("restored").status.success());
    assert_eq!(first, namespace(&directory));
    symlink("restored", root.join("existing-link")).unwrap();
    assert!(!restore("existing-link").status.success());
    assert_eq!(account(&restored), (false, "disconnected".into()));
}
