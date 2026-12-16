//! Internal held-descriptor boundary for account-cache reads.
//!
//! The caller must derive `cache_root` from the host's account configuration and
//! `candidate` from validated core state, never renderer-supplied paths. This
//! module neither chooses a destination nor publishes a copied file. On any copy
//! error the caller must discard its temporary destination before publication.
//! This checks inode/path stability, not messenger content authenticity. Blocking
//! filesystem/write syscalls are not preempted; cancellation is checked between
//! bounded chunks. Production registration belongs to the later save integration.

use std::{fmt, io::Write, path::Path};

/// Local safety budget, independent of any platform's advertised attachment limit.
pub(crate) const MAX_CACHE_FILE_BYTES: u64 = 2 * 1024 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CacheFileError {
    #[allow(dead_code)] // Reserved for the non-Unix implementation.
    Unsupported,
    InvalidPath,
    UnsafeFile,
    Changed,
    TooLarge,
    Cancelled,
    Io,
    #[cfg(target_os = "linux")]
    Missing,
}

impl fmt::Display for CacheFileError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            Self::Unsupported => "Cache-file access is unsupported on this platform.",
            Self::InvalidPath => "The cache-file location is invalid.",
            Self::UnsafeFile => "The cache-file location is unsafe.",
            Self::Changed => "The cache file changed or is no longer available.",
            Self::TooLarge => "The cache file exceeds the copy limit.",
            Self::Cancelled => "The cache-file copy was cancelled.",
            Self::Io => "The cache file could not be copied.",
            #[cfg(target_os = "linux")]
            Self::Missing => "The cache file is no longer available.",
        })
    }
}
impl std::error::Error for CacheFileError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CacheMetadata {
    pub byte_len: u64,
}

#[cfg(unix)]
mod platform {
    use super::*;
    use std::{
        ffi::{CStr, CString, OsStr},
        fs::{File, Metadata},
        io::{Read, Seek, SeekFrom},
        os::{fd::{AsRawFd, FromRawFd, RawFd}, unix::{ffi::OsStrExt, fs::{FileExt, MetadataExt}}},
    };

    const MAX_COMPONENTS: usize = 64;
    const CHUNK: usize = 64 * 1024;
    type Result<T> = std::result::Result<T, CacheFileError>;

    #[derive(Clone, Copy, PartialEq, Eq)]
    #[cfg_attr(target_os = "linux", derive(serde::Serialize, serde::Deserialize))]
    pub(crate) struct Fingerprint {
        dev: u64, ino: u64, size: u64, mode: u32, uid: u32, nlink: u64,
        mtime: (i64, i64), ctime: (i64, i64),
    }
    impl Fingerprint {
        fn of(meta: &Metadata) -> Self {
            Self { dev: meta.dev(), ino: meta.ino(), size: meta.size(), mode: meta.mode(),
                uid: meta.uid(), nlink: meta.nlink(), mtime: (meta.mtime(), meta.mtime_nsec()),
                ctime: (meta.ctime(), meta.ctime_nsec()) }
        }
    }

    #[cfg(target_os = "linux")]
    impl Fingerprint {
        pub(crate) fn same_after_rename(self, current: Self) -> bool {
            Self { ctime: current.ctime, ..self } == current
        }
    }

    struct Directory {
        file: File,
        // Name relative to the preceding held directory; None denotes "/".
        name: Option<CString>,
        identity: (u64, u64),
    }

    pub(crate) struct CacheFile {
        file: File,
        directories: Vec<Directory>,
        name: CString,
        fingerprint: Fingerprint,
    }

    fn components(path: &Path) -> Result<Vec<&OsStr>> {
        let bytes = path.as_os_str().as_bytes();
        if !bytes.starts_with(b"/") { return Err(CacheFileError::InvalidPath); }
        let parts: Vec<_> = bytes[1..].split(|byte| *byte == b'/').collect();
        if parts.is_empty() || parts.len() > MAX_COMPONENTS
            || parts.iter().any(|p| p.is_empty() || *p == b"." || *p == b".." || p.contains(&0)) {
            return Err(CacheFileError::InvalidPath);
        }
        Ok(parts.into_iter().map(OsStr::from_bytes).collect())
    }

