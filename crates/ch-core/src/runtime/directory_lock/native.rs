//! Original parent and kernel-lock descriptors. No managed-file authority.
use std::{ffi::CStr,fs::{File,OpenOptions},io,
    os::{fd::{AsRawFd,FromRawFd},unix::fs::{MetadataExt,OpenOptionsExt}},
    path::{Path,PathBuf}};
use ch_db::profile_keyring::APPLICATION_LOCK;

pub(super) struct Held { file:File,root:File,directory:PathBuf }

fn changed()->io::Error {io::Error::other("application data directory lock changed")}
fn directory(path:&Path)->io::Result<File> {
    // Preserve configured directory aliases. The actual held target, rather
    // than the spelling or symlink, is compared again before every use. Managed
    // namespace verification remains an independent, stricter boundary.
    OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY|libc::O_CLOEXEC|libc::O_NONBLOCK)
        .open(path)
}
fn at(root:&File,name:&CStr,flags:i32)->io::Result<File> {
    let mode:libc::mode_t=0o600;
    // SAFETY: root stays open and name is terminated; the new FD is owned once.
    let fd=unsafe {libc::openat(root.as_raw_fd(),name.as_ptr(),
        flags|libc::O_CLOEXEC|libc::O_NOFOLLOW|libc::O_NONBLOCK,mode)};
    if fd<0 {return Err(io::Error::last_os_error());}
    // SAFETY: successful openat returned a new descriptor, transferred once.
    Ok(unsafe {File::from_raw_fd(fd)})
}
fn regular(file:&File)->io::Result<std::fs::Metadata> {
    let meta=file.metadata()?;
    // SAFETY: geteuid has no memory preconditions.
    if !meta.is_file() || meta.nlink()!=1 || meta.uid()!=unsafe {libc::geteuid()} {return Err(changed());}
    Ok(meta)
}

impl Held {
    pub(super) fn acquire(path:&Path)->io::Result<Self> {
        let directory=std::path::absolute(path)?.components().collect::<PathBuf>();
        // Keep an actual root descriptor so a later same-spelling replacement
        // cannot renew this lock, even if its lock file is moved to the new root.
        let root=self::directory(&directory)?;
        let file=at(&root,APPLICATION_LOCK,libc::O_RDWR|libc::O_CREAT)?;
        regular(&file)?;
        file.try_lock().map_err(|_|io::Error::other("cannot lock the application data directory"))?;
        let held=Self {file,root,directory};held.check_current()?;Ok(held)
    }

    pub(super) fn profile_keyring(&self)->io::Result<ch_db::profile_keyring::ProfileKeyring> {
        self.check_current()?;
        let profile=ch_db::profile_keyring::ProfileKeyring::read(&self.root)?;
        self.check_current()?;
        Ok(profile)
    }

    pub(super) fn first_keyring_database(
        &self, profile:&ch_db::profile_keyring::ProfileKeyring,
    )->io::Result<Option<ch_db::profile_keyring::ProfileKeyring>> {
        self.check_current()?;
        let result=profile.first_open(&self.root)?;
        self.check_current()?;
        Ok(result)
    }

    pub(super) fn check_keyring_database(
        &self, profile:&ch_db::profile_keyring::ProfileKeyring, db:&rusqlite::Connection,
    )->io::Result<()> {
        let path=Path::new(db.path().ok_or_else(changed)?);
        if path.file_name().and_then(|name|name.to_str())!=Some(super::super::DB_FILE) {
            return Err(changed());
        }
        self.check_for(path.parent().ok_or_else(changed)?)?;
        profile.check_connection(&self.root, db)?;
        let mut moved=0_i32;
        // SAFETY: the live SQLite handle is only used synchronously on its
        // owning thread. HAS_MOVED expects a writable pointer to a C int.
        let result=unsafe {
            rusqlite::ffi::sqlite3_file_control(db.handle(),c"main".as_ptr(),
                rusqlite::ffi::SQLITE_FCNTL_HAS_MOVED,(&raw mut moved).cast())
        };
        if result!=rusqlite::ffi::SQLITE_OK || moved!=0 {return Err(changed());}
        self.check_current()
    }

    pub(super) fn check_for(&self,expected:&Path)->io::Result<()> {
        self.check_current()?;
        let expected=directory(expected)?;
        let actual=expected.metadata()?;let original=self.root.metadata()?;
        if (actual.dev(),actual.ino())!=(original.dev(),original.ino()) {return Err(changed());}
        self.check_current()
    }

    pub(super) fn check_current(&self)->io::Result<()> {
        let current=directory(&self.directory)?;
        let original=self.root.metadata()?;let named=current.metadata()?;
        if (original.dev(),original.ino())!=(named.dev(),named.ino()) {return Err(changed());}
        let lock=regular(&self.file)?;
        // Metadata-only, no symlink following and no device/FIFO byte reader.
        let named=at(&current,APPLICATION_LOCK,libc::O_PATH)?;
        let named=regular(&named)?;
        if (lock.dev(),lock.ino())!=(named.dev(),named.ino()) {return Err(changed());}
        Ok(())
    }
}
