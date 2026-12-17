//! Private session snapshots for the bundled account formats.
//!
//! The caller resolves the bundled plugin and the original account in the
//! trusted profile inventory. Restoring to a different account is unsupported.

use std::{
    ffi::OsStr,
    fs::{self, File, Permissions},
    io::{self, BufReader, Read},
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, PermissionsExt},
    },
    path::{Path, PathBuf},
};

use rustix::{
    fs::{AtFlags, FileType, Mode, OFlags, RenameFlags, ResolveFlags, StatxFlags},
    io::Errno,
};
use serde::Deserialize;
use sha2::{Digest, Sha256};

use super::{BackupError, SelectedDirectory, directory_revision, identity};

mod telegram;
#[cfg(test)]
mod tests;

const STATE: &str = "state";
const ACCOUNTS: &str = "accounts";
const FILE_MODE: Mode = Mode::RUSR.union(Mode::WUSR);
const DIRECTORY_MODE: Mode = FILE_MODE.union(Mode::XUSR);
const DIRECTORY_FLAGS: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

/// One supported bundled session format.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SessionKind {
    /// The bundled Telethon SQLite session.
    Telegram,
    /// The bundled MAX identity and session pair.
    Max,
}

/// Exact file members of a session snapshot.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SessionFile {
    /// Telegram's standalone session database.
    Telegram,
    /// MAX's original account and device identity.
    MaxIdentity,
    /// MAX's authenticated device session.
    MaxSession,
}

impl SessionFile {
    /// Resolve only exact, case-sensitive basenames from an archive manifest.
    pub fn from_basename(name: &str) -> Option<Self> {
        match name {
            "telegram.session" => Some(Self::Telegram),
            "identity.json" => Some(Self::MaxIdentity),
            "session.json" => Some(Self::MaxSession),
            _ => None,
        }
    }

    /// Exact basename under the account's `state` directory.
    pub const fn basename(self) -> &'static str {
        match self {
            Self::Telegram => "telegram.session",
            Self::MaxIdentity => "identity.json",
            Self::MaxSession => "session.json",
        }
    }

    /// Maximum size of this member in bytes.
    pub const fn max_bytes(self) -> u64 {
        match self {
            Self::Telegram => 256 * 1024 * 1024,
            Self::MaxIdentity | Self::MaxSession => 64 * 1024 * 1024,
        }
    }
}

/// An original account and its format, supplied by the trusted caller.
#[derive(Clone, PartialEq, Eq)]
pub struct SessionAccount {
    kind: SessionKind,
    id: String,
}

impl SessionAccount {
    /// Bind an exact path-safe original ID to its previously verified bundled kind.
    pub fn new(kind: SessionKind, id: &str) -> Result<Self, BackupError> {
        if id.is_empty()
            || id.len() > 255
            || matches!(id, "." | "..")
            || id.contains(['/', '\\', '\0'])
        {
            return Err(BackupError::Invalid("invalid original session account"));
        }
        Ok(Self {
            kind,
            id: id.into(),
        })
    }

    /// The original account ID, which must also identify this archive member group.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Exactly the required members of this account's session.
    pub fn files(&self) -> &'static [SessionFile] {
        match self.kind {
            SessionKind::Telegram => &[SessionFile::Telegram],
            SessionKind::Max => &[SessionFile::MaxIdentity, SessionFile::MaxSession],
        }
    }
}

/// A checked session snapshot in a private, automatically cleaned workspace.
pub struct CapturedSession {
    account: SessionAccount,
    workspace: Workspace,
}

impl CapturedSession {
    /// The original account bound to these files.
    pub fn account(&self) -> &SessionAccount {
        &self.account
    }

    /// Read one exact snapshot member while the private workspace remains held.
    pub fn open(&self, member: SessionFile) -> Result<File, BackupError> {
        if !self.account.files().contains(&member) {
            return Err(BackupError::Invalid("unexpected session member"));
        }
        self.workspace.open(member).map(|file| file.file)
    }
}

