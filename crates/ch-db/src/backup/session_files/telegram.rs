use std::{
    ffi::OsStr,
    fs::{OpenOptions, Permissions},
    io::{self, Read},
    os::{
        fd::AsRawFd,
        unix::fs::{FileExt, OpenOptionsExt, PermissionsExt},
    },
    path::{Path, PathBuf},
};

use rusqlite::{
    Connection, OpenFlags,
    backup::{Backup, StepResult},
};
use rustix::fs::OFlags;

use super::{BackupError, HeldFile, SessionFile, StateSource, Workspace, absent};
use crate::backup::{lock_sqlite_file, read_connection, stage_database_in};

const SESSION: SessionFile = SessionFile::Telegram;
const WAL: &str = "telegram.session-wal";
const SHM: &str = "telegram.session-shm";
const JOURNAL: &str = "telegram.session-journal";

pub(super) fn capture(source: &StateSource, workspace: &Workspace) -> Result<bool, BackupError> {
    let Some(frozen) = FrozenSource::open(source)? else {
        return Ok(false);
    };

    let input = frozen.stage(workspace)?;
    frozen.check_current(source)?;
    let name = OsStr::new(SESSION.basename());
    // SQLite opens only this private pair of held database bytes. It builds
    // its own WAL index in scratch; the native SHM file never leaves the source.
    let staged = read_connection(&input.path().join(name), OpenFlags::empty())?;
    staged.pragma_update(None, "temp_store", "MEMORY")?;
    let read = staged.unchecked_transaction()?;
    let size: i64 = read.query_row(
        "SELECT page_count * page_size FROM pragma_page_count, pragma_page_size",
        [],
        |row| row.get(0),
    )?;
    if !u64::try_from(size).is_ok_and(|size| (1..=SESSION.max_bytes()).contains(&size)) {
        return Err(BackupError::Invalid(
            "invalid Telegram session database size",
        ));
    }
    check_session_schema(&read)?;
    stage_database_in(
        &workspace.directory,
        name,
        |copy| {
            copy.pragma_update(None, "trusted_schema", "OFF")?;
            copy.pragma_update(None, "temp_store", "MEMORY")?;
            if Backup::new(&read, copy)?.step(-1)? != StepResult::Done {
                return Err(BackupError::Invalid(
                    "Telegram session backup did not finish",
                ));
            }
            Ok(())
        },
        |commit| commit(),
    )?;
    read.commit()?;
    staged.close().map_err(|(_, error)| error)?;
    frozen.check_current(source)?;
    workspace.check_current()?;
    Ok(true)
}

pub(super) fn validate_restored(workspace: &Workspace) -> Result<(), BackupError> {
    let main = workspace.open(SESSION)?;
    if header_mode(&main)? != [1, 1]
        || !absent(&workspace.directory, WAL)?
        || !absent(&workspace.directory, SHM)?
        || !absent(&workspace.directory, JOURNAL)?
    {
        return Err(BackupError::Invalid(
            "Telegram session must be a standalone database",
        ));
    }
    // The path starts with this process's held scratch dirfd. The member
    // itself is opened without a symlink by the private file check above.
    let path = workspace.temp.path().join(SESSION.basename());
    let session = read_connection(&path, OpenFlags::empty())?;
    session.pragma_update(None, "temp_store", "MEMORY")?;
    check_session_schema(&session)?;
    let integrity: String = session.query_row("PRAGMA quick_check(1)", [], |row| row.get(0))?;
    if integrity != "ok" {
        return Err(BackupError::Invalid("invalid Telegram session database"));
    }
    session.close().map_err(|(_, error)| error)?;
    main.check_current()?;
    workspace.check_current()
}

struct FrozenSource<'a> {
    main: HeldFile<'a>,
    sidecars: Sidecars<'a>,
}

