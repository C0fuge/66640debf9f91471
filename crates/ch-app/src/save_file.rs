//! Native-selected destination publication; no renderer path or overwrite API.
//!
//! Copies the held cache descriptor to an unnamed inode, then publishes exactly
//! that inode once. The caller owns destination selection, job state, and the
//! final commit/cancel CAS. An OutcomeUnknown must never trigger replay or unlink.

use crate::cache_file::{CacheFile, CacheFileError};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SaveFileError {
    Cancelled,
    Conflict,
    SourceChanged,
    #[cfg(target_os = "linux")]
    DefaultUnavailable,
    TooLarge,
    Unavailable,
    Io,
    OutcomeUnknown,
}

type Result<T> = std::result::Result<T, SaveFileError>;

pub(crate) fn publish(
    source: &mut CacheFile,
    destination: &Path,
    limit: u64,
    cancelled: impl FnMut() -> bool,
    progress: impl FnMut(u64, u64),
    begin_commit: impl FnOnce() -> bool,
) -> Result<u64> {
    #[cfg(target_os = "linux")]
    { linux::publish_with_sync(source, destination, limit, cancelled, progress, begin_commit, |file, _| file.sync_all()) }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (source, destination, limit, cancelled, progress, begin_commit);
        Err(SaveFileError::Unavailable)
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn publish_bytes(
    bytes: &[u8],
    destination: &Path,
    cancelled: impl FnMut() -> bool,
    begin_commit: impl FnOnce() -> bool,
) -> Result<u64> {
    linux::publish_bytes(bytes, destination, cancelled, begin_commit)
}

#[cfg(target_os = "linux")]
pub(crate) use linux::{FolderSelection, HeldFolder};

#[cfg(target_os = "linux")]
pub(crate) fn publish_in_folder<Claim>(
    source: &mut CacheFile,
    folder: &FolderSelection,
    name: &str,
    private: &[std::path::PathBuf],
    cancelled: impl FnMut() -> bool,
    progress: impl FnMut(u64, u64),
    begin_commit: impl FnOnce() -> Result<Claim>,
) -> Result<u64> {
    linux::publish_in_folder(source, folder, name, private, cancelled, progress, begin_commit)
}

#[cfg(target_os = "linux")]
mod folder_mounts;

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::{
        ffi::{CStr, CString},
        fs::{File, Metadata},
        path::PathBuf,
        io::{self, Write},
        os::{fd::{AsRawFd, FromRawFd, RawFd}, unix::{ffi::OsStrExt, fs::MetadataExt}},
    };

    const MAX_COMPONENTS: usize = 64;

    struct Directory {
        file: File,
        name: Option<CString>,
        identity: (u64, u64),
    }
    struct Destination {
        directory: DestinationDirectory,
        name: CString,
    }

    enum DestinationDirectory {
        Native(Vec<Directory>),
        Default(HeldFolder),
    }

    fn stat_at(parent: RawFd, name: &CStr, flags: libc::c_int) -> io::Result<libc::stat> {
        let mut info = std::mem::MaybeUninit::<libc::stat>::uninit();
        // SAFETY: parent is held, name is NUL-terminated, output storage is valid.
        let result = unsafe { libc::fstatat(parent, name.as_ptr(), info.as_mut_ptr(), flags) };
        if result != 0 { return Err(io::Error::last_os_error()); }
        // SAFETY: successful fstatat initialized the full structure.
        Ok(unsafe { info.assume_init() })
    }

    #[allow(clippy::unnecessary_cast)] // libc dev_t/ino_t widths differ across Linux ABIs.
    fn identity(info: &libc::stat) -> (u64, u64) { (info.st_dev as u64, info.st_ino as u64) }
    fn kind(mode: libc::mode_t, expected: libc::mode_t) -> bool { mode & libc::S_IFMT == expected }

    fn open_at(parent: RawFd, name: &CStr, flags: libc::c_int, mode: libc::mode_t) -> io::Result<File> {
        // SAFETY: parent/name are valid; mode is supplied for O_TMPFILE and ignored otherwise.
        let fd = unsafe { libc::openat(parent, name.as_ptr(), flags, mode) };
        if fd < 0 { return Err(io::Error::last_os_error()); }
        // SAFETY: the newly returned fd is transferred exactly once.
        Ok(unsafe { File::from_raw_fd(fd) })
    }

    // On disk only. Renderers receive a separate basename-only projection.
    #[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    pub(crate) struct FolderSelection {
        path: String,
        identities: Vec<(u64, u64)>,
        created: (u64, u32),
    }

    fn path_parts(path: &Path) -> Result<Vec<&[u8]>> {
        let bytes = path.as_os_str().as_bytes();
        if !bytes.starts_with(b"/") || bytes.len() > 4096 { return Err(SaveFileError::Unavailable); }
        let parts: Vec<_> = bytes[1..].split(|byte| *byte == b'/').collect();
        if parts.len() > MAX_COMPONENTS || parts.iter().any(|part| !valid_component(part)) {
            return Err(SaveFileError::Unavailable);
        }
        Ok(parts)
    }

    fn valid_component(value: &[u8]) -> bool {
        !value.is_empty() && value.len() <= 255 && !matches!(value, b"." | b"..")
            && !value.contains(&0) && !value.contains(&b'/')
    }

    fn open_directories(parts: &[&[u8]]) -> Result<Vec<Directory>> {
        let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK;
        let file = open_at(libc::AT_FDCWD, c"/", flags, 0).map_err(|_| SaveFileError::Unavailable)?;
        let meta = file.metadata().map_err(|_| SaveFileError::Io)?;
        let mut directories = vec![Directory { file, name: None, identity: (meta.dev(), meta.ino()) }];
        for part in parts {
            let name = CString::new(*part).map_err(|_| SaveFileError::Unavailable)?;
            let parent = directories.last().ok_or(SaveFileError::Unavailable)?.file.as_raw_fd();
            let file = open_at(parent, &name, flags, 0).map_err(|_| SaveFileError::Unavailable)?;
            let meta = file.metadata().map_err(|_| SaveFileError::Io)?;
            directories.push(Directory { file, name: Some(name), identity: (meta.dev(), meta.ino()) });
        }
        validate_directories(&directories)?;
        Ok(directories)
    }

    fn validate_directories(directories: &[Directory]) -> Result<()> {
        for pair in directories.windows(2) {
            let stat = stat_at(pair[0].file.as_raw_fd(), pair[1].name.as_ref().ok_or(SaveFileError::Unavailable)?, libc::AT_SYMLINK_NOFOLLOW)
                .map_err(|_| SaveFileError::Unavailable)?;
            if !kind(stat.st_mode, libc::S_IFDIR) || identity(&stat) != pair[1].identity {
                return Err(SaveFileError::Unavailable);
            }
        }
        Ok(())
    }

    pub(crate) struct HeldFolder {
        selection: FolderSelection,
        directories: Vec<Directory>,
        mounts: Vec<u64>,
        private: Vec<PathBuf>,
    }

    impl FolderSelection {
        pub(crate) fn display_name(&self) -> &str {
            self.path.rsplit('/').next().unwrap_or("")
        }

        pub(crate) fn available(&self, private: &[PathBuf]) -> bool {
            self.reopen(private).is_ok()
        }

        fn reopen(&self, private: &[PathBuf]) -> Result<HeldFolder> {
            let folder = HeldFolder::capture(Path::new(&self.path), private)?;
            if &folder.selection != self {
                return Err(SaveFileError::DefaultUnavailable);
            }
            Ok(folder)
        }
    }

    impl HeldFolder {
        pub(crate) fn capture(path: &Path, private: &[PathBuf]) -> Result<Self> {
            let capture = || {
                let path = path.to_str().ok_or(SaveFileError::Unavailable)?.trim_end_matches('/');
                let directories = open_directories(&path_parts(Path::new(path))?)?;
                let mounts = directories.iter().map(|directory| {
                    let current = statx_directory(directory.file.as_raw_fd(), c"", libc::AT_EMPTY_PATH)?;
                    Ok(current.1)
                }).collect::<Result<_>>()?;
                let selection = FolderSelection {
                    path: path.into(),
                    identities: directories.iter().map(|directory| directory.identity).collect(),
                    created: creation_time(&directories)?,
                };
                let folder = Self { selection, directories, mounts, private: private.to_vec() };
                folder.validate()?;
                Ok(folder)
            };
            capture().map_err(|_: SaveFileError| SaveFileError::DefaultUnavailable)
        }

        pub(crate) fn selection(&self) -> &FolderSelection {
            &self.selection
        }

        pub(crate) fn identity(&self) -> Option<(u64, u64)> {
            self.directories.last().map(|directory| directory.identity)
        }

        pub(crate) fn validate(&self) -> Result<()> {
            let path = Path::new(&self.selection.path);
            let mut canonical_roots = Vec::new();
            for root in &self.private {
                let canonical = std::fs::canonicalize(root).unwrap_or_else(|_| root.clone());
                let private_identity = std::fs::metadata(&canonical).ok().map(|meta| (meta.dev(), meta.ino()));
                if path.starts_with(root) || path.starts_with(&canonical)
                    || self.directories.iter().any(|dir| Some(dir.identity) == private_identity) {
                    return Err(SaveFileError::Unavailable);
                }
                canonical_roots.push(canonical);
            }
            if !canonical_roots.is_empty() && folder_mounts::private_alias(path, &canonical_roots)? {
                return Err(SaveFileError::Unavailable);
            }
            check_writable(&self.directories)?;
            // Observe the live edges after checking their mount namespace and
            // private roots. The held FDs pin all original mount identities.
            self.validate_mounts()
        }

        fn validate_mounts(&self) -> Result<()> {
            let mut parent = libc::AT_FDCWD;
            for (directory, &mount) in self.directories.iter().zip(&self.mounts) {
                let name = directory.name.as_deref().unwrap_or(c"/");
                if statx_directory(parent, name, 0)? != (directory.identity, mount) {
                    return Err(SaveFileError::Unavailable);
                }
                parent = directory.file.as_raw_fd();
            }
            Ok(())
        }
    }

    #[allow(clippy::unnecessary_cast)] // Linux dev_t widths vary by ABI.
    fn statx_directory(parent: RawFd, name: &CStr, flags: libc::c_int) -> Result<((u64, u64), u64)> {
        let mut info = std::mem::MaybeUninit::<libc::statx>::uninit();
        let mask = libc::STATX_TYPE | libc::STATX_INO | libc::STATX_MNT_ID;
        // SAFETY: parent and name are valid, and info is writable.
        let result = unsafe {
            libc::statx(parent, name.as_ptr(), flags | libc::AT_SYMLINK_NOFOLLOW | libc::AT_NO_AUTOMOUNT,
                mask, info.as_mut_ptr())
        };
        if result != 0 { return Err(SaveFileError::Unavailable); }
        // SAFETY: a successful statx initialized info; check which fields exist.
        let info = unsafe { info.assume_init() };
        if info.stx_mask & mask != mask || !kind(info.stx_mode.into(), libc::S_IFDIR) {
            return Err(SaveFileError::Unavailable);
        }
        let device = libc::makedev(info.stx_dev_major, info.stx_dev_minor) as u64;
        Ok(((device, info.stx_ino), info.stx_mnt_id))
    }

    fn creation_time(directories: &[Directory]) -> Result<(u64, u32)> {
        // Unlike ctime, the birth time remains stable when new files are saved.
        // Persisted inode numbers alone can be reused between App sessions.
        let unavailable = |_| SaveFileError::DefaultUnavailable;
        let metadata = directories.last().ok_or(SaveFileError::DefaultUnavailable)?
            .file.metadata().map_err(unavailable)?;
        let birth = metadata.created().map_err(unavailable)?
            .duration_since(std::time::UNIX_EPOCH).map_err(|_| SaveFileError::DefaultUnavailable)?;
        Ok((birth.as_secs(), birth.subsec_nanos()))
    }

    fn check_writable(directories: &[Directory]) -> Result<()> {
        let parent = directories.last().ok_or(SaveFileError::Unavailable)?.file.as_raw_fd();
        // SAFETY: parent is held and the literal is NUL-terminated.
        if unsafe { libc::faccessat(parent, c".".as_ptr(), libc::W_OK | libc::X_OK, libc::AT_EACCESS) } != 0 {
            return Err(SaveFileError::Unavailable);
        }
        Ok(())
    }

    impl Destination {
        fn open(path: &Path) -> Result<Self> {
            let parts = path_parts(path)?;
            let (name, directories) = parts.split_last().ok_or(SaveFileError::Unavailable)?;
            let destination = Self {
                directory: DestinationDirectory::Native(open_directories(directories)?),
                name: CString::new(*name).map_err(|_| SaveFileError::Unavailable)?,
            };
            destination.require_absent()?;
            Ok(destination)
        }

        fn in_folder(folder: &FolderSelection, name: &str, private: &[PathBuf]) -> Result<Self> {
            if !valid_component(name.as_bytes()) { return Err(SaveFileError::Unavailable); }
            let destination = Self {
                directory: DestinationDirectory::Default(folder.reopen(private)?),
                name: CString::new(name).map_err(|_| SaveFileError::Unavailable)?,
            };
            destination.require_absent()?;
            Ok(destination)
        }

        fn is_default(&self) -> bool {
            matches!(self.directory, DestinationDirectory::Default(_))
        }

        fn parent(&self) -> Result<&File> {
            let directories = match &self.directory {
                DestinationDirectory::Native(directories) => directories,
                DestinationDirectory::Default(folder) => &folder.directories,
            };
            Ok(&directories.last().ok_or(SaveFileError::Unavailable)?.file)
        }

        fn validate(&self) -> Result<()> {
            match &self.directory {
                DestinationDirectory::Native(directories) => validate_directories(directories),
                DestinationDirectory::Default(folder) => folder.validate(),
            }
        }

        fn validate_before_claim(&self) -> Result<()> {
            self.validate().map_err(|error| {
                if self.is_default() { SaveFileError::DefaultUnavailable } else { error }
            })
        }

        fn require_absent(&self) -> Result<()> {
            match stat_at(self.parent()?.as_raw_fd(), &self.name, libc::AT_SYMLINK_NOFOLLOW) {
                Ok(_) => Err(SaveFileError::Conflict),
                Err(error) if error.raw_os_error() == Some(libc::ENOENT) => Ok(()),
                Err(_) if self.is_default() => Err(SaveFileError::DefaultUnavailable),
                Err(_) => Err(SaveFileError::Unavailable),
            }
        }
    }

    fn source_error(error: CacheFileError) -> SaveFileError {
        match error {
            CacheFileError::Cancelled => SaveFileError::Cancelled,
            CacheFileError::TooLarge => SaveFileError::TooLarge,
            CacheFileError::Unsupported => SaveFileError::Unavailable,
            CacheFileError::Io => SaveFileError::Io,
            CacheFileError::Missing => SaveFileError::SourceChanged,
            CacheFileError::Changed | CacheFileError::InvalidPath | CacheFileError::UnsafeFile => SaveFileError::SourceChanged,
        }
    }

    fn unsupported(error: &io::Error) -> bool {
        matches!(error.raw_os_error(), Some(libc::EOPNOTSUPP | libc::EINVAL | libc::ENOSYS | libc::EISDIR | libc::EXDEV | libc::ENOENT | libc::EPERM))
    }

    struct ProgressWriter<'a, P> {
        file: &'a mut File,
        progress: P,
        done: u64,
        total: u64,
    }
    impl<P: FnMut(u64, u64)> Write for ProgressWriter<'_, P> {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            let count = self.file.write(bytes)?;
            self.done += count as u64;
            (self.progress)(self.done, self.total);
            Ok(count)
        }
        fn flush(&mut self) -> io::Result<()> { self.file.flush() }
    }

    fn temp_metadata(file: &File, bytes: u64, links: u64) -> Result<Metadata> {
        let meta = file.metadata().map_err(|_| SaveFileError::Io)?;
        // SAFETY: geteuid has no memory/argument preconditions.
        let uid = unsafe { libc::geteuid() };
        if !meta.is_file() || meta.len() != bytes || meta.nlink() != links || meta.uid() != uid
            || meta.mode() & 0o777 != 0o600 {
            return Err(SaveFileError::Io);
        }
        Ok(meta)
    }

    struct Prepared {
        destination: Destination,
        temporary: File,
        initial: Metadata,
    }

    impl Prepared {
        fn open(path: &Path) -> Result<Self> {
            Self::with_destination(Destination::open(path)?)
        }

        fn with_destination(destination: Destination) -> Result<Self> {
            let temporary = open_at(destination.parent()?.as_raw_fd(), c".",
                libc::O_TMPFILE | libc::O_RDWR | libc::O_CLOEXEC, 0o600)
                .map_err(|error| {
                    let denied = matches!(error.raw_os_error(), Some(libc::EACCES | libc::EROFS));
                    if destination.is_default() && (denied || unsupported(&error)) { SaveFileError::DefaultUnavailable }
                    else if unsupported(&error) { SaveFileError::Unavailable } else { SaveFileError::Io }
                })?;
            let initial = temp_metadata(&temporary, 0, 0)?;
            Ok(Self { destination, temporary, initial })
        }
    }

    pub(super) fn publish_bytes(
        bytes: &[u8],
        path: &Path,
        mut cancelled: impl FnMut() -> bool,
        begin_commit: impl FnOnce() -> bool,
    ) -> Result<u64> {
        if cancelled() { return Err(SaveFileError::Cancelled); }
        let mut prepared = Prepared::open(path)?;
        for chunk in bytes.chunks(64 * 1024) {
            if cancelled() { return Err(SaveFileError::Cancelled); }
            prepared.temporary.write_all(chunk).map_err(|_| SaveFileError::Io)?;
        }
        prepared.publish(bytes.len() as u64, || Ok(()), cancelled, single_claim(begin_commit),
            |file, _| file.sync_all())
    }

    pub(super) fn publish_with_sync(
        source: &mut CacheFile,
        path: &Path,
        limit: u64,
        mut cancelled: impl FnMut() -> bool,
        progress: impl FnMut(u64, u64),
        begin_commit: impl FnOnce() -> bool,
        sync: impl Fn(&File, bool) -> io::Result<()>,
    ) -> Result<u64> {
        if cancelled() { return Err(SaveFileError::Cancelled); }
        publish_prepared(source, Prepared::open(path)?, limit, cancelled, progress, single_claim(begin_commit), sync)
    }

    pub(super) fn publish_in_folder<Claim>(
        source: &mut CacheFile, folder: &FolderSelection, name: &str, private: &[PathBuf],
        mut cancelled: impl FnMut() -> bool, progress: impl FnMut(u64, u64), begin_commit: impl FnOnce() -> Result<Claim>,
    ) -> Result<u64> {
        if cancelled() { return Err(SaveFileError::Cancelled); }
        let prepared = Prepared::with_destination(Destination::in_folder(folder, name, private)?)?;
        publish_prepared(source, prepared, crate::cache_file::MAX_CACHE_FILE_BYTES, cancelled, progress, begin_commit,
            |file, _| file.sync_all())
    }

    fn single_claim(begin_commit: impl FnOnce() -> bool) -> impl FnOnce() -> Result<()> {
        move || begin_commit().then_some(()).ok_or(SaveFileError::Cancelled)
    }

    fn publish_prepared<Claim>(
        source: &mut CacheFile, mut prepared: Prepared, limit: u64,
        mut cancelled: impl FnMut() -> bool, mut progress: impl FnMut(u64, u64),
        begin_commit: impl FnOnce() -> Result<Claim>, sync: impl Fn(&File, bool) -> io::Result<()>,
    ) -> Result<u64> {
        let total = source.metadata().byte_len;
        progress(0, total);
        let copied = source.copy_to(&mut ProgressWriter { file: &mut prepared.temporary, progress, done: 0, total }, limit, &mut cancelled)
            .map_err(source_error)?;
        if copied != total { return Err(SaveFileError::SourceChanged); }
        prepared.publish(copied, || source.check_unchanged().map_err(source_error), cancelled, begin_commit, sync)
    }

    impl Prepared {
        fn publish<Claim>(
            self,
            copied: u64,
            mut check_source: impl FnMut() -> Result<()>,
            mut cancelled: impl FnMut() -> bool,
            begin_commit: impl FnOnce() -> Result<Claim>,
            sync: impl Fn(&File, bool) -> io::Result<()>,
        ) -> Result<u64> {
            let Self { destination, temporary, initial } = self;
            sync(&temporary, false).map_err(|_| SaveFileError::Io)?;
            check_source()?;
            let before = temp_metadata(&temporary, copied, 0)?;
            if (initial.dev(), initial.ino()) != (before.dev(), before.ino()) { return Err(SaveFileError::Io); }
            destination.validate_before_claim()?;
            destination.require_absent()?;
            let proc_name = CString::new(format!("/proc/self/fd/{}", temporary.as_raw_fd())).map_err(|_| SaveFileError::Unavailable)?;
            let proc_info = stat_at(libc::AT_FDCWD, &proc_name, 0).map_err(|_| SaveFileError::Unavailable)?;
            if identity(&proc_info) != (before.dev(), before.ino()) { return Err(SaveFileError::Unavailable); }
            let parent = destination.parent()?;
            if cancelled() { return Err(SaveFileError::Cancelled); }
            let claim = begin_commit()?;
            // The claim excludes cancellation; final identity checks can still fail
            // safely before visibility. Do no further copying/syncing before link.
            check_source()?;
            destination.validate()?;
            // No cancellation check after the job's atomic commit claim. Link once;
            // O_TMPFILE plus a generated proc-fd path publishes exactly this inode.
            // SAFETY: both names are NUL-terminated; fd/name remain held through fsync.
            let linked = unsafe { libc::linkat(libc::AT_FDCWD, proc_name.as_ptr(), parent.as_raw_fd(), destination.name.as_ptr(), libc::AT_SYMLINK_FOLLOW) };
            if linked != 0 {
                // Capture errno while the caller still owns its claim.
                let error = io::Error::last_os_error();
                return Err(if error.raw_os_error() == Some(libc::EEXIST) { SaveFileError::Conflict }
                    else if unsupported(&error) { SaveFileError::Unavailable } else { SaveFileError::OutcomeUnknown });
            }
            drop(claim);
            // Every error after successful publication is ambiguous. Never unlink a
            // final pathname: it could already have been replaced by another actor.
            let mut finish = || -> Result<()> {
                destination.validate()?;
                let published = stat_at(parent.as_raw_fd(), &destination.name, libc::AT_SYMLINK_NOFOLLOW).map_err(|_| SaveFileError::Io)?;
                let after = temp_metadata(&temporary, copied, 1)?;
                if identity(&published) != (before.dev(), before.ino())
                    || (after.dev(), after.ino(), after.mtime(), after.mtime_nsec()) != (before.dev(), before.ino(), before.mtime(), before.mtime_nsec()) {
                    return Err(SaveFileError::Io);
                }
                sync(parent, true).map_err(|_| SaveFileError::Io)?;
                destination.validate()?;
                check_source()?;
                Ok(())
            };
            finish().map_err(|_| SaveFileError::OutcomeUnknown)?;
            Ok(copied)
        }
    }

    #[cfg(test)]
    #[test]
    fn held_default_checks_mount_identity_even_when_the_ordinary_inode_guard_matches() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().canonicalize().unwrap();
        let mut held = HeldFolder::capture(&path, &[]).unwrap();
        let expected = held.mounts.last_mut().unwrap();
        *expected ^= 1;
        assert!(validate_directories(&held.directories).is_ok());
        assert_eq!(held.validate(), Err(SaveFileError::Unavailable));
    }

}

#[cfg(all(test, target_os = "linux"))]
#[path = "../tests/support/save_file_tests.rs"]
mod tests;
