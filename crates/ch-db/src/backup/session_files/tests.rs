use std::{io::Cursor, os::unix::fs::symlink};

use rusqlite::Connection;

use super::*;

pub(super) fn temporary() -> tempfile::TempDir {
    tempfile::Builder::new()
        .permissions(Permissions::from_mode(0o700))
        .tempdir()
        .unwrap()
}

fn private_dir(path: &Path) {
    fs::create_dir(path).unwrap();
    fs::set_permissions(path, Permissions::from_mode(0o700)).unwrap();
}

pub(super) fn account_state(profile: &Path, id: &str) -> PathBuf {
    let accounts = profile.join(ACCOUNTS);
    if !accounts.exists() {
        private_dir(&accounts);
    }
    let owner = accounts.join(id);
    private_dir(&owner);
    let state = owner.join(STATE);
    private_dir(&state);
    state
}

fn private_file(path: &Path, bytes: &[u8]) {
    fs::write(path, bytes).unwrap();
    fs::set_permissions(path, Permissions::from_mode(0o600)).unwrap();
}

pub(super) fn fake_telegram(state: &Path) -> Connection {
    let path = state.join(SessionFile::Telegram.basename());
    private_file(&path, &[]);
    let conn = Connection::open(path).unwrap();
    conn.execute_batch(
        "CREATE TABLE version (version integer primary key);
        INSERT INTO version VALUES (8);
        CREATE TABLE sessions (dc_id integer primary key, server_address text, port integer,
            auth_key blob, takeout_id integer, tmp_auth_key blob);
        INSERT INTO sessions VALUES (1, '192.0.2.1', 443, zeroblob(256), NULL, X'');
        CREATE TABLE entities (id integer primary key, hash integer not null, username text,
            phone integer, name text, date integer);
        CREATE TABLE sent_files (md5_digest blob, file_size integer, type integer, id integer,
            hash integer, primary key(md5_digest, file_size, type));
        CREATE TABLE update_state (id integer primary key, pts integer, qts integer, date integer, seq integer);",
    ).unwrap();
    conn
}

fn max_pair(id: &str) -> (Vec<u8>, Vec<u8>) {
    let owner = format!("{:x}", Sha256::digest(id.as_bytes()));
    let identity = serde_json::json!({
        "version": 1,
        "owner": owner,
        "device_id": "test-device",
        "mt_instance_id": "test-instance",
        "mode": null,
        "user_agent": null
    });
    let session = serde_json::json!({
        "device_id": "test-device",
        "token": "synthetic-only",
        "phone": "",
        "sync": {}
    });
    (
        serde_json::to_vec(&identity).unwrap(),
        serde_json::to_vec(&session).unwrap(),
    )
}