impl<'a> FrozenSource<'a> {
    fn open(source: &'a StateSource) -> Result<Option<Self>, BackupError> {
        // An exclusive OFD lock requires a read/write FD. The live main FD is
        // only used for metadata, locking and reads.
        let Some(main) = HeldFile::open_with_access(
            source.directory.file(),
            SESSION.basename(),
            SESSION.max_bytes(),
            OFlags::RDWR,
        )?
        else {
            source.check_current()?;
            for sidecar in [WAL, SHM, JOURNAL] {
                if !absent(source.directory.file(), sidecar)? {
                    return Err(BackupError::Invalid(
                        "Telegram session has no original main file",
                    ));
                }
            }
            return Ok(None);
        };
        let sidecars = Sidecars::observe(source, &main)?;
        // The native SQLite Unix VFS takes exclusive database-file locks for
        // rollback writes and for WAL that bypasses SHM in exclusive mode.
        // In ordinary WAL mode, write, checkpoint and recovery locks are on
        // SHM. OFD read locks on both held files exclude those POSIX locks.
        // A cold WAL has no SHM to lock yet; exclude SQLite's shared
        // main-file lock too, so no new writer can open a fresh WAL.
        lock_sqlite_file(&main.file, matches!(&sidecars, Sidecars::ColdWal))?;
        if let Sidecars::Wal(files) = &sidecars {
            lock_sqlite_file(&files.shm.file, false)?;
        }
        let frozen = Self { main, sidecars };
        frozen.check_current(source)?;
        Ok(Some(frozen))
    }

    fn check_current(&self, source: &StateSource) -> Result<(), BackupError> {
        source.check_current()?;
        self.main.check_current()?;
        self.sidecars.check_current(source)
    }

    fn stage(&self, workspace: &Workspace) -> Result<tempfile::TempDir, BackupError> {
        workspace.check_current()?;
        let parent = PathBuf::from(format!("/proc/self/fd/{}", workspace.directory.as_raw_fd()));
        let input = tempfile::Builder::new()
            .prefix(".sqlite-input-")
            .permissions(Permissions::from_mode(0o700))
            .tempdir_in(parent)?;
        stage_file(&self.main, input.path())?;
        if let Sidecars::Wal(files) = &self.sidecars {
            stage_file(&files.wal, input.path())?;
        }
        Ok(input)
    }
}

fn stage_file(source: &HeldFile<'_>, directory: &Path) -> Result<(), BackupError> {
    // The fd was opened once under the original held account. Even a
    // replacement at its old basename cannot redirect these reads.
    let mut copy = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(directory.join(source.name))?;
    copy.set_permissions(Permissions::from_mode(0o600))?;
    let size = source.original.len();
    let copied = io::copy(&mut (&source.file).take(size + 1), &mut copy)?;
    if copied != size {
        return Err(BackupError::Invalid(
            "original Telegram session changed during copy",
        ));
    }
    Ok(())
}

enum Sidecars<'a> {
    Rollback,
    ColdWal,
    Wal(Box<WalSidecars<'a>>),
}

struct WalSidecars<'a> {
    wal: HeldFile<'a>,
    shm: HeldFile<'a>,
}

impl<'a> Sidecars<'a> {
    fn observe(source: &'a StateSource, main: &HeldFile<'_>) -> Result<Self, BackupError> {
        let directory = source.directory.file();
        let mode = header_mode(main)?;
        let wal = HeldFile::open(directory, WAL, SESSION.max_bytes())?;
        let shm = HeldFile::open(directory, SHM, SESSION.max_bytes())?;
        match (mode, wal, shm) {
            ([1, 1], None, None) => Ok(Self::Rollback),
            ([2, 2], None, None) => Ok(Self::ColdWal),
            ([2, 2], Some(wal), Some(shm)) => Ok(Self::Wal(Box::new(WalSidecars { wal, shm }))),
            _ => Err(BackupError::Invalid("incomplete Telegram SQLite state")),
        }
    }

