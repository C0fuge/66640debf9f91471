//! Standalone snapshots of the Contact Hub SQLite database on Linux.

use std::{
    ffi::OsString,
    fs::{self, File, Permissions},
    io,
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, PermissionsExt},
    },
    path::{Path, PathBuf},
    time::Duration,
};

use rusqlite::{
    Connection, OpenFlags,
    backup::{Backup, StepResult},
};

/// A SQLite, filesystem, or validation failure during snapshot creation.
#[derive(Debug, thiserror::Error)]
pub enum BackupError {
    /// An input or staged snapshot failed validation.
    #[error("{0}")]
    Invalid(&'static str),
    /// SQLite could not read or copy the database.
    #[error("SQLite snapshot failed: {0}")]
    Sqlite(#[from] rusqlite::Error),
    /// The new database schema could not be prepared.
    #[error("preparing the snapshot database failed: {0}")]
    Database(#[from] crate::Error),
    /// Filesystem work failed before the backup was published.
    #[error("snapshot filesystem operation failed: {0}")]
    Io(#[from] io::Error),
    /// The completed file was published, but its directory could not be synced.
    #[error("snapshot was created, but syncing its directory failed: {0}")]
    Published(#[source] io::Error),
}

/// Create a standalone backup file from an existing Contact Hub database.
///
/// SQLite reads a consistent snapshot including committed WAL data. This never
/// migrates, checkpoints, or swaps the source. It copies database contents only.
/// The destination must be a new name in an existing directory. The completed
/// database is published without replacing any existing path, with mode `0600`.
pub fn create(source: &Path, output: &Path) -> Result<(), BackupError> {
    stage_database(output, |copy| copy_snapshot(source, copy))
}

fn copy_snapshot(source: &Path, copy: &mut Connection) -> Result<(), BackupError> {
    let original = open_read_only(source)?;
    check_contact_hub_schema(&original)?;
    copy.pragma_update(None, "trusted_schema", "OFF")?;
    {
        let backup = Backup::new(&original, copy)?;
        if backup.step(-1)? != StepResult::Done {
            return Err(BackupError::Invalid(
                "SQLite could not finish the snapshot. Try again after other database work settles.",
            ));
        }
    }
    check_contact_hub_schema(copy)
}

/// Restore a snapshot into a new private data directory with all accounts disabled.
///
/// Publish without replacing a file, symlink or directory at the destination.
/// Media cache, credentials and platform sessions stay outside this operation.
pub fn restore(source: &Path, destination: &Path) -> Result<(), BackupError> {
    let name = destination.file_name().ok_or(BackupError::Invalid("choose a new data directory"))?;
    let parent = destination.parent().filter(|path| !path.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let directory = File::open(parent.canonicalize()?)?;
    if !directory.metadata()?.is_dir() {
        return Err(BackupError::Invalid("the parent of the restore directory must exist"));
    }
    let directory_path = PathBuf::from(format!("/proc/self/fd/{}", directory.as_raw_fd()));
    let staging = tempfile::Builder::new().prefix(".ch-restore-")
        .permissions(Permissions::from_mode(0o700)).tempdir_in(&directory_path)?;
    stage_database_named(&staging.path().join("hub.db"), |copy| {
        copy_snapshot(source, copy)?;
        copy.pragma_update(None, "foreign_keys", "ON")?;
        crate::migrations::run(copy, crate::migrations::LATEST)?;
        copy.execute(
            "UPDATE account SET enabled=0, state='disconnected', state_detail=NULL, reconnecting=0",
            [],
        )?;
        Ok(())
    })?;
    let staged_name = staging.path().file_name().expect("temporary restore directory has a name");
    rustix::fs::renameat_with(&directory, staged_name, &directory, name, rustix::fs::RenameFlags::NOREPLACE)
        .map_err(io::Error::from)?;
    let _ = staging.keep();
    directory.sync_all().map_err(BackupError::Published)?;
    Ok(())
}

pub(crate) fn open_read_only(source: &Path) -> Result<Connection, BackupError> {
    let metadata = source.symlink_metadata()?;
    if !metadata.is_file() || metadata.nlink() != 1 {
        return Err(BackupError::Invalid(
            "source must be a regular, single-link database file",
        ));
    }
    let connection = Connection::open_with_flags(
        source,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    connection.busy_timeout(Duration::from_secs(5))?;
    connection.pragma_update(None, "trusted_schema", "OFF")?;
    Ok(connection)
}

pub(crate) fn stage_database<T>(
    output: &Path,
    write: impl FnOnce(&mut Connection) -> Result<T, BackupError>,
) -> Result<T, BackupError> {
    let name = output
        .file_name()
        .ok_or(BackupError::Invalid("choose a backup filename"))?;
    let lower = name.to_string_lossy().to_ascii_lowercase();
    if lower == "hub.db"
        || ["-wal", "-shm", "-journal"]
            .into_iter()
            .any(|suffix| lower.ends_with(suffix))
    {
        return Err(BackupError::Invalid(
            "choose a backup filename separate from live database files",
        ));
    }
    stage_database_named(output, write)
}

fn stage_database_named<T>(
    output: &Path,
    write: impl FnOnce(&mut Connection) -> Result<T, BackupError>,
) -> Result<T, BackupError> {
    let name = output.file_name().ok_or(BackupError::Invalid("choose a snapshot filename"))?;
    let parent = output
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let directory = File::open(parent.canonicalize()?)?;
    if !directory.metadata()?.is_dir() {
        return Err(BackupError::Invalid(
            "backup output directory must already exist",
        ));
    }
    // Keep creation, publication and fsync on the same opened directory even if
    // its original name is changed while SQLite is copying.
    let directory_path = PathBuf::from(format!("/proc/self/fd/{}", directory.as_raw_fd()));
    let output = directory_path.join(name);
    require_unused_destination(&output)?;

    let staging = tempfile::Builder::new()
        .prefix(".ch-backup-")
        .permissions(Permissions::from_mode(0o700))
        .tempdir_in(&directory_path)?;
    let snapshot = tempfile::NamedTempFile::new_in(staging.path())?;
    snapshot
        .as_file()
        .set_permissions(Permissions::from_mode(0o600))?;
    let mut copy = Connection::open_with_flags(snapshot.path(), OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let result = write(&mut copy)?;
    let journal_mode: String =
        copy.query_row("PRAGMA journal_mode = DELETE", [], |row| row.get(0))?;
    let integrity: String = copy.query_row("PRAGMA quick_check(1)", [], |row| row.get(0))?;
    if !journal_mode.eq_ignore_ascii_case("delete") || integrity != "ok" {
        return Err(BackupError::Invalid(
            "the completed backup did not pass SQLite checks",
        ));
    }
    copy.close().map_err(|(_, error)| error)?;
    snapshot.as_file().sync_all()?;

    require_unused_destination(&output)?;
    snapshot
        .persist_noclobber(output)
        .map_err(|error| error.error)?;
    directory.sync_all().map_err(BackupError::Published)?;
    Ok(result)
}

fn require_unused_destination(path: &Path) -> Result<(), BackupError> {
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let mut candidate = OsString::from(path.as_os_str());
        candidate.push(suffix);
        match fs::symlink_metadata(candidate) {
            Ok(_) => {
                return Err(BackupError::Invalid(
                    "backup destination or its SQLite sidecar already exists",
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

fn check_contact_hub_schema(connection: &Connection) -> Result<(), BackupError> {
    // The historic versions have no application_id. Require a supported schema
    // version and the identity/settings tables present from migration 1 onward.
    let version = crate::migrations::current_version(connection)?;
    let required: i64 = connection.query_row(
        "SELECT count(*) FROM sqlite_schema WHERE type = 'table' AND name IN
         ('plugin', 'account', 'platform_handle', 'settings')",
        [],
        |row| row.get(0),
    )?;
    if !(1..=crate::migrations::LATEST).contains(&version) || required != 4 {
        return Err(BackupError::Invalid(
            "source is not a supported Contact Hub database",
        ));
    }
    Ok(())
}