/// Capture exact bundled session files from a held profile.
///
/// Pass the actual profile and an app-controlled scratch directory. The caller
/// retains the original profile/account authority across capture and archive
/// publication. A missing session returns `None`; incomplete or changing
/// authenticated state is refused.
pub fn capture(
    account: &SessionAccount,
    profile: &SelectedDirectory,
    scratch: &SelectedDirectory,
) -> Result<Option<CapturedSession>, BackupError> {
    let Some(source) = StateSource::open(profile, account)? else {
        return Ok(None);
    };
    if scratch.is_within(&source.directory)? {
        return Err(BackupError::Invalid("session scratch overlaps the source"));
    }
    let workspace = Workspace::new(scratch)?;
    let present = match account.kind {
        SessionKind::Telegram => telegram::capture(&source, &workspace)?,
        SessionKind::Max => capture_max(account, &source, &workspace)?,
    };
    Ok(present.then(|| CapturedSession {
        account: account.clone(),
        workspace,
    }))
}

/// Restore the exact archive member group for an original account.
///
/// The caller binds the member group to the original account and passes a fresh,
/// unpublished private profile. Every file is checked before a mode-0700 state
/// directory is installed atomically. An existing state path is left intact.
pub fn restore<R: Read>(
    account: &SessionAccount,
    staged_profile: &SelectedDirectory,
    files: impl IntoIterator<Item = (SessionFile, R)>,
) -> Result<(), BackupError> {
    check_directory(staged_profile.file(), true)?;
    let workspace = Workspace::new(staged_profile)?;
    let mut seen = std::collections::BTreeSet::new();
    for (member, reader) in files {
        if !account.files().contains(&member) || !seen.insert(member) {
            return Err(BackupError::Invalid(
                "unexpected or repeated session member",
            ));
        }
        workspace.write(member, reader)?;
    }
    if seen.len() != account.files().len() {
        return Err(BackupError::Invalid(
            "session archive is missing a required member",
        ));
    }
    match account.kind {
        SessionKind::Telegram => telegram::validate_restored(&workspace)?,
        SessionKind::Max => validate_max(account, &workspace)?,
    }
    workspace.publish(staged_profile, account)
}

fn capture_max(
    account: &SessionAccount,
    source: &StateSource,
    workspace: &Workspace,
) -> Result<bool, BackupError> {
    let identity = source.open_member(SessionFile::MaxIdentity)?;
    let session = source.open_member(SessionFile::MaxSession)?;
    source.check_current()?;
    let Some(session) = session else {
        // The bundled plugin creates an identity before authentication.
        return Ok(false);
    };
    let identity = identity.ok_or(BackupError::Invalid("MAX session has no original identity"))?;
    workspace.write(SessionFile::MaxIdentity, &identity.file)?;
    workspace.write(SessionFile::MaxSession, &session.file)?;
    validate_max(account, workspace)?;
    identity.check_current()?;
    session.check_current()?;
    source.check_current()?;
    Ok(true)
}

fn validate_max(account: &SessionAccount, workspace: &Workspace) -> Result<(), BackupError> {
    #[derive(Deserialize)]
    struct Identity {
        version: u64,
        owner: String,
        device_id: String,
        mt_instance_id: String,
    }
    #[derive(Deserialize)]
    struct Session {
        token: String,
        device_id: String,
        #[serde(rename = "phone")]
        _phone: String,
    }

    let identity = workspace.open(SessionFile::MaxIdentity)?;
    let session = workspace.open(SessionFile::MaxSession)?;
    let identity_data: Identity = serde_json::from_reader(BufReader::new(&identity.file))
        .map_err(|_| BackupError::Invalid("invalid MAX identity file"))?;
    let session_data: Session = serde_json::from_reader(BufReader::new(&session.file))
        .map_err(|_| BackupError::Invalid("invalid MAX session file"))?;
    let owner = format!("{:x}", Sha256::digest(account.id.as_bytes()));
    if identity_data.version != 1
        || identity_data.owner != owner
        || identity_data.device_id.is_empty()
        || identity_data.mt_instance_id.is_empty()
        || session_data.token.is_empty()
        || session_data.device_id != identity_data.device_id
    {
        return Err(BackupError::Invalid(
            "MAX original account or device identity differs",
        ));
    }
    identity.check_current()?;
    session.check_current()
}