    fn check_current(&self, source: &StateSource) -> Result<(), BackupError> {
        let directory = source.directory.file();
        if !absent(directory, JOURNAL)? {
            return Err(BackupError::Invalid(
                "Telegram session has a pending rollback journal",
            ));
        }
        match self {
            Self::Wal(files) => {
                files.wal.check_current()?;
                // SQLite readers use the WAL index for ordinary read
                // bookkeeping. Pin its inode; the main and WAL bytes carry
                // the database and must retain their original revision.
                files.shm.check_identity()?;
            }
            Self::Rollback | Self::ColdWal
                if !absent(directory, WAL)? || !absent(directory, SHM)? =>
            {
                return Err(BackupError::Invalid("Telegram SQLite sidecars changed"));
            }
            _ => {}
        }
        Ok(())
    }
}

fn header_mode(main: &HeldFile<'_>) -> Result<[u8; 2], BackupError> {
    let mut header = [0; 20];
    main.file.read_exact_at(&mut header, 0)?;
    if &header[..16] != b"SQLite format 3\0" {
        return Err(BackupError::Invalid(
            "invalid Telegram session SQLite header",
        ));
    }
    Ok([header[18], header[19]])
}

type Column = (&'static str, &'static str, i64);
const TABLES: &[(&str, &[Column])] = &[
    ("version", &[("version", "INTEGER", 1)]),
    (
        "sessions",
        &[
            ("dc_id", "INTEGER", 1),
            ("server_address", "TEXT", 0),
            ("port", "INTEGER", 0),
            ("auth_key", "BLOB", 0),
            ("takeout_id", "INTEGER", 0),
            ("tmp_auth_key", "BLOB", 0),
        ],
    ),
    (
        "entities",
        &[
            ("id", "INTEGER", 1),
            ("hash", "INTEGER", 0),
            ("username", "TEXT", 0),
            ("phone", "INTEGER", 0),
            ("name", "TEXT", 0),
            ("date", "INTEGER", 0),
        ],
    ),
    (
        "sent_files",
        &[
            ("md5_digest", "BLOB", 1),
            ("file_size", "INTEGER", 2),
            ("type", "INTEGER", 3),
            ("id", "INTEGER", 0),
            ("hash", "INTEGER", 0),
        ],
    ),
    (
        "update_state",
        &[
            ("id", "INTEGER", 1),
            ("pts", "INTEGER", 0),
            ("qts", "INTEGER", 0),
            ("date", "INTEGER", 0),
            ("seq", "INTEGER", 0),
        ],
    ),
];