    fn name(value: &OsStr) -> Result<CString> {
        CString::new(value.as_bytes()).map_err(|_| CacheFileError::InvalidPath)
    }

    fn open_at(parent: RawFd, name: &CStr, flags: libc::c_int) -> Result<File> {
        // SAFETY: name is NUL-terminated, and parent remains a held descriptor
        // for the call (or the explicit AT_FDCWD used for the absolute "/").
        let fd = unsafe { libc::openat(parent, name.as_ptr(), flags) };
        if fd < 0 { return Err(CacheFileError::UnsafeFile); }
        // SAFETY: openat returned a new descriptor, transferred exactly once.
        Ok(unsafe { File::from_raw_fd(fd) })
    }

    #[cfg(target_os = "linux")]
    fn open_owned_at(parent: RawFd, name: &CStr, flags: libc::c_int) -> Result<File> {
        // SAFETY: reserved fields are zero and the descriptor/name live through the call.
        let mut how: libc::open_how = unsafe { std::mem::zeroed() };
        how.flags = flags as u64;
        how.resolve = libc::RESOLVE_NO_XDEV | libc::RESOLVE_NO_SYMLINKS | libc::RESOLVE_BENEATH;
        let fd = unsafe {
            libc::syscall(libc::SYS_openat2, parent, name.as_ptr(), &how, std::mem::size_of_val(&how))
        };
        if fd < 0 {
            return Err(if std::io::Error::last_os_error().kind() == std::io::ErrorKind::NotFound {
                CacheFileError::Missing
            } else {
                CacheFileError::UnsafeFile
            });
        }
        // SAFETY: a successful call returned a new descriptor.
        Ok(unsafe { File::from_raw_fd(fd as RawFd) })
    }

    fn open_directory_chain(parts: &[&OsStr], secure_from: usize) -> Result<Vec<Directory>> {
        let flags = libc::O_RDONLY | libc::O_CLOEXEC | libc::O_DIRECTORY
            | libc::O_NOFOLLOW | libc::O_NONBLOCK;
        let file = open_at(libc::AT_FDCWD, c"/", flags)?;
        let meta = file.metadata().map_err(|_| CacheFileError::Io)?;
        let mut directories = vec![Directory { file, name: None, identity: (meta.dev(), meta.ino()) }];
        for (index, component) in parts.iter().enumerate() {
            let part = name(component)?;
            let parent = directories.last().ok_or(CacheFileError::InvalidPath)?.file.as_raw_fd();
            #[cfg(target_os = "linux")]
            let file = if index >= secure_from {
                open_owned_at(parent, &part, flags)?
            } else {
                open_at(parent, &part, flags)?
            };
            #[cfg(not(target_os = "linux"))]
            let file = {
                let _ = (index, secure_from);
                open_at(parent, &part, flags)?
            };
            let meta = file.metadata().map_err(|_| CacheFileError::Io)?;
            directories.push(Directory { file, name: Some(part), identity: (meta.dev(), meta.ino()) });
        }
        Ok(directories)
    }