struct Workspace {
    // Drop the temporary path while its /proc/self/fd anchor is still held.
    temp: tempfile::TempDir,
    directory: File,
    parent: File,
}

impl Workspace {
    fn new(parent: &SelectedDirectory) -> Result<Self, BackupError> {
        parent.check_current()?;
        check_directory(parent.file(), false)?;
        let parent = parent.file().try_clone()?;
        let anchor = PathBuf::from(format!("/proc/self/fd/{}", parent.as_raw_fd()));
        let temp = tempfile::Builder::new()
            .prefix(".ch-session-")
            .permissions(Permissions::from_mode(0o700))
            .tempdir_in(anchor)?;
        let directory = open_directory(&parent, temp.path().file_name().expect("workspace name"))?;
        check_directory(&directory, true)?;
        Ok(Self {
            temp,
            directory,
            parent,
        })
    }

    fn open(&self, member: SessionFile) -> Result<HeldFile<'_>, BackupError> {
        self.check_current()?;
        HeldFile::open(&self.directory, member.basename(), member.max_bytes())?
            .ok_or(BackupError::Invalid("required session member is absent"))
    }

    fn write(&self, member: SessionFile, reader: impl Read) -> Result<(), BackupError> {
        self.check_current()?;
        let flags =
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let mut file = File::from(
            rustix::fs::openat(&self.directory, member.basename(), flags, FILE_MODE)
                .map_err(io::Error::from)?,
        );
        file.set_permissions(Permissions::from_mode(0o600))?;
        let written = io::copy(&mut reader.take(member.max_bytes() + 1), &mut file)?;
        if written == 0 || written > member.max_bytes() {
            return Err(BackupError::Invalid("invalid session member size"));
        }
        file.sync_all()?;
        Ok(())
    }

    fn check_current(&self) -> Result<(), BackupError> {
        check_named_directory(&self.parent, self.name(), &self.directory)
    }

    fn name(&self) -> &OsStr {
        self.temp.path().file_name().expect("workspace name")
    }

    fn publish(
        self,
        profile: &SelectedDirectory,
        account: &SessionAccount,
    ) -> Result<(), BackupError> {
        let accounts = make_directory(profile.file(), OsStr::new(ACCOUNTS))?;
        let owner = make_directory(&accounts, OsStr::new(account.id()))?;
        self.directory.sync_all()?;
        profile.check_current()?;
        check_named_directory(profile.file(), OsStr::new(ACCOUNTS), &accounts)?;
        check_named_directory(&accounts, OsStr::new(account.id()), &owner)?;
        self.check_current()?;
        rustix::fs::renameat_with(
            &self.parent,
            self.name(),
            &owner,
            STATE,
            RenameFlags::NOREPLACE,
        )
        .map_err(io::Error::from)?;
        let _ = self.temp.keep();
        owner.sync_all().map_err(BackupError::Published)?;
        accounts.sync_all().map_err(BackupError::Published)?;
        profile.file().sync_all().map_err(BackupError::Published)?;
        Ok(())
    }
}

struct StateSource {
    directory: SelectedDirectory,
    revision: ((i64, i64), (i64, i64)),
}