fn check_session_schema(connection: &Connection) -> Result<(), BackupError> {
    let unexpected: bool = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE NOT (
            (type = 'table' AND name IN ('version','sessions','entities','sent_files','update_state'))
            OR (type = 'index' AND name = 'sqlite_autoindex_sent_files_1' AND tbl_name = 'sent_files' AND sql IS NULL)
        ))",
        [],
        |row| row.get(0),
    )?;
    let invalid = BackupError::Invalid("unsupported Telegram session schema");
    if unexpected {
        return Err(invalid);
    }
    let mut table = connection.prepare(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_list WHERE schema = 'main' AND name = ?1 AND type = 'table')",
    )?;
    let mut columns = connection.prepare(
        "SELECT name, type, pk, hidden FROM pragma_table_xinfo(?1, 'main') ORDER BY cid",
    )?;
    for &(name, expected) in TABLES {
        if !table.query_row([name], |row| row.get::<_, bool>(0))? {
            return Err(invalid);
        }
        let mut rows = columns.query([name])?;
        for &(name, kind, key) in expected {
            let Some(row) = rows.next()? else {
                return Err(invalid);
            };
            if row.get::<_, String>(0)? != name
                || !row.get::<_, String>(1)?.eq_ignore_ascii_case(kind)
                || row.get::<_, i64>(2)? != key
                || row.get::<_, i64>(3)? != 0
            {
                return Err(invalid);
            }
        }
        if rows.next()?.is_some() {
            return Err(invalid);
        }
    }
    let version: bool = connection.query_row(
        "SELECT count(*) = 1 AND ifnull(max(version = 8), 0) FROM version",
        [],
        |row| row.get(0),
    )?;
    let authorized: bool = connection.query_row(
        "SELECT count(*) = 1 AND ifnull(max(
            dc_id > 0 AND typeof(server_address) = 'text' AND length(server_address) BETWEEN 1 AND 255
            AND typeof(port) = 'integer' AND port BETWEEN 1 AND 65535
            AND typeof(auth_key) = 'blob' AND length(auth_key) = 256
        ), 0) FROM sessions",
        [],
        |row| row.get(0),
    )?;
    if !version || !authorized {
        return Err(BackupError::Invalid(
            "Telegram session is missing supported authentication",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::{fs, path::Path};

    use rustix::fs::{RenameFlags, renameat_with};

    use super::*;
    use crate::backup::{
        SelectedDirectory,
        session_files::{
            SessionAccount, SessionKind,
            tests::{account_state, fake_telegram, temporary},
        },
    };

    fn read_marker(path: &Path) -> i64 {
        let session = read_connection(path, OpenFlags::empty()).unwrap();
        session
            .query_row("SELECT pts FROM update_state WHERE id = 1", [], |row| {
                row.get(0)
            })
            .unwrap()
    }

    #[test]
    fn held_main_staging_cannot_adopt_a_foreign_session_at_the_original_name() {
        let profile = temporary();
        let account = SessionAccount::new(SessionKind::Telegram, "sandbox-telegram").unwrap();
        let state = account_state(profile.path(), account.id());
        let main = state.join(SESSION.basename());
        let foreign_name = "foreign.session";
        let foreign = state.join(foreign_name);
        let writer = fake_telegram(&state);
        writer
            .execute("INSERT INTO update_state VALUES (1, 23, 0, 0, 0)", [])
            .unwrap();
        writer.close().unwrap();
        fs::copy(&main, &foreign).unwrap();
        let other_writer = Connection::open(&foreign).unwrap();
        other_writer
            .execute("UPDATE update_state SET pts = 99", [])
            .unwrap();
        other_writer.close().unwrap();

        let held = SelectedDirectory::open(profile.path()).unwrap();
        let source = StateSource::open(&held, &account).unwrap().unwrap();
        let frozen = FrozenSource::open(&source).unwrap().unwrap();
        let workspace = Workspace::new(&held).unwrap();
        let directory = source.directory.file();
        let exchange = || {
            renameat_with(
                directory,
                SESSION.basename(),
                directory,
                foreign_name,
                RenameFlags::EXCHANGE,
            )
            .unwrap();
        };
        // Keep the entire ancestor chain, but replace the basename with
        // another complete, valid Telethon session for the duration of staging.
        exchange();
        assert_eq!(read_marker(&main), 99);
        let staged = frozen.stage(&workspace).unwrap();
        assert_eq!(read_marker(&staged.path().join(SESSION.basename())), 23);
        assert!(frozen.check_current(&source).is_err());
        exchange();
        assert!(frozen.check_current(&source).is_err());
    }

    #[test]
    fn active_wal_write_lock_vetoes_capture() {
        let profile = temporary();
        let account = SessionAccount::new(SessionKind::Telegram, "sandbox-telegram").unwrap();
        let state = account_state(profile.path(), account.id());
        let writer = fake_telegram(&state);
        writer.pragma_update(None, "journal_mode", "WAL").unwrap();
        writer
            .execute_batch("BEGIN IMMEDIATE; INSERT INTO update_state VALUES (1, 23, 0, 0, 0);")
            .unwrap();
        let held = SelectedDirectory::open(profile.path()).unwrap();
        let source = StateSource::open(&held, &account).unwrap().unwrap();
        let result = FrozenSource::open(&source);
        assert!(matches!(result, Err(BackupError::Io(error)) if
            matches!(error.raw_os_error(), Some(nix::libc::EAGAIN | nix::libc::EACCES))));
        writer.execute_batch("ROLLBACK").unwrap();
    }
}