fn files(path: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(path)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[test]
fn telegram_captures_committed_wal_and_restores_only_standalone_session() {
    let profile = temporary();
    let account = SessionAccount::new(SessionKind::Telegram, "sandbox-telegram").unwrap();
    let state = account_state(profile.path(), account.id());
    let writer = fake_telegram(&state);
    writer.pragma_update(None, "journal_mode", "WAL").unwrap();
    writer
        .execute("INSERT INTO update_state VALUES (1, 23, 0, 0, 0)", [])
        .unwrap();
    assert!(state.join("telegram.session-wal").is_file());
    assert!(state.join("telegram.session-shm").is_file());
    private_file(&state.join("telegram.session.copy"), b"unrelated file");
    private_file(&state.join("account.lock"), b"not an archive member");

    let held = SelectedDirectory::open(profile.path()).unwrap();
    let saved = capture(&account, &held, &held).unwrap().unwrap();
    let restored = temporary();
    let destination = SelectedDirectory::open(restored.path()).unwrap();
    restore(
        &account,
        &destination,
        [(
            SessionFile::Telegram,
            saved.open(SessionFile::Telegram).unwrap(),
        )],
    )
    .unwrap();
    let restored_state = restored
        .path()
        .join(ACCOUNTS)
        .join(account.id())
        .join(STATE);
    assert_eq!(files(&restored_state), ["telegram.session"]);
    assert_eq!(fs::metadata(&restored_state).unwrap().mode() & 0o777, 0o700);
    let restored_file = restored_state.join("telegram.session");
    assert_eq!(fs::metadata(&restored_file).unwrap().mode() & 0o777, 0o600);
    let copy = Connection::open(&restored_file).unwrap();
    assert_eq!(
        copy.query_row("SELECT pts FROM update_state WHERE id = 1", [], |row| row
            .get::<_, i64>(
            0
        ))
        .unwrap(),
        23
    );
    assert_eq!(
        copy.pragma_query_value(None, "journal_mode", |row| row.get::<_, String>(0))
            .unwrap(),
        "delete"
    );

    assert!(
        restore(
            &account,
            &destination,
            [(
                SessionFile::Telegram,
                saved.open(SessionFile::Telegram).unwrap()
            )]
        )
        .is_err()
    );
    assert_eq!(files(&restored_state), ["telegram.session"]);
}

#[test]
fn telegram_cold_wal_does_not_create_source_sidecars() {
    let profile = temporary();
    let account = SessionAccount::new(SessionKind::Telegram, "sandbox?#%").unwrap();
    let state = account_state(profile.path(), account.id());
    let writer = fake_telegram(&state);
    writer.pragma_update(None, "journal_mode", "WAL").unwrap();
    writer
        .execute("INSERT INTO update_state VALUES (1, 41, 0, 0, 0)", [])
        .unwrap();
    writer.close().unwrap();
    assert_eq!(files(&state), ["telegram.session"]);
    let held = SelectedDirectory::open(profile.path()).unwrap();
    assert!(capture(&account, &held, &held).unwrap().is_some());
    assert_eq!(files(&state), ["telegram.session"]);
}

#[test]
fn telegram_rollback_writer_and_foreign_sqlite_schema_are_refused() {
    let profile = temporary();
    let account = SessionAccount::new(SessionKind::Telegram, "sandbox-telegram").unwrap();
    let state = account_state(profile.path(), account.id());
    let writer = fake_telegram(&state);
    writer
        .execute_batch("BEGIN IMMEDIATE; INSERT INTO update_state VALUES (1, 1, 0, 0, 0);")
        .unwrap();
    assert!(state.join("telegram.session-journal").is_file());
    let held = SelectedDirectory::open(profile.path()).unwrap();
    assert!(capture(&account, &held, &held).is_err());
    writer
        .execute_batch(
            "ROLLBACK; CREATE TRIGGER unrelated AFTER INSERT ON sessions BEGIN SELECT 1; END;",
        )
        .unwrap();
    assert!(capture(&account, &held, &held).is_err());

    let destination = temporary();
    let staged = SelectedDirectory::open(destination.path()).unwrap();
    let invalid = File::open(state.join(SessionFile::Telegram.basename())).unwrap();
    assert!(restore(&account, &staged, [(SessionFile::Telegram, invalid)]).is_err());
    assert!(files(destination.path()).is_empty());
}

#[test]
fn max_captures_exact_pair_and_demands_the_same_original_account_and_device() {
    let profile = temporary();
    let account = SessionAccount::new(SessionKind::Max, "sandbox-max").unwrap();
    let other = SessionAccount::new(SessionKind::Max, "another-max").unwrap();
    let state = account_state(profile.path(), account.id());
    let (identity, session) = max_pair(account.id());
    private_file(&state.join("identity.json"), &identity);
    private_file(&state.join("session.json"), &session);
    private_file(&state.join("account.lock"), b"lock");
    private_file(&state.join("sends.json"), b"ledger");
    private_file(&state.join("identity.json.backup"), b"foreign");

    let held = SelectedDirectory::open(profile.path()).unwrap();
    let saved = capture(&account, &held, &held).unwrap().unwrap();
    assert_eq!(saved.account().id(), account.id());
    assert!(saved.open(SessionFile::Telegram).is_err());
    let members = || {
        account
            .files()
            .iter()
            .map(|&member| (member, saved.open(member).unwrap()))
    };
    let destination = temporary();
    let staged = SelectedDirectory::open(destination.path()).unwrap();
    assert!(restore(&other, &staged, members()).is_err());
    assert!(files(destination.path()).is_empty());
    restore(&account, &staged, members()).unwrap();
    let restored_state = destination
        .path()
        .join(ACCOUNTS)
        .join(account.id())
        .join(STATE);
    assert_eq!(files(&restored_state), ["identity.json", "session.json"]);
    assert_eq!(
        fs::read(restored_state.join("identity.json")).unwrap(),
        identity
    );
    assert_eq!(
        fs::read(restored_state.join("session.json")).unwrap(),
        session
    );
    assert_eq!(
        fs::metadata(restored_state.join("session.json"))
            .unwrap()
            .mode()
            & 0o777,
        0o600
    );

    private_file(
        &state.join("session.json"),
        br#"{"token":"synthetic","phone":"","device_id":"wrong"}"#,
    );
    assert!(capture(&account, &held, &held).is_err());
    let (foreign, _) = max_pair(other.id());
    private_file(&state.join("identity.json"), &foreign);
    private_file(&state.join("session.json"), &session);
    assert!(capture(&account, &held, &held).is_err());
}

#[test]
fn restore_refuses_partial_duplicate_and_existing_or_linked_state() {
    let profile = temporary();
    let account = SessionAccount::new(SessionKind::Max, "sandbox-max").unwrap();
    let held = SelectedDirectory::open(profile.path()).unwrap();
    let (identity, session) = max_pair(account.id());
    let identity_member = || (SessionFile::MaxIdentity, Cursor::new(&identity));
    let session_member = || (SessionFile::MaxSession, Cursor::new(&session));
    assert!(restore(&account, &held, [identity_member()]).is_err());
    assert!(restore(&account, &held, [identity_member(), identity_member()]).is_err());
    assert!(files(profile.path()).is_empty());

    let state = account_state(profile.path(), account.id());
    let external = temporary();
    fs::remove_dir(&state).unwrap();
    symlink(external.path(), &state).unwrap();
    assert!(restore(&account, &held, [identity_member(), session_member()]).is_err());
    assert!(state.is_symlink());
    assert!(files(external.path()).is_empty());
    fs::remove_file(&state).unwrap();
    private_dir(&state);
    private_file(&state.join("already-here"), b"untouched");
    assert!(restore(&account, &held, [identity_member(), session_member()]).is_err());
    assert_eq!(files(&state), ["already-here"]);
}

#[test]
fn held_sources_refuse_symlinks_hardlinks_replacement_and_mutation() {
    assert!(SessionAccount::new(SessionKind::Max, "../sandbox").is_err());
    assert!(SessionAccount::new(SessionKind::Max, "sandbox\\other").is_err());
    assert!(SessionFile::from_basename("identity.json.bak").is_none());
    let profile = temporary();
    let account = SessionAccount::new(SessionKind::Max, "sandbox-max").unwrap();
    let state = account_state(profile.path(), account.id());
    let (identity, session) = max_pair(account.id());
    private_file(&state.join("identity.json"), &identity);
    let held = SelectedDirectory::open(profile.path()).unwrap();
    assert!(capture(&account, &held, &held).unwrap().is_none());

    let external = temporary();
    let external_file = external.path().join("outside");
    private_file(&external_file, &session);
    let selected = state.join("session.json");
    symlink(&external_file, &selected).unwrap();
    assert!(capture(&account, &held, &held).is_err());
    fs::remove_file(&selected).unwrap();
    fs::hard_link(&external_file, &selected).unwrap();
    assert!(capture(&account, &held, &held).is_err());
    fs::remove_file(&selected).unwrap();
    private_file(&selected, &session);

    let source = StateSource::open(&held, &account).unwrap().unwrap();
    let original = source
        .open_member(SessionFile::MaxSession)
        .unwrap()
        .unwrap();
    private_file(&selected, b"still the original inode, different bytes");
    assert!(original.check_current().is_err());
    fs::rename(&selected, state.join("retained-original")).unwrap();
    private_file(&selected, &session);
    assert!(original.check_identity().is_err());
    assert!(source.check_current().is_err());
}

#[test]
fn original_profile_child_lookup_rejects_a_mounted_tree() {
    // procfs is an existing separate mount. No mount privileges or fixture
    // mutation are needed to exercise the profile-to-accounts lookup rule.
    let profile = SelectedDirectory::open(Path::new("/")).unwrap();
    let mounted_child = SelectedDirectory::open(Path::new("/proc")).unwrap();
    let name = OsStr::new("proc");
    let result = open_directory(profile.file(), name);
    assert!(
        matches!(result, Err(BackupError::Io(error)) if error.raw_os_error() == Some(Errno::XDEV.raw_os_error()))
    );
    assert!(check_child_mount(profile.file(), name, mounted_child.file()).is_err());
}