impl StateSource {
    fn open(
        profile: &SelectedDirectory,
        account: &SessionAccount,
    ) -> Result<Option<Self>, BackupError> {
        profile.check_current()?;
        check_directory(profile.file(), false)?;
        if profile.directories.len() > 61 {
            return Err(BackupError::Invalid("session directory path is too deep"));
        }
        let mut directories = profile
            .directories
            .iter()
            .map(File::try_clone)
            .collect::<io::Result<Vec<_>>>()?;
        // Start at the original profile FD so even an already-mounted accounts
        // tree cannot supply a different account with the same original ID.
        for component in [ACCOUNTS, account.id(), STATE] {
            let parent = directories.last().expect("profile directory is held");
            match open_directory(parent, OsStr::new(component)) {
                Ok(directory) => directories.push(directory),
                Err(BackupError::Io(error)) if error.kind() == io::ErrorKind::NotFound => {
                    profile.check_current()?;
                    return Ok(None);
                }
                Err(error) => return Err(error),
            }
        }
        let directory = SelectedDirectory {
            path: profile.path.join(ACCOUNTS).join(account.id()).join(STATE),
            directories,
        };
        let revision = directory_revision(&directory)?;
        let source = Self {
            directory,
            revision,
        };
        source.check_current()?;
        Ok(Some(source))
    }

    fn open_member(&self, member: SessionFile) -> Result<Option<HeldFile<'_>>, BackupError> {
        HeldFile::open(self.directory.file(), member.basename(), member.max_bytes())
    }

    fn check_current(&self) -> Result<(), BackupError> {
        self.directory.check_current()?;
        let (_, [profile, accounts, owner, state]) = self
            .directory
            .directories
            .split_last_chunk::<4>()
            .ok_or(BackupError::Invalid("invalid original session directory"))?;
        let owner_name = self
            .directory
            .path
            .parent()
            .and_then(Path::file_name)
            .ok_or(BackupError::Invalid("invalid original session owner"))?;
        check_directory(profile, false)?;
        check_directory(accounts, false)?;
        check_directory(owner, false)?;
        check_directory(state, true)?;
        check_child_mount(profile, OsStr::new(ACCOUNTS), accounts)?;
        check_child_mount(accounts, owner_name, owner)?;
        check_child_mount(owner, OsStr::new(STATE), state)?;
        if directory_revision(&self.directory)? != self.revision {
            return Err(BackupError::Invalid("original session directory changed"));
        }
        Ok(())
    }
}

fn check_directory(directory: &File, private: bool) -> Result<(), BackupError> {
    let info = directory.metadata()?;
    let mask = if private { 0o077 } else { 0o022 };
    if !info.is_dir()
        || info.uid() != rustix::process::geteuid().as_raw()
        || info.mode() & mask != 0
    {
        return Err(BackupError::Invalid(
            "session directory is not private to this owner",
        ));
    }
    Ok(())
}

fn open_directory(parent: &File, name: &OsStr) -> Result<File, BackupError> {
    Ok(rustix::fs::openat2(
        parent,
        name,
        DIRECTORY_FLAGS,
        Mode::empty(),
        ResolveFlags::NO_XDEV | ResolveFlags::NO_SYMLINKS | ResolveFlags::BENEATH,
    )
    .map_err(io::Error::from)?
    .into())
}

fn make_directory(parent: &File, name: &OsStr) -> Result<File, BackupError> {
    match rustix::fs::mkdirat(parent, name, DIRECTORY_MODE) {
        Ok(()) | Err(Errno::EXIST) => {}
        Err(error) => return Err(io::Error::from(error).into()),
    }
    let directory = open_directory(parent, name)?;
    check_directory(&directory, true)?;
    Ok(directory)
}

fn check_named_directory(parent: &File, name: &OsStr, directory: &File) -> Result<(), BackupError> {
    let current =
        rustix::fs::statat(parent, name, AtFlags::SYMLINK_NOFOLLOW).map_err(io::Error::from)?;
    if FileType::from_raw_mode(current.st_mode) != FileType::Directory
        || (current.st_dev, current.st_ino) != identity(directory)?
    {
        return Err(BackupError::Invalid("session directory was replaced"));
    }
    check_directory(directory, true)?;
    check_child_mount(parent, name, directory)
}

