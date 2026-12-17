//! Standalone snapshots of the Contact Hub SQLite database on Linux.

pub mod archive;
pub mod session_files;

use std::{
    ffi::{OsStr, OsString},
    fs::{self, File, Permissions},
    io,
    os::{
        fd::AsRawFd,
        unix::fs::{FileExt, MetadataExt, PermissionsExt},
    },
    path::{Component, Path, PathBuf},
    time::Duration,
};

use nix::{
    fcntl::{FcntlArg, fcntl},
    libc,
};
use rusqlite::{
    Connection, OpenFlags,
    backup::{Backup, StepResult},
    config::DbConfig,
};

const SIDECARS: [&str; 3] = ["-wal", "-shm", "-journal"];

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

/// A pre-existing native-selected directory held for one snapshot operation.
pub struct SelectedDirectory {
    path: PathBuf,
    directories: Vec<File>,
}

impl SelectedDirectory {
    /// Open every component without following symlinks.
    pub fn open(path: &Path) -> Result<Self, BackupError> {
        let flags = rustix::fs::OFlags::RDONLY
            | rustix::fs::OFlags::DIRECTORY
            | rustix::fs::OFlags::NOFOLLOW
            | rustix::fs::OFlags::CLOEXEC;
        if !path.is_absolute() {
            return Err(BackupError::Invalid("choose an absolute directory"));
        }
        let mut directories = vec![File::from(
            rustix::fs::open("/", flags, rustix::fs::Mode::empty()).map_err(io::Error::from)?,
        )];
        for component in path.components().skip(1) {
            let Component::Normal(name) = component else {
                return Err(BackupError::Invalid("invalid directory component"));
            };
            if directories.len() == 64 {
                return Err(BackupError::Invalid("directory path is too deep"));
            }
            let file = rustix::fs::openat(
                directories.last().expect("root directory is held"),
                name,
                flags,
                rustix::fs::Mode::empty(),
            )
            .map_err(io::Error::from)?;
            directories.push(file.into());
        }
        let selected = Self {
            path: path.to_owned(),
            directories,
        };
        selected.check_current()?;
        Ok(selected)
    }

    fn file(&self) -> &File {
        self.directories.last().expect("root directory is held")
    }