    fn validate_directories(directories: &[Directory]) -> Result<()> {
        for pair in directories.windows(2) {
            let info = stat_at(pair[0].file.as_raw_fd(), pair[1].name.as_ref().ok_or(CacheFileError::InvalidPath)?)?;
            if !is_kind(info.st_mode, libc::S_IFDIR) || identity(&info) != pair[1].identity {
                return Err(CacheFileError::Changed);
            }
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    pub(crate) struct OwnedCacheDirectory(Vec<Directory>);

    #[cfg(target_os = "linux")]
    struct DirectoryStream {
        pointer: std::ptr::NonNull<libc::DIR>,
        finished: bool,
    }

    #[cfg(target_os = "linux")]
    impl Iterator for DirectoryStream {
        type Item = Result<std::ffi::OsString>;

        fn next(&mut self) -> Option<Self::Item> {
            if self.finished {
                return None;
            }
            // SAFETY: the iterator owns the stream. Copy the name before
            // the next call invalidates it. A null result with no errno is EOF.
            unsafe {
                *libc::__errno_location() = 0;
                let entry = libc::readdir(self.pointer.as_ptr());
                if entry.is_null() {
                    self.finished = true;
                    return (*libc::__errno_location() != 0).then_some(Err(CacheFileError::Io));
                }
                let basename = CStr::from_ptr((*entry).d_name.as_ptr());
                Some(Ok(OsStr::from_bytes(basename.to_bytes()).to_owned()))
            }
        }
    }

    #[cfg(target_os = "linux")]
    impl Drop for DirectoryStream {
        fn drop(&mut self) {
            // SAFETY: fdopendir gave the stream sole ownership of its duplicate FD.
            unsafe {
                libc::closedir(self.pointer.as_ptr());
            }
        }
    }

    #[cfg(target_os = "linux")]
    impl OwnedCacheDirectory {
        pub(crate) fn open(data: &Path, root: &Path) -> Result<Self> {
            let data = components(data)?;
            let selected = components(root)?;
            if selected.len() <= data.len() || !selected.starts_with(&data) {
                return Err(CacheFileError::InvalidPath);
            }
            let directory = Self(open_directory_chain(&selected, data.len())?);
            directory.check_current()?;
            Ok(directory)
        }

        pub(crate) fn check_current(&self) -> Result<()> {
            validate_directories(&self.0)
        }

        pub(crate) fn private_entries(
            &self,
        ) -> Result<impl Iterator<Item = Result<std::ffi::OsString>>> {
            self.check_private()?;
            let directory = self.0.last().ok_or(CacheFileError::InvalidPath)?;
            // SAFETY: the original directory FD remains held by self.
            let fd = unsafe { libc::fcntl(directory.file.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 0) };
            if fd < 0 {
                return Err(CacheFileError::Io);
            }
            // SAFETY: fd is a valid, owned duplicate. The stream takes it only on success.
            let Some(stream) = std::ptr::NonNull::new(unsafe { libc::fdopendir(fd) }) else {
                // SAFETY: fdopendir failed, so fd is still owned here.
                unsafe {
                    libc::close(fd);
                }
                return Err(CacheFileError::Io);
            };
            Ok(DirectoryStream {
                pointer: stream,
                finished: false,
            })
        }

        pub(crate) fn check_private(&self) -> Result<()> {
            self.check_current()?;
            let directory = self.0.last().ok_or(CacheFileError::InvalidPath)?;
            let meta = directory.file.metadata().map_err(|_| CacheFileError::Io)?;
            // SAFETY: geteuid has no arguments or memory preconditions.
            if meta.uid() != unsafe { libc::geteuid() } || meta.mode() & 0o7777 != 0o700 {
                return Err(CacheFileError::UnsafeFile);
            }
            Ok(())
        }

        pub(crate) fn private_file_usage(&self, basename: &OsStr) -> Result<((u64, u64), u64)> {
            let bytes = basename.as_bytes();
            if bytes.is_empty() || bytes.contains(&b'/') || matches!(bytes, b"." | b"..") {
                return Err(CacheFileError::InvalidPath);
            }
            let basename = name(basename)?;
            let directory = self.0.last().ok_or(CacheFileError::InvalidPath)?;
            let parent = directory.file.as_raw_fd();
            let file = open_owned_at(
                parent,
                &basename,
                libc::O_PATH | libc::O_CLOEXEC | libc::O_NOFOLLOW,
            )?;
            let meta = file.metadata().map_err(|_| CacheFileError::Io)?;
            let current = stat_at(parent, &basename)?;
            // SAFETY: geteuid has no arguments or memory preconditions.
            if !meta.is_file()
                || meta.nlink() != 1
                || meta.uid() != unsafe { libc::geteuid() }
                || meta.mode() & 0o7777 != 0o600
                || meta.len() > MAX_CACHE_FILE_BYTES
                || identity(&current) != (meta.dev(), meta.ino())
                || current.st_size as u64 != meta.len()
                || current.st_nlink != 1
                || current.st_mode != meta.mode()
                || current.st_uid != meta.uid()
            {
                return Err(CacheFileError::UnsafeFile);
            }
            Ok(((meta.dev(), meta.ino()), meta.len()))
        }
    }

    fn stat_at(parent: RawFd, name: &CStr) -> Result<libc::stat> {
        let mut info = std::mem::MaybeUninit::<libc::stat>::uninit();
        // SAFETY: parent/name are valid for the call; info is writable storage.
        let result = unsafe { libc::fstatat(parent, name.as_ptr(), info.as_mut_ptr(), libc::AT_SYMLINK_NOFOLLOW) };
        if result != 0 { return Err(CacheFileError::Changed); }
        // SAFETY: a successful fstatat initialized the complete stat structure.
        Ok(unsafe { info.assume_init() })
    }

    #[allow(clippy::unnecessary_cast)] // libc dev_t/ino_t widths differ across Unix ABIs.
    fn identity(info: &libc::stat) -> (u64, u64) {
        (info.st_dev as u64, info.st_ino as u64)
    }

    fn is_kind(mode: libc::mode_t, kind: libc::mode_t) -> bool {
        mode & libc::S_IFMT == kind
    }

    // A held, private directory isolates unlink from the original producer
    // basename. Bundled writers cooperate by using their own names; directory
    // permissions do not isolate this quarantine from arbitrary same-UID code.
    #[cfg(target_os = "linux")]
    pub(crate) struct CacheQuarantine {
        owned: OwnedCacheDirectory,
        path: std::path::PathBuf,
        original: CString,
        token: CString,
    }

    #[cfg(target_os = "linux")]
    impl CacheQuarantine {
        pub(crate) fn open(data: &Path, original: &Path, token: &str, create: bool) -> Result<Self> {
            const NAME: &CStr = c".ch-cache-eviction";
            if token.len() != 32 || !token.bytes().all(|byte|
                byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            {
                return Err(CacheFileError::InvalidPath);
            }
            let parent = original.parent().ok_or(CacheFileError::InvalidPath)?;
            let producer = OwnedCacheDirectory::open(data, parent)?;
            let producer_fd = producer.0.last().ok_or(CacheFileError::InvalidPath)?;
            if create {
                // SAFETY: the held producer descriptor and fixed single-component name are live.
                if unsafe { libc::mkdirat(producer_fd.file.as_raw_fd(), NAME.as_ptr(), 0o700) } < 0
                    && std::io::Error::last_os_error().kind() != std::io::ErrorKind::AlreadyExists
                {
                    return Err(CacheFileError::Io);
                }
            }
            let directory = parent.join(OsStr::from_bytes(NAME.to_bytes()));
            let owned = OwnedCacheDirectory::open(data, &directory)?;
            let [actual_parent, quarantine] = &owned.0[owned.0.len() - 2..] else {
                return Err(CacheFileError::InvalidPath);
            };
            let metadata = quarantine.file.metadata().map_err(|_| CacheFileError::Io)?;
            // SAFETY: geteuid has no arguments or memory preconditions.
            if actual_parent.identity != producer_fd.identity || metadata.uid() != unsafe { libc::geteuid() }
                || metadata.mode() & 0o777 != 0o700
            {
                return Err(CacheFileError::UnsafeFile);
            }
            Ok(Self {
                owned, path: directory.join(token),
                original: name(original.file_name().ok_or(CacheFileError::InvalidPath)?)?,
                token: CString::new(token).map_err(|_| CacheFileError::InvalidPath)?,
            })
        }

        fn parents(&self) -> (&Directory, &Directory) {
            let folders = &self.owned.0;
            (&folders[folders.len() - 2], &folders[folders.len() - 1])
        }

        pub(crate) fn identity(&self) -> [(u64, u64); 2] {
            let (parent, quarantine) = self.parents();
            [parent.identity, quarantine.identity]
        }

        pub(crate) fn file(&self, data: &Path) -> Result<CacheFile> {
            self.owned.check_current()?;
            let file = CacheFile::open_managed(data, &self.path)?;
            if file.directories.last().is_none_or(|directory| directory.identity != self.parents().1.identity) {
                return Err(CacheFileError::Changed);
            }
            Ok(file)
        }

        pub(crate) fn stage(&self, data: &Path, source: &CacheFile) -> Result<CacheFile> {
            self.owned.check_current()?;
            source.check_unchanged()?;
            let (parent, quarantine) = self.parents();
            if source.name != self.original
                || source.directories.last().is_none_or(|directory| directory.identity != parent.identity)
            {
                return Err(CacheFileError::Changed);
            }
            rename_without_replacing(parent, &self.original, quarantine, &self.token)?;
            match self.file(data) {
                Ok(moved) if source.fingerprint.same_after_rename(moved.fingerprint) => {
                    self.sync()?;
                    Ok(moved)
                }
                _ => {
                    // A replacement may have won the name race. Return it only
                    // when its original basename is vacant, and never unlink it.
                    let _ = self.restore();
                    Err(CacheFileError::Changed)
                }
            }
        }

        pub(crate) fn restore(&self) -> Result<()> {
            self.owned.check_current()?;
            let (parent, quarantine) = self.parents();
            rename_without_replacing(quarantine, &self.token, parent, &self.original)?;
            self.sync()
        }

        pub(crate) fn remove(&self, file: &CacheFile, expected: Fingerprint) -> Result<()> {
            self.owned.check_current()?;
            if !expected.same_after_rename(file.fingerprint) || file.name != self.token
                || file.directories.last().is_none_or(|directory| directory.identity != self.parents().1.identity)
            {
                return Err(CacheFileError::Changed);
            }
            file.unlink_current()?;
            self.sync()
        }

        pub(crate) fn sync(&self) -> Result<()> {
            let (parent, quarantine) = self.parents();
            quarantine.file.sync_all().and_then(|()| parent.file.sync_all()).map_err(|_| CacheFileError::Io)
        }
    }

    #[cfg(target_os = "linux")]
    fn rename_without_replacing(from: &Directory, old: &CStr, to: &Directory, new: &CStr) -> Result<()> {
        // SAFETY: both directory descriptors and NUL-terminated basenames are held.
        let result = unsafe {
            libc::syscall(libc::SYS_renameat2, from.file.as_raw_fd(), old.as_ptr(),
                to.file.as_raw_fd(), new.as_ptr(), libc::RENAME_NOREPLACE)
        };
        if result == 0 { Ok(()) } else { Err(CacheFileError::Changed) }
    }

    impl CacheFile {
        pub(crate) fn open(cache_root: &Path, candidate: &Path) -> Result<Self> {
            let root = components(cache_root)?;
            let selected = components(candidate)?;
            if selected.len() <= root.len() || !selected.starts_with(&root) {
                return Err(CacheFileError::InvalidPath);
            }
            Self::open_parts(&selected, usize::MAX)
        }

        #[cfg(target_os = "linux")]
        pub(crate) fn open_managed(data: &Path, candidate: &Path) -> Result<Self> {
            let data = components(data)?;
            let selected = components(candidate)?;
            if selected.len() <= data.len() || !selected.starts_with(&data) {
                return Err(CacheFileError::InvalidPath);
            }
            Self::open_parts(&selected, data.len())
        }

        fn open_parts(selected: &[&OsStr], secure_from: usize) -> Result<Self> {
            let directories = open_directory_chain(&selected[..selected.len() - 1], secure_from)?;
            let basename = name(selected.last().ok_or(CacheFileError::InvalidPath)?)?;
            let parent = directories.last().ok_or(CacheFileError::InvalidPath)?.file.as_raw_fd();
            // Preflight avoids deliberately opening known devices/FIFOs. The
            // final open is still nonblocking and fstat-validated against races.
            let before = stat_at(parent, &basename).map_err(|error| {
                #[cfg(target_os = "linux")]
                if secure_from != usize::MAX
                    && std::io::Error::last_os_error().kind() == std::io::ErrorKind::NotFound
                {
                    return CacheFileError::Missing;
                }
                error
            })?;
            // SAFETY: geteuid has no arguments or memory preconditions.
            let uid = unsafe { libc::geteuid() };
            if !is_kind(before.st_mode, libc::S_IFREG) || before.st_nlink != 1 || before.st_uid != uid {
                return Err(CacheFileError::UnsafeFile);
            }
            let flags = libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK;
            #[cfg(target_os = "linux")]
            let file = if secure_from != usize::MAX {
                open_owned_at(parent, &basename, flags)?
            } else {
                open_at(parent, &basename, flags)?
            };
            #[cfg(not(target_os = "linux"))]
            let file = open_at(parent, &basename, flags)?;
            let meta = file.metadata().map_err(|_| CacheFileError::Io)?;
            if !meta.is_file() || meta.nlink() != 1 || meta.uid() != uid {
                return Err(CacheFileError::UnsafeFile);
            }
            if identity(&before) != (meta.dev(), meta.ino()) {
                return Err(CacheFileError::Changed);
            }
            if meta.len() > MAX_CACHE_FILE_BYTES { return Err(CacheFileError::TooLarge); }
            let result = Self { file, directories, name: basename, fingerprint: Fingerprint::of(&meta) };
            result.validate()?;
            Ok(result)
        }

        pub(crate) fn metadata(&self) -> CacheMetadata {
            CacheMetadata { byte_len: self.fingerprint.size }
        }

        #[cfg(target_os = "linux")]
        pub(crate) fn cache_stamp(&self) -> (Fingerprint, (i64, i64)) {
            (self.fingerprint, self.fingerprint.mtime)
        }

        #[cfg(target_os = "linux")]
        pub(crate) fn lock_shared(&self) -> Result<()> {
            self.lock(libc::LOCK_SH)
        }

        #[cfg(target_os = "linux")]
        pub(crate) fn lock_exclusive(&self) -> Result<()> {
            self.lock(libc::LOCK_EX)
        }

        #[cfg(target_os = "linux")]
        fn lock(&self, mode: libc::c_int) -> Result<()> {
            // SAFETY: the open file description remains held by self.
            if unsafe { libc::flock(self.file.as_raw_fd(), mode | libc::LOCK_NB) } != 0 {
                return Err(CacheFileError::Cancelled);
            }
            self.validate()
        }

        #[cfg(target_os = "linux")]
        fn unlink_current(&self) -> Result<()> {
            self.validate()?;
            let parent = self.directories.last().ok_or(CacheFileError::InvalidPath)?.file.as_raw_fd();
            // SAFETY: the original directory and basename are held, and unlinkat
            // with no flags never traverses the final entry or removes directories.
            if unsafe { libc::unlinkat(parent, self.name.as_ptr(), 0) } != 0 {
                return Err(CacheFileError::Io);
            }
            Ok(())
        }

        /// Recheck the held descriptor and original anchored pathname before a
        /// separate publication step; no source bytes are reopened by pathname.
        pub(crate) fn check_unchanged(&self) -> Result<()> { self.validate() }

        fn validate_file(&self) -> Result<()> {
            let meta = self.file.metadata().map_err(|_| CacheFileError::Io)?;
            if Fingerprint::of(&meta) != self.fingerprint || !meta.is_file() || meta.nlink() != 1 {
                return Err(CacheFileError::Changed);
            }
            Ok(())
        }

        fn validate(&self) -> Result<()> {
            self.validate_file()?;
            // Held ancestor descriptors prevent redirection; identity checks also
            // reject a root/component which has since been renamed or replaced.
            validate_directories(&self.directories)?;
            let parent = self.directories.last().ok_or(CacheFileError::InvalidPath)?.file.as_raw_fd();
            let info = stat_at(parent, &self.name)?;
            if !is_kind(info.st_mode, libc::S_IFREG)
                || identity(&info) != (self.fingerprint.dev, self.fingerprint.ino) {
                return Err(CacheFileError::Changed);
            }
            Ok(())
        }

        /// Read one exact, bounded range from this descriptor without changing
        /// its seek position. False control checks cancel before returning bytes.
        pub(crate) fn read_range(&self, offset: u64, length: u32, mut check: impl FnMut() -> bool) -> Result<Vec<u8>> {
            let end = offset.checked_add(u64::from(length)).ok_or(CacheFileError::TooLarge)?;
            if end > self.fingerprint.size || u64::from(length) > MAX_CACHE_FILE_BYTES {
                return Err(CacheFileError::TooLarge);
            }
            if !check() { return Err(CacheFileError::Cancelled); }
            self.validate()?;
            let mut result = vec![0; length as usize];
            let mut done = 0;
            while done < result.len() {
                if !check() { return Err(CacheFileError::Cancelled); }
                self.validate_file()?;
                let count = (result.len() - done).min(CHUNK);
                let count = self.file.read_at(&mut result[done..done + count], offset + done as u64)
                    .map_err(|_| CacheFileError::Io)?;
                if count == 0 { return Err(CacheFileError::Changed); }
                done += count;
                self.validate_file()?;
            }
            self.validate()?;
            if !check() { return Err(CacheFileError::Cancelled); }
            Ok(result)
        }

        /// Copy exactly the opened file's bytes, bounded by both caps. A caller
        /// must discard the destination on any error; this method never publishes.
        pub(crate) fn copy_to<W: Write>(
            &mut self, destination: &mut W, limit: u64, mut cancelled: impl FnMut() -> bool,
        ) -> Result<u64> {
            if self.fingerprint.size > limit { return Err(CacheFileError::TooLarge); }
            if cancelled() { return Err(CacheFileError::Cancelled); }
            self.validate()?;
            self.file.seek(SeekFrom::Start(0)).map_err(|_| CacheFileError::Io)?;
            let mut buffer = [0_u8; CHUNK];
            let mut copied = 0;
            while copied < self.fingerprint.size {
                if cancelled() { return Err(CacheFileError::Cancelled); }
                self.validate_file()?;
                let count = (self.fingerprint.size - copied).min(CHUNK as u64) as usize;
                let count = self.file.read(&mut buffer[..count]).map_err(|_| CacheFileError::Io)?;
                if count == 0 { return Err(CacheFileError::Changed); }
                destination.write_all(&buffer[..count]).map_err(|_| CacheFileError::Io)?;
                copied += count as u64;
                self.validate_file()?;
            }
            if cancelled() { return Err(CacheFileError::Cancelled); }
            let mut extra = [0_u8; 1];
            if self.file.read(&mut extra).map_err(|_| CacheFileError::Io)? != 0 {
                return Err(CacheFileError::Changed);
            }
            self.validate()?;
            Ok(copied)
        }
    }
}

#[cfg(not(unix))]
mod platform {
    use super::*;
    pub(crate) struct CacheFile;
    impl CacheFile {
        pub(crate) fn open(_: &Path, _: &Path) -> Result<Self, CacheFileError> { Err(CacheFileError::Unsupported) }
        pub(crate) fn metadata(&self) -> CacheMetadata { CacheMetadata { byte_len: 0 } }
        pub(crate) fn check_unchanged(&self) -> Result<(), CacheFileError> { Err(CacheFileError::Unsupported) }
        pub(crate) fn read_range(&self, _: u64, _: u32, _: impl FnMut() -> bool) -> Result<Vec<u8>, CacheFileError> { Err(CacheFileError::Unsupported) }
        pub(crate) fn copy_to<W: Write>(&mut self, _: &mut W, _: u64, _: impl FnMut() -> bool) -> Result<u64, CacheFileError> {
            Err(CacheFileError::Unsupported)
        }
    }
}

pub(crate) use platform::CacheFile;
#[cfg(target_os = "linux")]
pub(crate) use platform::{CacheQuarantine, Fingerprint, OwnedCacheDirectory};