fn check_child_mount(parent: &File, name: &OsStr, held: &File) -> Result<(), BackupError> {
    let root = mount_id(parent, OsStr::new(""), AtFlags::EMPTY_PATH)?;
    if mount_id(held, OsStr::new(""), AtFlags::EMPTY_PATH)? != root
        || mount_id(parent, name, AtFlags::SYMLINK_NOFOLLOW)? != root
    {
        return Err(BackupError::Invalid(
            "session member crosses an account mount",
        ));
    }
    Ok(())
}

fn mount_id(parent: &File, name: &OsStr, flags: AtFlags) -> Result<u64, BackupError> {
    let stat = rustix::fs::statx(
        parent,
        name,
        flags | AtFlags::NO_AUTOMOUNT,
        StatxFlags::MNT_ID,
    )
    .map_err(io::Error::from)?;
    if stat.stx_mask & StatxFlags::MNT_ID.bits() == 0 {
        return Err(BackupError::Invalid("cannot verify original session mount"));
    }
    Ok(stat.stx_mnt_id)
}

struct HeldFile<'a> {
    directory: &'a File,
    name: &'static str,
    file: File,
    original: fs::Metadata,
}

impl<'a> HeldFile<'a> {
    fn open(
        directory: &'a File,
        name: &'static str,
        max: u64,
    ) -> Result<Option<Self>, BackupError> {
        Self::open_with_access(directory, name, max, OFlags::RDONLY)
    }

    fn open_with_access(
        directory: &'a File,
        name: &'static str,
        max: u64,
        access: OFlags,
    ) -> Result<Option<Self>, BackupError> {
        let flags = access | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
        let observed = match rustix::fs::statat(directory, name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(observed) if FileType::from_raw_mode(observed.st_mode) == FileType::RegularFile => {
                observed
            }
            Ok(_) => return Err(BackupError::Invalid("session member is not a regular file")),
            Err(Errno::NOENT) => return Ok(None),
            Err(error) => return Err(io::Error::from(error).into()),
        };
        let file = File::from(
            rustix::fs::openat(directory, name, flags, Mode::empty()).map_err(io::Error::from)?,
        );
        let original = file.metadata()?;
        if (observed.st_dev, observed.st_ino) != (original.dev(), original.ino())
            || !original.is_file()
            || original.uid() != rustix::process::geteuid().as_raw()
            || original.nlink() != 1
            || original.mode() & 0o077 != 0
            || original.len() > max
        {
            return Err(BackupError::Invalid("unsafe original session member"));
        }
        let held = Self {
            directory,
            name,
            file,
            original,
        };
        held.check_current()?;
        Ok(Some(held))
    }

    fn check_identity(&self) -> Result<fs::Metadata, BackupError> {
        let named = rustix::fs::statat(self.directory, self.name, AtFlags::SYMLINK_NOFOLLOW)
            .map_err(io::Error::from)?;
        let current = self.file.metadata()?;
        if FileType::from_raw_mode(named.st_mode) != FileType::RegularFile
            || (named.st_dev, named.st_ino) != (current.dev(), current.ino())
            || current.mode() != self.original.mode()
            || current.uid() != self.original.uid()
            || current.nlink() != 1
        {
            return Err(BackupError::Invalid("session member was replaced"));
        }
        check_child_mount(self.directory, OsStr::new(self.name), &self.file)?;
        Ok(current)
    }

    fn check_current(&self) -> Result<(), BackupError> {
        let current = self.check_identity()?;
        let original = &self.original;
        if current.len() != original.len()
            || (current.mtime(), current.mtime_nsec()) != (original.mtime(), original.mtime_nsec())
            || (current.ctime(), current.ctime_nsec()) != (original.ctime(), original.ctime_nsec())
        {
            return Err(BackupError::Invalid("original session member changed"));
        }
        Ok(())
    }
}

fn absent(directory: &File, name: &str) -> Result<bool, BackupError> {
    match rustix::fs::statat(directory, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(_) => Ok(false),
        Err(Errno::NOENT) => Ok(true),
        Err(error) => Err(io::Error::from(error).into()),
    }
}