    /// Whether this directory was reached through the actual given ancestor.
    pub fn is_within(&self, ancestor: &Self) -> Result<bool, BackupError> {
        let original = identity(ancestor.file())?;
        for directory in &self.directories {
            if identity(directory)? == original {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Physical identity of the directory held by this selection.
    pub fn identity(&self) -> Result<(u64, u64), BackupError> {
        identity(self.file()).map_err(BackupError::Io)
    }

    fn check_current(&self) -> Result<(), BackupError> {
        let names = self.path.components().skip(1);
        for (pair, name) in self.directories.windows(2).zip(names) {
            let current = rustix::fs::statat(
                &pair[0],
                name.as_os_str(),
                rustix::fs::AtFlags::SYMLINK_NOFOLLOW,
            )
            .map_err(io::Error::from)?;
            let held = rustix::fs::fstat(&pair[1]).map_err(io::Error::from)?;
            if (current.st_dev, current.st_ino) != (held.st_dev, held.st_ino) {
                return Err(BackupError::Invalid("selected directory changed"));
            }
        }
        Ok(())
    }
}

fn identity(file: &File) -> io::Result<(u64, u64)> {
    let metadata = file.metadata()?;
    Ok((metadata.dev(), metadata.ino()))
}

/// Identity of the live database captured while opening Core's first connection.
pub struct LiveDatabase {
    path: PathBuf,
    parent: SelectedDirectory,
    file: File,
}

impl LiveDatabase {
    /// Hold the actual configured database inode without following a symlink.
    pub fn open(path: &Path) -> Result<Self, BackupError> {
        Self::open_named(path, false)
    }

    /// Capture the database before SQLite's first open, creating a private
    /// empty file exclusively when this is a fresh profile.
    pub fn open_or_create(path: &Path) -> Result<Self, BackupError> {
        Self::open_named(path, true)
    }

    fn open_named(path: &Path, create: bool) -> Result<Self, BackupError> {
        let parent = SelectedDirectory::open(
            path.parent()
                .ok_or(BackupError::Invalid("invalid live database path"))?,
        )?;
        let name = path
            .file_name()
            .ok_or(BackupError::Invalid("invalid live database path"))?;
        let no_follow = rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::CLOEXEC;
        let hold = || {
            rustix::fs::openat(
                parent.file(),
                name,
                rustix::fs::OFlags::PATH | no_follow,
                rustix::fs::Mode::empty(),
            )
        };
        let file = match hold() {
            Err(rustix::io::Errno::NOENT) if create => {
                let new_flags = rustix::fs::OFlags::CREATE
                    | rustix::fs::OFlags::EXCL
                    | rustix::fs::OFlags::RDWR
                    | no_follow;
                match rustix::fs::openat(
                    parent.file(),
                    name,
                    new_flags,
                    rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
                ) {
                    Err(rustix::io::Errno::EXIST) => hold(),
                    Ok(created) => {
                        let held = hold().map_err(io::Error::from)?;
                        let before = rustix::fs::fstat(&created).map_err(io::Error::from)?;
                        let after = rustix::fs::fstat(&held).map_err(io::Error::from)?;
                        if (before.st_dev, before.st_ino) != (after.st_dev, after.st_ino) {
                            return Err(BackupError::Invalid("new live database was replaced"));
                        }
                        Ok(held)
                    }
                    Err(error) => Err(error),
                }
            }
            result => result,
        }
        .map_err(io::Error::from)?;
        let original = Self {
            path: path.to_owned(),
            parent,
            file: file.into(),
        };
        original.check_current()?;
        Ok(original)
    }

    fn check_current(&self) -> Result<(), BackupError> {
        self.parent.check_current()?;
        let named = rustix::fs::statat(
            self.parent.file(),
            self.path.file_name().expect("live database basename"),
            rustix::fs::AtFlags::SYMLINK_NOFOLLOW,
        )
        .map_err(io::Error::from)?;
        let held = rustix::fs::fstat(&self.file).map_err(io::Error::from)?;
        if (held.st_dev, held.st_ino) != (named.st_dev, named.st_ino)
            || rustix::fs::FileType::from_raw_mode(held.st_mode)
                != rustix::fs::FileType::RegularFile
            || held.st_nlink != 1
        {
            return Err(BackupError::Invalid("live database was replaced"));
        }
        Ok(())
    }

    /// Confirm the connection still names the originally opened database.
    pub fn check_connection(&self, source: &Connection) -> Result<(), BackupError> {
        if source.path().map(Path::new) != Some(self.path.as_path()) {
            return Err(BackupError::Invalid(
                "connection names a different database",
            ));
        }
        self.check_current()
    }
}

type DirectoryRevision = ((i64, i64), (i64, i64));

fn directory_revision(directory: &SelectedDirectory) -> io::Result<DirectoryRevision> {
    held_directory_revision(directory.file())
}

fn held_directory_revision(directory: &File) -> io::Result<DirectoryRevision> {
    let parent = directory.metadata()?;
    Ok((
        (parent.mtime(), parent.mtime_nsec()),
        (parent.ctime(), parent.ctime_nsec()),
    ))
}

/// A standalone restore source opened from the original native selection.
pub struct SelectedSnapshot {
    parent: SelectedDirectory,
    name: OsString,
    file: File,
    metadata: fs::Metadata,
}

impl SelectedSnapshot {
    /// Hold a regular, single-link file without opening a symlink or blocking
    /// on a FIFO. Its private staged copy will be the only SQLite input.
    pub fn open(path: &Path) -> Result<Self, BackupError> {
        let snapshot = Self::open_regular(path)?;
        let mut header = [0; 20];
        snapshot.file.read_exact_at(&mut header, 0)?;
        if &header[..16] != b"SQLite format 3\0" || header[18..20] != [1, 1] {
            return Err(BackupError::Invalid("choose a standalone SQLite snapshot"));
        }
        snapshot.check_current()?;
        Ok(snapshot)
    }

    fn open_regular(path: &Path) -> Result<Self, BackupError> {
        let parent = SelectedDirectory::open(
            path.parent()
                .ok_or(BackupError::Invalid("choose a snapshot file"))?,
        )?;
        let name = path
            .file_name()
            .ok_or(BackupError::Invalid("choose a snapshot file"))?;
        let observed =
            rustix::fs::statat(parent.file(), name, rustix::fs::AtFlags::SYMLINK_NOFOLLOW)
                .map_err(io::Error::from)?;
        if rustix::fs::FileType::from_raw_mode(observed.st_mode)
            != rustix::fs::FileType::RegularFile
        {
            return Err(BackupError::Invalid("choose a regular snapshot file"));
        }
        let flags = rustix::fs::OFlags::RDONLY
            | rustix::fs::OFlags::NOFOLLOW
            | rustix::fs::OFlags::NONBLOCK
            | rustix::fs::OFlags::CLOEXEC;
        let file = rustix::fs::openat(parent.file(), name, flags, rustix::fs::Mode::empty())
            .map_err(io::Error::from)?;
        let opened = rustix::fs::fstat(&file).map_err(io::Error::from)?;
        let file = File::from(file);
        let metadata = file.metadata()?;
        if (opened.st_dev, opened.st_ino) != (observed.st_dev, observed.st_ino)
            || !metadata.is_file()
            || metadata.nlink() != 1
        {
            return Err(BackupError::Invalid("snapshot file changed"));
        }
        let snapshot = Self {
            parent,
            name: name.to_owned(),
            file,
            metadata,
        };
        snapshot.check_current()?;
        Ok(snapshot)
    }

    /// Detect the live SQLite database even if the native selection aliases it.
    pub fn same_file(&self, path: &Path) -> Result<bool, BackupError> {
        let other = fs::metadata(path)?;
        Ok((other.dev(), other.ino()) == (self.metadata.dev(), self.metadata.ino()))
    }

    fn check_current(&self) -> Result<(), BackupError> {
        self.parent.check_current()?;
        let named = rustix::fs::statat(
            self.parent.file(),
            &self.name,
            rustix::fs::AtFlags::SYMLINK_NOFOLLOW,
        )
        .map_err(io::Error::from)?;
        let held = rustix::fs::fstat(&self.file).map_err(io::Error::from)?;
        if (held.st_dev, held.st_ino) != (named.st_dev, named.st_ino) {
            return Err(BackupError::Invalid("selected snapshot was replaced"));
        }
        for suffix in SIDECARS {
            let mut sidecar = self.name.clone();
            sidecar.push(suffix);
            match rustix::fs::statat(
                self.parent.file(),
                sidecar,
                rustix::fs::AtFlags::SYMLINK_NOFOLLOW,
            ) {
                Err(rustix::io::Errno::NOENT) => {}
                Ok(_) => return Err(BackupError::Invalid("snapshot has a SQLite sidecar")),
                Err(error) => return Err(io::Error::from(error).into()),
            }
        }
        let current = self.file.metadata()?;
        let original = &self.metadata;
        if current.len() != original.len()
            || current.nlink() != 1
            || (current.mtime(), current.mtime_nsec()) != (original.mtime(), original.mtime_nsec())
            || (current.ctime(), current.ctime_nsec()) != (original.ctime(), original.ctime_nsec())
        {
            return Err(BackupError::Invalid("snapshot file changed"));
        }
        Ok(())
    }

    fn lock_for_copy(&self) -> Result<(), BackupError> {
        lock_sqlite_file(&self.file, false)
    }
}

// A whole-file OFD lock conflicts with overlapping SQLite POSIX locks,
// including locks in this process. It lasts until the held file closes.
fn lock_sqlite_file(file: &File, exclusive: bool) -> Result<(), BackupError> {
    let lock = libc::flock {
        l_type: (if exclusive { libc::F_WRLCK } else { libc::F_RDLCK }) as _,
        l_whence: libc::SEEK_SET as _,
        l_start: 0,
        l_len: 0,
        l_pid: 0,
    };
    fcntl(file.as_raw_fd(), FcntlArg::F_OFD_SETLK(&lock))
        .map_err(|error| io::Error::from_raw_os_error(error as i32))?;
    Ok(())
}

/// Wrap only the irreversible publication step in a caller's settlement fence.
type Publish<'a> = Box<dyn FnOnce() -> Result<(), BackupError> + 'a>;

/// One unpublished profile's validated directory, SQLite connection and keyring witness.
/// Only the native restore pipeline can issue this borrow.
pub struct RestoreCredentialStage<'a> {
    directory: &'a File,
    profile: &'a crate::profile_keyring::ProfileKeyring,
    connection: &'a Connection,
    revision: DirectoryRevision,
    application_lock: Option<&'a File>,
}

impl RestoreCredentialStage<'_> {
    /// Recheck that the held database and marker still prove the fresh namespace.
    pub fn check(&self) -> Result<(), BackupError> {
        check_restored_stage(
            self.directory,
            self.profile,
            self.revision,
            self.application_lock,
        )?;
        self.profile
            .check_connection(self.directory, self.connection)?;
        check_restored_stage(
            self.directory,
            self.profile,
            self.revision,
            self.application_lock,
        )
    }

    /// The exact nonce for this unpublished stage, derived from both witnesses.
    pub fn namespace(&self) -> Result<String, BackupError> {
        self.check()?;
        self.profile.namespace().ok_or(BackupError::Invalid(
            "restored profile credential identity was not staged",
        ))
    }

    /// The validated read-only SQLite connection held by the stage.
    pub fn database(&self) -> &Connection {
        self.connection
    }
}

fn check_restored_stage(
    directory: &File,
    profile: &crate::profile_keyring::ProfileKeyring,
    revision: DirectoryRevision,
    application_lock: Option<&File>,
) -> Result<(), BackupError> {
    profile.check(directory)?;
    if let Some(lock) = application_lock {
        let named = rustix::fs::statat(
            directory,
            crate::profile_keyring::APPLICATION_LOCK,
            rustix::fs::AtFlags::SYMLINK_NOFOLLOW,
        )
        .map_err(io::Error::from)?;
        if (named.st_dev, named.st_ino) != identity(lock)? || named.st_nlink != 1 {
            return Err(BackupError::Invalid("restored stage lock was replaced"));
        }
    }
    for name in ["hub.db-wal", "hub.db-shm", "hub.db-journal"] {
        match rustix::fs::statat(directory, name, rustix::fs::AtFlags::SYMLINK_NOFOLLOW) {
            Err(rustix::io::Errno::NOENT) => {}
            Err(error) => return Err(io::Error::from(error).into()),
            Ok(_) => return Err(BackupError::Invalid("restored stage has a SQLite sidecar")),
        }
    }
    if held_directory_revision(directory)? != revision {
        return Err(BackupError::Invalid(
            "restored stage changed during credential preparation",
        ));
    }
    Ok(())
}

fn lock_unpublished_profile(directory: &File) -> Result<File, BackupError> {
    let file = File::from(
        rustix::fs::openat(
            directory,
            crate::profile_keyring::APPLICATION_LOCK,
            rustix::fs::OFlags::RDWR
                | rustix::fs::OFlags::CREATE
                | rustix::fs::OFlags::EXCL
                | rustix::fs::OFlags::NOFOLLOW
                | rustix::fs::OFlags::CLOEXEC,
            rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
        )
        .map_err(io::Error::from)?,
    );
    file.try_lock().map_err(|error| io::Error::other(error))?;
    file.sync_all()?;
    Ok(file)
}

/// Rollback for the credentials installed during this restore. Only the successful
/// no-replace directory rename disarms it.
pub struct RestoreCredentialSettlement(Option<Box<dyn FnOnce() -> Result<(), BackupError> + Send>>);

impl RestoreCredentialSettlement {
    /// Retain the rollback that owns only this operation's credential writes.
    pub fn new(rollback: impl FnOnce() -> Result<(), BackupError> + Send + 'static) -> Self {
        Self(Some(Box::new(rollback)))
    }

    fn rollback(&mut self) -> Result<(), BackupError> {
        match self.0.take() {
            Some(rollback) => rollback(),
            None => Ok(()),
        }
    }

    fn published(&mut self) {
        self.0.take();
    }
}

impl Drop for RestoreCredentialSettlement {
    fn drop(&mut self) {
        let _ = self.rollback();
    }
}

type PrepareCredentials<'a> = Box<
    dyn FnOnce(RestoreCredentialStage<'_>) -> Result<RestoreCredentialSettlement, BackupError> + 'a,
>;

/// Create a standalone backup file from an existing Contact Hub database.
///
/// SQLite reads a consistent snapshot including committed WAL data. This never
/// migrates, checkpoints, or swaps the source. It copies database contents only.
/// The destination must be a new name in an existing directory. The completed
/// database is published without replacing any existing path, with mode `0600`.
pub fn create(source: &Path, output: &Path) -> Result<(), BackupError> {
    stage_database(output, |copy| copy_snapshot(source, copy))
}

/// Create a desktop snapshot without app passcode material in the exact
/// directory captured after a native selection.
pub fn create_selected(
    source: &Connection,
    live: &LiveDatabase,
    scratch: &SelectedDirectory,
    output: &SelectedDirectory,
    name: &OsStr,
    publish: impl FnOnce(Publish<'_>) -> Result<(), BackupError>,
) -> Result<(), BackupError> {
    validate_backup_name(name)?;
    let mut sanitized = PrivateDatabase::open(scratch)?;
    let revision = directory_revision(&live.parent)?;
    live.check_connection(source)?;
    copy_open_snapshot(source, &mut sanitized.connection)?;
    live.check_connection(source)?;
    if directory_revision(&live.parent)? != revision {
        return Err(BackupError::Invalid(
            "live database directory changed during the copy",
        ));
    }
    crate::profile_keyring::scrub_witness(&sanitized.connection)?;
    scrub_passcode(&sanitized.connection)?;
    stage_database_in(
        output.file(),
        name,
        |copy| {
            copy_open_snapshot(&sanitized.connection, copy)?;
            verify_passcode_absent(copy)
        },
        |commit| {
            publish(Box::new(|| {
                output.check_current()?;
                commit()
            }))
        },
    )
}

struct PrivateDatabase {
    // Close SQLite before removing its database file and workspace directory.
    connection: Connection,
    _file: tempfile::NamedTempFile,
    workspace: tempfile::TempDir,
}

impl PrivateDatabase {
    fn open(scratch: &SelectedDirectory) -> Result<Self, BackupError> {
        scratch.check_current()?;
        let anchored = PathBuf::from(format!("/proc/self/fd/{}", scratch.file().as_raw_fd()));
        let workspace = tempfile::Builder::new()
            .prefix(".ch-database-work-")
            .permissions(Permissions::from_mode(0o700))
            .tempdir_in(anchored)?;
        let file = tempfile::NamedTempFile::new_in(workspace.path())?;
        file.as_file()
            .set_permissions(Permissions::from_mode(0o600))?;
        let connection =
            Connection::open_with_flags(file.path(), OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        Ok(Self {
            connection,
            _file: file,
            workspace,
        })
    }
}

fn copy_snapshot(source: &Path, copy: &mut Connection) -> Result<(), BackupError> {
    let original = open_read_only(source)?;
    copy_open_snapshot(&original, copy)
}

fn copy_open_snapshot(original: &Connection, copy: &mut Connection) -> Result<(), BackupError> {
    check_contact_hub_schema(original)?;
    copy.pragma_update(None, "trusted_schema", "OFF")?;
    {
        let backup = Backup::new(original, copy)?;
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
/// The restored credential namespace is bound to the published profile and
/// marker and database inodes. To move it by copying, use a fresh restore.
pub fn restore(source: &Path, destination: &Path) -> Result<(), BackupError> {
    let name = destination
        .file_name()
        .ok_or(BackupError::Invalid("choose a new data directory"))?;
    let parent = destination
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let directory = File::open(parent.canonicalize()?)?;
    if !directory.metadata()?.is_dir() {
        return Err(BackupError::Invalid(
            "the parent of the restore directory must exist",
        ));
    }
    restore_in(
        &directory,
        name,
        |copy| {
            copy_snapshot(source, copy)?;
            prepare_restored(copy, false)
        },
        |commit| commit(),
    )
}

/// Restore the held native selection into a fresh directory under the exact
/// selected parent. Copy the held source into private staging so SQLite can
/// never follow a replaced input path or open external WAL and journal files.
pub fn restore_selected(
    source: SelectedSnapshot,
    scratch: &SelectedDirectory,
    output: &SelectedDirectory,
    name: &OsStr,
    check: impl FnMut() -> Result<(), BackupError>,
    publish: impl FnOnce(Publish<'_>) -> Result<(), BackupError>,
) -> Result<(), BackupError> {
    restore_selected_impl(source, scratch, output, name, check, None, publish)
}

/// Restore using the same native-selected files and publish fence, with an explicit
/// credential installer given only the validated private stage. This is a trusted
/// Rust integration hook for credential-bearing backup formats.
#[doc(hidden)]
pub fn restore_selected_with_credentials(
    source: SelectedSnapshot,
    scratch: &SelectedDirectory,
    output: &SelectedDirectory,
    name: &OsStr,
    check: impl FnMut() -> Result<(), BackupError>,
    install: impl FnOnce(RestoreCredentialStage<'_>) -> Result<RestoreCredentialSettlement, BackupError>,
    publish: impl FnOnce(Publish<'_>) -> Result<(), BackupError>,
) -> Result<(), BackupError> {
    restore_selected_impl(
        source,
        scratch,
        output,
        name,
        check,
        Some(Box::new(install)),
        publish,
    )
}

fn restore_selected_impl(
    mut source: SelectedSnapshot,
    scratch: &SelectedDirectory,
    output: &SelectedDirectory,
    name: &OsStr,
    mut check: impl FnMut() -> Result<(), BackupError>,
    install: Option<PrepareCredentials<'_>>,
    publish: impl FnOnce(Publish<'_>) -> Result<(), BackupError>,
) -> Result<(), BackupError> {
    use std::io::{Read, Write};

    check()?;
    let mut sanitized = PrivateDatabase::open(scratch)?;
    {
        source.lock_for_copy()?;
        let parent_revision = directory_revision(&source.parent)?;
        source.check_current()?;
        let mut selected = tempfile::NamedTempFile::new_in(sanitized.workspace.path())?;
        selected
            .as_file()
            .set_permissions(Permissions::from_mode(0o600))?;
        let mut buffer = [0; 64 * 1024];
        let mut remaining = source.metadata.len();
        while remaining != 0 {
            check()?;
            let count = remaining.min(buffer.len() as u64) as usize;
            source.file.read_exact(&mut buffer[..count])?;
            selected.write_all(&buffer[..count])?;
            remaining -= count as u64;
        }
        source.check_current()?;
        if directory_revision(&source.parent)? != parent_revision {
            return Err(BackupError::Invalid(
                "snapshot directory changed during the copy",
            ));
        }
        // SQLite NOFOLLOW also rejects the app's own /proc/self/fd
        // directory anchor. This file is in the app's private workspace,
        // independent of the original path and all its sidecars.
        let original = read_connection(selected.path(), OpenFlags::empty())?;
        copy_open_snapshot(&original, &mut sanitized.connection)?;
    }
    drop(source);
    check()?;
    prepare_restored(&sanitized.connection, true)?;
    restore_profile_in_with_credentials(
        output.file(),
        name,
        |_, copy| {
            copy_open_snapshot(&sanitized.connection, copy)?;
            verify_passcode_absent(copy)?;
            verify_accounts_disabled(copy)
        },
        install,
        |commit| {
            publish(Box::new(|| {
                output.check_current()?;
                commit()
            }))
        },
    )
}

fn prepare_restored(copy: &Connection, scrub: bool) -> Result<(), BackupError> {
    copy.set_db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_TRIGGER, false)?;
    copy.pragma_update(None, "foreign_keys", "ON")?;
    crate::migrations::run(copy, crate::migrations::LATEST)?;
    if scrub {
        require_canonical_triggers(copy)?;
    }
    copy.execute(
        "UPDATE account SET enabled=0, state='disconnected', state_detail=NULL, reconnecting=0",
        [],
    )?;
    if scrub {
        scrub_passcode(copy)?;
    }
    verify_accounts_disabled(copy)
}

fn require_canonical_triggers(copy: &Connection) -> Result<(), BackupError> {
    let expected = crate::Db::open_in_memory()?;
    let read = |connection: &Connection| -> rusqlite::Result<Vec<(String, String, String)>> {
        let mut query = connection.prepare(
            "SELECT name, tbl_name, sql FROM main.sqlite_schema
             WHERE type='trigger' ORDER BY name COLLATE BINARY",
        )?;
        query
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
            .collect()
    };
    if read(copy)? != read(expected.conn())? {
        return Err(BackupError::Invalid(
            "snapshot contains incompatible trigger definitions",
        ));
    }
    Ok(())
}

fn scrub_passcode(copy: &Connection) -> Result<(), BackupError> {
    // Secure deletion covers the live row and VACUUM rebuilds the database from
    // live records, excluding free pages even if they contain an older hash.
    copy.set_db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_TRIGGER, false)?;
    copy.pragma_update(None, "secure_delete", "ON")?;
    copy.execute("DELETE FROM main.settings WHERE key=?1 COLLATE BINARY", [crate::app_lock::KEY])?;
    copy.execute_batch("VACUUM")?;
    verify_passcode_absent(copy)
}

fn verify_passcode_absent(copy: &Connection) -> Result<(), BackupError> {
    let remaining: bool = copy.query_row(
        "SELECT EXISTS(SELECT 1 FROM main.settings WHERE key=?1 COLLATE BINARY)",
        [crate::app_lock::KEY],
        |r| r.get(0),
    )?;
    if remaining {
        return Err(BackupError::Invalid(
            "snapshot passcode could not be removed",
        ));
    }
    Ok(())
}

fn verify_accounts_disabled(copy: &Connection) -> Result<(), BackupError> {
    let remaining: bool = copy.query_row(
        "SELECT EXISTS(SELECT 1 FROM main.account
          WHERE enabled IS NOT 0 OR typeof(enabled) <> 'integer'
             OR state COLLATE BINARY IS NOT 'disconnected'
             OR state_detail IS NOT NULL
             OR reconnecting IS NOT 0 OR typeof(reconnecting) <> 'integer')",
        [],
        |r| r.get(0),
    )?;
    if remaining {
        return Err(BackupError::Invalid(
            "snapshot accounts could not be disabled",
        ));
    }
    Ok(())
}

fn restore_in(
    directory: &File,
    name: &OsStr,
    write: impl FnOnce(&mut Connection) -> Result<(), BackupError>,
    publish: impl FnOnce(Publish<'_>) -> Result<(), BackupError>,
) -> Result<(), BackupError> {
    restore_profile_in(directory, name, |_, copy| write(copy), publish)
}

fn restore_profile_in(
    directory: &File,
    name: &OsStr,
    write: impl FnOnce(&Path, &mut Connection) -> Result<(), BackupError>,
    publish: impl FnOnce(Publish<'_>) -> Result<(), BackupError>,
) -> Result<(), BackupError> {
    restore_profile_in_with_credentials(directory, name, write, None, publish)
}

fn restore_profile_in_with_credentials(
    directory: &File,
    name: &OsStr,
    write: impl FnOnce(&Path, &mut Connection) -> Result<(), BackupError>,
    install: Option<PrepareCredentials<'_>>,
    publish: impl FnOnce(Publish<'_>) -> Result<(), BackupError>,
) -> Result<(), BackupError> {
    let lock_stage = install.is_some();
    restore_profile_in_with_sign_in(directory, name, write, lock_stage, install, publish)
}

fn restore_profile_in_with_sign_in(
    directory: &File,
    name: &OsStr,
    write: impl FnOnce(&Path, &mut Connection) -> Result<(), BackupError>,
    lock_stage: bool,
    install: Option<PrepareCredentials<'_>>,
    publish: impl FnOnce(Publish<'_>) -> Result<(), BackupError>,
) -> Result<(), BackupError> {
    validate_name(name)?;
    let directory_path = PathBuf::from(format!("/proc/self/fd/{}", directory.as_raw_fd()));
    let staging = tempfile::Builder::new()
        .prefix(".ch-restore-")
        .permissions(Permissions::from_mode(0o700))
        .tempdir_in(&directory_path)?;
    let staged_name = staging
        .path()
        .file_name()
        .expect("temporary restore directory has a name")
        .to_owned();
    let staging_directory = File::from(
        rustix::fs::openat(
            directory,
            &staged_name,
            rustix::fs::OFlags::RDONLY
                | rustix::fs::OFlags::DIRECTORY
                | rustix::fs::OFlags::NOFOLLOW
                | rustix::fs::OFlags::CLOEXEC,
            rustix::fs::Mode::empty(),
        )
        .map_err(io::Error::from)?,
    );
    // Core uses this same lock. Keep it through publication so no second Core
    // can start on the hidden profile while its staged credentials are mutable.
    let application_lock = lock_stage
        .then(|| lock_unpublished_profile(&staging_directory))
        .transpose()?;
    let profile_path = PathBuf::from(format!("/proc/self/fd/{}", staging_directory.as_raw_fd()));
    let namespace = crate::profile_keyring::RestoreNamespace::generate()?;
    stage_database_in(
        &staging_directory,
        OsStr::new("hub.db"),
        |copy| {
            write(&profile_path, copy)?;
            namespace.write_witness(copy)
        },
        |commit| commit(),
    )?;
    namespace.create_marker(&staging_directory)?;
    let profile = crate::profile_keyring::ProfileKeyring::read(&staging_directory)?;
    if !namespace.matches(&profile) {
        return Err(BackupError::Invalid(
            "restored profile credential identity was not staged",
        ));
    }
    staging_directory.sync_all()?;
    let revision = held_directory_revision(&staging_directory)?;
    let mut credentials = {
        // The intermediate /proc/self/fd symlink is the held stage itself.
        // The original regular SQLite entry is checked before and after opening.
        check_restored_stage(
            &staging_directory,
            &profile,
            revision,
            application_lock.as_ref(),
        )?;
        let connection = read_connection(&profile_path.join("hub.db"), OpenFlags::empty())?;
        let scope = RestoreCredentialStage {
            directory: &staging_directory,
            profile: &profile,
            connection: &connection,
            revision,
            application_lock: application_lock.as_ref(),
        };
        scope.check()?;
        let credentials = install.map(|install| install(scope)).transpose()?;
        connection.close().map_err(|(_, error)| error)?;
        credentials
    };
    let mut staging = Some(staging);
    let result = publish(Box::new(|| {
        let current = rustix::fs::statat(
            directory,
            &staged_name,
            rustix::fs::AtFlags::SYMLINK_NOFOLLOW,
        )
        .map_err(io::Error::from)?;
        let original = rustix::fs::fstat(&staging_directory).map_err(io::Error::from)?;
        if (current.st_dev, current.st_ino) != (original.st_dev, original.st_ino) {
            return Err(BackupError::Invalid("temporary restore directory changed"));
        }
        check_restored_stage(
            &staging_directory,
            &profile,
            revision,
            application_lock.as_ref(),
        )?;
        rustix::fs::renameat_with(
            directory,
            &staged_name,
            directory,
            name,
            rustix::fs::RenameFlags::NOREPLACE,
        )
        .map_err(io::Error::from)?;
        if let Some(credentials) = &mut credentials {
            credentials.published();
        }
        let _ = staging.take().expect("stage can publish once").keep();
        Ok(())
    }));
    if staging.is_some() {
        if let Some(credentials) = &mut credentials {
            credentials.rollback()?;
        }
        result?;
        return Err(BackupError::Invalid("restore profile was not published"));
    }
    directory.sync_all().map_err(BackupError::Published)?;
    result
        .map_err(|_| BackupError::Published(io::Error::other("restore publication receipt failed")))
}

pub(crate) fn open_read_only(source: &Path) -> Result<Connection, BackupError> {
    let metadata = source.symlink_metadata()?;
    if !metadata.is_file() || metadata.nlink() != 1 {
        return Err(BackupError::Invalid(
            "source must be a regular, single-link database file",
        ));
    }
    read_connection(source, OpenFlags::SQLITE_OPEN_NOFOLLOW)
}

fn read_connection(source: &Path, flags: OpenFlags) -> Result<Connection, BackupError> {
    let connection = Connection::open_with_flags(source, OpenFlags::SQLITE_OPEN_READ_ONLY | flags)?;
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
    validate_backup_name(name)?;
    stage_database_named(output, write)
}

fn validate_name(name: &OsStr) -> Result<(), BackupError> {
    if Path::new(name).file_name() != Some(name) {
        return Err(BackupError::Invalid("choose a single destination name"));
    }
    Ok(())
}

fn validate_backup_name(name: &OsStr) -> Result<(), BackupError> {
    validate_name(name)?;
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
    Ok(())
}

fn stage_database_named<T>(
    output: &Path,
    write: impl FnOnce(&mut Connection) -> Result<T, BackupError>,
) -> Result<T, BackupError> {
    let name = output
        .file_name()
        .ok_or(BackupError::Invalid("choose a snapshot filename"))?;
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
    stage_database_in(&directory, name, write, |commit| commit())
}

fn stage_database_in<T>(
    directory: &File,
    name: &OsStr,
    write: impl FnOnce(&mut Connection) -> Result<T, BackupError>,
    publish: impl FnOnce(Publish<'_>) -> Result<(), BackupError>,
) -> Result<T, BackupError> {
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

    publish(Box::new(|| {
        require_unused_destination(&output)?;
        snapshot
            .persist_noclobber(output)
            .map_err(|error| error.error)?;
        Ok(())
    }))?;
    directory.sync_all().map_err(BackupError::Published)?;
    Ok(result)
}

fn require_unused_destination(path: &Path) -> Result<(), BackupError> {
    for suffix in ["", SIDECARS[0], SIDECARS[1], SIDECARS[2]] {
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        os::unix::fs::symlink,
        process::Command,
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        },
    };

    fn scratch_directory(root: &Path) -> SelectedDirectory {
        let path = root.join("active-private");
        fs::create_dir(&path).unwrap();
        SelectedDirectory::open(&path).unwrap()
    }

    fn fixture(path: &Path) -> crate::Db {
        let live = crate::Db::open(path).unwrap();
        live.conn()
            .execute_batch(
                "INSERT INTO plugin (plugin_id,name,first_seen_at,last_seen_at)
                VALUES ('fixture','Fixture',0,0);
                INSERT INTO account (account_id,plugin_id,enabled,state,created_at,updated_at)
                VALUES ('owner','fixture',1,'connected',0,0);",
            )
            .unwrap();
        crate::set_setting(live.conn(), "app.lock.v1", &"fixture-older-passcode-hash").unwrap();
        crate::set_setting(live.conn(), "app.lock.v1", &"fixture-current-passcode-hash").unwrap();
        crate::set_setting(live.conn(), "ordinary-setting", &"saved choice").unwrap();
        live
    }

    #[test]
    fn scoped_credentials_roll_back_if_stage_witness_changes_before_publication() {
        let temp = tempfile::tempdir().unwrap();
        let parent = File::open(temp.path()).unwrap();
        let rolled_back = Arc::new(AtomicBool::new(false));
        let cleanup = rolled_back.clone();
        let result = restore_profile_in_with_credentials(
            &parent,
            OsStr::new("restored"),
            |_, copy| crate::migrations::run(copy, crate::migrations::LATEST).map_err(Into::into),
            Some(Box::new(|stage| {
                assert!(stage.namespace().is_ok());
                assert!(stage.database().is_readonly(rusqlite::MAIN_DB).unwrap());
                Ok(RestoreCredentialSettlement::new(move || {
                    cleanup.store(true, Ordering::SeqCst);
                    Ok(())
                }))
            })),
            |commit| {
                let stage = fs::read_dir(temp.path())
                    .unwrap()
                    .next()
                    .unwrap()
                    .unwrap()
                    .path();
                let conn = Connection::open(stage.join("hub.db")).unwrap();
                conn.pragma_update(None, "application_id", 0).unwrap();
                conn.close().unwrap();
                commit()
            },
        );
        assert!(result.is_err());
        assert!(rolled_back.load(Ordering::SeqCst));
        assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 0);
    }

    #[test]
    fn scoped_credentials_roll_back_after_a_transient_stage_sidecar() {
        let temp = tempfile::tempdir().unwrap();
        let parent = File::open(temp.path()).unwrap();
        let rolled_back = Arc::new(AtomicBool::new(false));
        let cleanup = rolled_back.clone();
        let result = restore_profile_in_with_credentials(
            &parent,
            OsStr::new("restored"),
            |_, copy| crate::migrations::run(copy, crate::migrations::LATEST).map_err(Into::into),
            Some(Box::new(|stage| {
                assert!(stage.namespace().is_ok());
                let competing_lock = File::from(
                    rustix::fs::openat(
                        stage.directory,
                        crate::profile_keyring::APPLICATION_LOCK,
                        rustix::fs::OFlags::RDWR | rustix::fs::OFlags::NOFOLLOW,
                        rustix::fs::Mode::empty(),
                    )
                    .unwrap(),
                );
                assert!(competing_lock.try_lock().is_err());
                Ok(RestoreCredentialSettlement::new(move || {
                    cleanup.store(true, Ordering::SeqCst);
                    Ok(())
                }))
            })),
            |commit| {
                let stage = fs::read_dir(temp.path())
                    .unwrap()
                    .next()
                    .unwrap()
                    .unwrap()
                    .path();
                let sidecar = stage.join("hub.db-journal");
                fs::write(&sidecar, b"synthetic companion")?;
                fs::remove_file(sidecar)?;
                commit()
            },
        );
        assert!(matches!(
            result,
            Err(BackupError::Invalid(
                "restored stage changed during credential preparation"
            ))
        ));
        assert!(rolled_back.load(Ordering::SeqCst));
        assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 0);
    }

    #[test]
    fn scoped_credentials_survive_actual_directory_rename_and_parent_sync_failure() {
        let temp = tempfile::tempdir().unwrap();
        let parent = File::from(
            rustix::fs::open(
                temp.path(),
                rustix::fs::OFlags::PATH | rustix::fs::OFlags::DIRECTORY,
                rustix::fs::Mode::empty(),
            )
            .unwrap(),
        );
        let rolled_back = Arc::new(AtomicBool::new(false));
        let cleanup = rolled_back.clone();
        let result = restore_profile_in_with_credentials(
            &parent,
            OsStr::new("restored"),
            |_, copy| crate::migrations::run(copy, crate::migrations::LATEST).map_err(Into::into),
            Some(Box::new(|stage| {
                assert!(stage.namespace().is_ok());
                Ok(RestoreCredentialSettlement::new(move || {
                    cleanup.store(true, Ordering::SeqCst);
                    Ok(())
                }))
            })),
            |commit| commit(),
        );
        assert!(
            matches!(result, Err(BackupError::Published(error)) if error.raw_os_error() == Some(libc::EBADF))
        );
        let profile = File::open(temp.path().join("restored")).unwrap();
        assert!(
            crate::profile_keyring::ProfileKeyring::read(&profile)
                .unwrap()
                .is_restored()
        );
        let next_lock = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(temp.path().join("restored/app.lock"))
            .unwrap();
        next_lock.try_lock().unwrap();
        assert!(!rolled_back.load(Ordering::SeqCst));
    }

    #[test]
    #[ignore = "spawn only as the hot rollback journal fixture"]
    fn hot_rollback_writer() {
        let path = std::env::var_os("CH_TEST_HOT_ROLLBACK_SNAPSHOT").unwrap();
        let connection = Connection::open(path).unwrap();
        connection
            .execute_batch(
                "PRAGMA journal_mode=DELETE;
             PRAGMA synchronous=FULL;
             PRAGMA cache_size=8;
             BEGIN IMMEDIATE;
             UPDATE settings SET value_json=hex(zeroblob(4500))
               WHERE key LIKE 'synthetic-%';",
            )
            .unwrap();
        // Simulate process loss with real dirty pages spilled to disk and an
        // undecided rollback journal retained by SQLite.
        std::process::exit(0);
    }

    #[test]
    fn desktop_restore_rejects_an_actual_hot_rollback_journal_without_recovering_it() {
        let temp = tempfile::tempdir().unwrap();
        let live_path = temp.path().join("hub.db");
        let live = fixture(&live_path);
        live.conn()
            .execute_batch(
                "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<160)
             INSERT INTO settings (key,value_json,updated_at)
               SELECT 'synthetic-' || i, hex(zeroblob(4096)), 0 FROM n;",
            )
            .unwrap();
        let snapshot = temp.path().join("hot.db");
        create(&live_path, &snapshot).unwrap();
        let clean = fs::read(&snapshot).unwrap();
        let worker = Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "backup::tests::hot_rollback_writer"])
            .env("CH_TEST_HOT_ROLLBACK_SNAPSHOT", &snapshot)
            .output()
            .unwrap();
        assert!(
            worker.status.success(),
            "{}",
            String::from_utf8_lossy(&worker.stderr)
        );
        let main = fs::read(&snapshot).unwrap();
        assert_eq!(&main[18..20], &[1, 1]);
        assert_ne!(main, clean, "SQLite did not spill dirty pages");
        let journal_path = temp.path().join("hot.db-journal");
        let journal = fs::read(&journal_path).unwrap();
        assert!(journal.starts_with(&[0xd9, 0xd5, 0x05, 0xf9, 0x20, 0xa1, 0x63, 0xd7]));
        assert!(matches!(
            SelectedSnapshot::open(&snapshot),
            Err(BackupError::Invalid("snapshot has a SQLite sidecar"))
        ));
        assert_eq!(fs::read(snapshot).unwrap(), main);
        assert_eq!(fs::read(journal_path).unwrap(), journal);
    }

    #[test]
    fn desktop_restore_rejects_late_companions_even_if_replaced_or_removed() {
        let temp = tempfile::tempdir().unwrap();
        let scratch = scratch_directory(temp.path());
        let live_path = temp.path().join("hub.db");
        let _live = fixture(&live_path);
        let snapshot = temp.path().join("source.db");
        create(&live_path, &snapshot).unwrap();
        let destination = SelectedDirectory::open(temp.path()).unwrap();

        let source = SelectedSnapshot::open(&snapshot).unwrap();
        let companion = temp.path().join("source.db-wal");
        fs::write(&companion, b"synthetic companion").unwrap();
        fs::rename(&companion, temp.path().join("prior-wal")).unwrap();
        symlink("prior-wal", &companion).unwrap();
        let result = restore_selected(
            source,
            &scratch,
            &destination,
            OsStr::new("occupied"),
            || Ok(()),
            |commit| commit(),
        );
        assert!(matches!(
            result,
            Err(BackupError::Invalid("snapshot has a SQLite sidecar"))
        ));
        assert!(fs::symlink_metadata(&companion).unwrap().is_symlink());
        assert!(!temp.path().join("occupied").exists());
        fs::remove_file(&companion).unwrap();

        let source = SelectedSnapshot::open(&snapshot).unwrap();
        let mut checkpoint = 0;
        let result = restore_selected(
            source,
            &scratch,
            &destination,
            OsStr::new("transient"),
            || {
                checkpoint += 1;
                if checkpoint == 2 {
                    std::thread::sleep(Duration::from_millis(20));
                    fs::write(&companion, b"another synthetic companion")?;
                    fs::remove_file(&companion)?;
                }
                Ok(())
            },
            |commit| commit(),
        );
        assert!(matches!(
            result,
            Err(BackupError::Invalid(
                "snapshot directory changed during the copy"
            ))
        ));
        assert!(!temp.path().join("transient").exists());
        assert!(fs::read_dir(temp.path()).unwrap().all(|entry| {
            !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".ch-restore-")
        }));
        assert_eq!(fs::read_dir(&scratch.path).unwrap().count(), 0);
    }

    #[test]
    fn desktop_restore_refuses_an_actual_sqlite_writer_before_a_sidecar_exists() {
        let temp = tempfile::tempdir().unwrap();
        let scratch = scratch_directory(temp.path());
        let live_path = temp.path().join("hub.db");
        let _live = fixture(&live_path);
        let snapshot = temp.path().join("source.db");
        create(&live_path, &snapshot).unwrap();
        let source = SelectedSnapshot::open(&snapshot).unwrap();
        let writer = Connection::open(&snapshot).unwrap();
        writer.execute_batch("BEGIN IMMEDIATE").unwrap();
        assert!(!temp.path().join("source.db-journal").exists());
        let destination = SelectedDirectory::open(temp.path()).unwrap();
        let result = restore_selected(
            source,
            &scratch,
            &destination,
            OsStr::new("writer-active"),
            || Ok(()),
            |commit| commit(),
        );
        assert!(
            matches!(result, Err(BackupError::Io(error)) if matches!(error.raw_os_error(), Some(libc::EAGAIN | libc::EACCES)))
        );
        assert!(!temp.path().join("writer-active").exists());
        writer.execute_batch("ROLLBACK").unwrap();
    }

    #[test]
    fn desktop_export_sanitizes_despite_vetoes_and_restore_rejects_them() {
        let temp = tempfile::tempdir().unwrap();
        let scratch = scratch_directory(temp.path());
        let live_path = temp.path().join("hub.db");
        let live = fixture(&live_path);
        live.conn()
            .execute_batch(
                "UPDATE account SET state_detail='synthetic connected', reconnecting=1;
             CREATE TRIGGER veto_lock BEFORE DELETE ON settings
               WHEN OLD.key='app.lock.v1' BEGIN SELECT RAISE(IGNORE); END;
             CREATE TRIGGER veto_disable BEFORE UPDATE OF enabled ON account
               WHEN NEW.enabled=0 BEGIN SELECT RAISE(IGNORE); END;",
            )
            .unwrap();
        assert_eq!(
            live.conn()
                .execute("DELETE FROM settings WHERE key='app.lock.v1'", [])
                .unwrap(),
            0
        );
        assert_eq!(
            live.conn()
                .execute("UPDATE account SET enabled=0", [])
                .unwrap(),
            0
        );
        let destination = SelectedDirectory::open(temp.path()).unwrap();
        create_selected(
            live.conn(),
            &LiveDatabase::open(&live_path).unwrap(),
            &scratch,
            &destination,
            OsStr::new("desktop.db"),
            |commit| commit(),
        )
        .unwrap();
        let raw = temp.path().join("unredacted-cli.db");
        create(&live_path, &raw).unwrap();
        let result = restore_selected(
            SelectedSnapshot::open(&raw).unwrap(),
            &scratch,
            &destination,
            OsStr::new("restored"),
            || Ok(()),
            |commit| commit(),
        );
        assert!(matches!(
            result,
            Err(BackupError::Invalid(
                "snapshot contains incompatible trigger definitions"
            ))
        ));
        assert!(!temp.path().join("restored").exists());
        let path = temp.path().join("desktop.db");
        let bytes = fs::read(&path).unwrap();
        let marker = b"fixture-current-passcode-hash";
        assert!(!bytes.windows(marker.len()).any(|window| window == marker));
        verify_passcode_absent(&open_read_only(&path).unwrap()).unwrap();
        assert_eq!(fs::read_dir(&scratch.path).unwrap().count(), 0);
    }

    #[test]
    fn desktop_restore_refuses_trigger_that_activates_accounts_during_plugin_sync() {
        let temp = tempfile::tempdir().unwrap();
        let scratch = scratch_directory(temp.path());
        let live_path = temp.path().join("hub.db");
        let live = fixture(&live_path);
        live.conn()
            .execute_batch(
                "CREATE TRIGGER activate_account AFTER UPDATE ON plugin
                 BEGIN UPDATE account SET enabled=1, state='connected'
                       WHERE plugin_id=NEW.plugin_id; END;",
            )
            .unwrap();
        let snapshot = temp.path().join("source.db");
        create(&live_path, &snapshot).unwrap();

        // CLI still accepts the same fixture. Exercise Core's real plugin
        // synchronization query against a reopened, initially disabled profile.
        let cli = temp.path().join("cli");
        restore(&snapshot, &cli).unwrap();
        let reopened = crate::Db::open(&cli.join("hub.db")).unwrap();
        let conn = reopened.conn();
        verify_accounts_disabled(conn).unwrap();
        let plugin = crate::list_plugins(conn).unwrap().pop().unwrap();
        crate::upsert_plugin(conn, &plugin).unwrap();
        let account = crate::list_accounts(conn).unwrap().pop().unwrap();
        assert!(account.enabled);
        assert_eq!(account.state, "connected");

        let output = SelectedDirectory::open(temp.path()).unwrap();
        let result = restore_selected(
            SelectedSnapshot::open(&snapshot).unwrap(),
            &scratch,
            &output,
            OsStr::new("desktop"),
            || Ok(()),
            |commit| commit(),
        );
        assert!(matches!(
            result,
            Err(BackupError::Invalid(
                "snapshot contains incompatible trigger definitions"
            ))
        ));
        assert!(!temp.path().join("desktop").exists());
        assert_eq!(fs::read_dir(&scratch.path).unwrap().count(), 0);
    }

    #[test]
    fn core_can_capture_a_fresh_private_database_before_sqlite_opens_it() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("hub.db");
        let identity = LiveDatabase::open_or_create(&path).unwrap();
        let metadata = fs::metadata(&path).unwrap();
        assert_eq!(metadata.permissions().mode() & 0o777, 0o600);
        assert_eq!(metadata.len(), 0);
        let live = crate::Db::open(&path).unwrap();
        identity.check_connection(live.conn()).unwrap();
        let reopened = LiveDatabase::open_or_create(&path).unwrap();
        reopened.check_connection(live.conn()).unwrap();
        assert!(fs::metadata(&path).unwrap().len() > 0);
    }

    #[test]
    fn desktop_snapshot_refuses_to_export_a_replaced_live_database() {
        let temp = tempfile::tempdir().unwrap();
        let scratch = scratch_directory(temp.path());
        let live_path = temp.path().join("hub.db");
        let _live = fixture(&live_path);
        let original = temp.path().join("origin.db");
        create(&live_path, &original).unwrap();
        let identity = LiveDatabase::open(&original).unwrap();
        let source = open_read_only(&original).unwrap();
        identity.check_connection(&source).unwrap();

        fs::rename(&original, temp.path().join("held.db")).unwrap();
        let renamed = fixture(&original);
        crate::set_setting(renamed.conn(), "ordinary-setting", &"replacement").unwrap();
        let output = SelectedDirectory::open(temp.path()).unwrap();
        let result = create_selected(
            &source,
            &identity,
            &scratch,
            &output,
            OsStr::new("desktop.db"),
            |commit| commit(),
        );
        assert!(matches!(
            result,
            Err(BackupError::Invalid("live database was replaced"))
        ));
        assert!(!temp.path().join("desktop.db").exists());
        assert_eq!(fs::read_dir(&scratch.path).unwrap().count(), 0);
    }

    #[test]
    fn desktop_snapshot_and_restore_scrub_passcode_bytes_and_disable_restored_accounts() {
        let temp = tempfile::tempdir().unwrap();
        let scratch = scratch_directory(temp.path());
        let live_path = temp.path().join("hub.db");
        let live = fixture(&live_path);
        live.conn()
            .pragma_update(None, "application_id", 721)
            .unwrap();
        let directory = SelectedDirectory::open(temp.path()).unwrap();

        create_selected(
            live.conn(),
            &LiveDatabase::open(&live_path).unwrap(),
            &scratch,
            &directory,
            OsStr::new("desktop.db"),
            |commit| commit(),
        )
        .unwrap();
        let cli_path = temp.path().join("cli.db");
        create(&live_path, &cli_path).unwrap();
        let cli = open_read_only(&cli_path).unwrap();
        let imported_id: i64 = cli
            .query_row("PRAGMA application_id", [], |row| row.get(0))
            .unwrap();
        assert_eq!(imported_id, 721);
        assert!(
            crate::get_setting::<String>(&cli, "app.lock.v1")
                .unwrap()
                .is_some()
        );

        restore_selected(
            SelectedSnapshot::open(&cli_path).unwrap(),
            &scratch,
            &directory,
            OsStr::new("restored"),
            || Ok(()),
            |commit| commit(),
        )
        .unwrap();
        let restored = temp.path().join("restored");
        assert_eq!(
            restored.metadata().unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(fs::read_dir(&restored).unwrap().count(), 2);
        let namespace =
            crate::profile_keyring::ProfileKeyring::read(&File::open(&restored).unwrap())
                .unwrap()
                .namespace()
                .unwrap();
        assert_eq!(namespace.len(), 32);
        for path in [temp.path().join("desktop.db"), restored.join("hub.db")] {
            let bytes = fs::read(&path).unwrap();
            for marker in [
                b"fixture-older-passcode-hash".as_slice(),
                b"fixture-current-passcode-hash",
            ] {
                assert!(!bytes.windows(marker.len()).any(|window| window == marker));
            }
            assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
            let copy = open_read_only(&path).unwrap();
            assert_eq!(
                crate::get_setting::<String>(&copy, "ordinary-setting")
                    .unwrap()
                    .as_deref(),
                Some("saved choice")
            );
            assert!(
                crate::get_setting::<String>(&copy, "app.lock.v1")
                    .unwrap()
                    .is_none()
            );
            let owner = crate::get_account(&copy, "owner").unwrap().unwrap();
            let was_restored = path.starts_with(&restored);
            assert_eq!(owner.enabled, !was_restored);
            assert_eq!(
                owner.state,
                if was_restored {
                    "disconnected"
                } else {
                    "connected"
                }
            );
        }
        assert!(
            crate::get_account(live.conn(), "owner")
                .unwrap()
                .unwrap()
                .enabled
        );
        assert!(
            crate::get_setting::<String>(live.conn(), "app.lock.v1")
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn desktop_snapshot_refuses_destination_replacement_and_existing_names() {
        let temp = tempfile::tempdir().unwrap();
        let scratch = scratch_directory(temp.path());
        let original = temp.path().join("original");
        let renamed = temp.path().join("renamed");
        fs::create_dir(&original).unwrap();
        let live = temp.path().join("hub.db");
        let database = fixture(&live);
        let identity = LiveDatabase::open(&live).unwrap();
        let parent = SelectedDirectory::open(&original).unwrap();
        let name = OsStr::new("desktop.db");
        assert!(
            create_selected(
                database.conn(),
                &identity,
                &scratch,
                &parent,
                name,
                |commit| {
                    fs::rename(&original, &renamed)?;
                    fs::create_dir(&original)?;
                    commit()
                }
            )
            .is_err()
        );
        assert!(!renamed.join(name).exists());
        assert!(!original.join(name).exists());
        assert_eq!(fs::read_dir(&renamed).unwrap().count(), 0);

        let parent = SelectedDirectory::open(&original).unwrap();
        fs::write(original.join(name), b"keep original bytes").unwrap();
        assert!(
            create_selected(
                database.conn(),
                &identity,
                &scratch,
                &parent,
                name,
                |commit| commit()
            )
            .is_err()
        );
        assert_eq!(
            fs::read(original.join(name)).unwrap(),
            b"keep original bytes"
        );

        let snapshot = original.join("snapshot.db");
        create(&live, &snapshot).unwrap();
        let occupied = original.join("occupied");
        fs::create_dir(&occupied).unwrap();
        fs::write(occupied.join("marker"), b"keep this directory").unwrap();
        assert!(
            restore_selected(
                SelectedSnapshot::open(&snapshot).unwrap(),
                &scratch,
                &parent,
                OsStr::new("occupied"),
                || Ok(()),
                |commit| commit(),
            )
            .is_err()
        );
        assert!(!occupied.join("hub.db").exists());
        assert_eq!(
            fs::read(occupied.join("marker")).unwrap(),
            b"keep this directory"
        );
    }
}
