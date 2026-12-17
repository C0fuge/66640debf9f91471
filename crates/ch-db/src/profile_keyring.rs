//! Native identity for the credential namespace of a freshly restored profile.

use rusqlite::{Connection, OptionalExtension, config::DbConfig};
use rustix::fs::{self, Mode, OFlags};
use std::{
    ffi::CStr,
    fs::{File, Metadata, Permissions},
    io::{self, Write},
    os::{
        fd::AsRawFd,
        unix::fs::{FileExt, MetadataExt, PermissionsExt},
    },
};

pub(crate) const DATABASE: &CStr = c"hub.db";
/// The application kernel lock shared by startup and credential restore.
pub const APPLICATION_LOCK: &CStr = c"app.lock";
const MARKER: &CStr = c".profile-keyring";
const MAGIC: &[u8; 8] = b"CHKR\0\0\0\x01";
const NONCE_BYTES: usize = 16;
const SETTING: &str = "local.profile-keyring.v1";
const IDENTITY_BYTES: usize = 72;
const MARKER_BYTES: usize = MAGIC.len() + NONCE_BYTES + IDENTITY_BYTES;
const HEADER_BYTES: usize = 100;
const APPLICATION_ID: usize = 68;
// The reserved big-endian SQLite application_id tag for a required marker.
const WITNESS: u32 = u32::from_be_bytes(*b"CHKR");

fn invalid() -> io::Error {
    io::Error::other("application profile credential identity is missing or invalid")
}

fn identity(metadata: &Metadata) -> (u64, u64) {
    (metadata.dev(), metadata.ino())
}

fn marker_bytes(
    root: &File,
    file: &File,
    database: &File,
    nonce: [u8; NONCE_BYTES],
) -> io::Result<[u8; MARKER_BYTES]> {
    let root = root.metadata()?;
    let marker = file.metadata()?;
    let database = database.metadata()?;
    if root.dev() != marker.dev() || root.dev() != database.dev() {
        return Err(invalid());
    }
    let mut bytes = [0; MARKER_BYTES];
    bytes[..MAGIC.len()].copy_from_slice(MAGIC);
    bytes[MAGIC.len()..MAGIC.len() + NONCE_BYTES].copy_from_slice(&nonce);
    // Device numbers can change across remounts. Bind the three inodes and their
    // birth times (when reported) while requiring one current filesystem above.
    let (fields, _) = bytes[MAGIC.len() + NONCE_BYTES..].as_chunks_mut::<24>();
    for (field, metadata) in fields.iter_mut().zip([root, marker, database]) {
        let birth = metadata
            .created()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or((u64::MAX, u64::MAX), |time| {
                (time.as_secs(), u64::from(time.subsec_nanos()))
            });
        let (slots, _) = field.as_chunks_mut::<8>();
        for (slot, value) in slots.iter_mut().zip([metadata.ino(), birth.0, birth.1]) {
            slot.copy_from_slice(&value.to_be_bytes());
        }
    }
    Ok(bytes)
}

fn namespace(nonce: [u8; NONCE_BYTES]) -> String {
    use std::fmt::Write as _;
    let mut name = String::with_capacity(NONCE_BYTES * 2);
    for byte in nonce {
        write!(name, "{byte:02x}").expect("writing to a String cannot fail");
    }
    name
}

pub(crate) struct RestoreNamespace([u8; NONCE_BYTES]);

impl RestoreNamespace {
    pub(crate) fn matches(&self, profile: &ProfileKeyring) -> bool {
        profile.nonce == Some(self.0)
    }

    pub(crate) fn generate() -> io::Result<Self> {
        let mut nonce = [0; NONCE_BYTES];
        getrandom::fill(&mut nonce).map_err(|_| invalid())?;
        Ok(Self(nonce))
    }

    /// Set the required-marker tag and matching nonce after all imported data was copied.
    pub(crate) fn write_witness(
        &self,
        copy: &Connection,
    ) -> Result<(), crate::backup::BackupError> {
        copy.set_db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_TRIGGER, false)?;
        copy.pragma_update(None, "application_id", WITNESS)?;
        crate::set_setting(copy, SETTING, &namespace(self.0))?;
        Ok(())
    }

    /// Create and sync the private marker against the exact finalized SQLite inode.
    pub(crate) fn create_marker(&self, root: &File) -> io::Result<()> {
        let database = Entry::open(root, DATABASE)?.ok_or_else(invalid)?;
        if !read_witness(Some(&database))? {
            return Err(invalid());
        }
        let mut file: File = fs::openat(
            root,
            MARKER,
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::RUSR | Mode::WUSR,
        )
        .map_err(io::Error::from)?
        .into();
        file.set_permissions(Permissions::from_mode(0o600))?;
        file.write_all(&marker_bytes(root, &file, &database.file, self.0)?)?;
        file.sync_all()
    }
}

/// Remove local-only credential evidence from a portable snapshot.
pub(crate) fn scrub_witness(copy: &Connection) -> Result<(), crate::backup::BackupError> {
    copy.set_db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_TRIGGER, false)?;
    crate::delete_setting(copy, SETTING)?;
    copy.pragma_update(None, "application_id", 0)?;
    Ok(())
}

struct Entry {
    file: File,
    original: Metadata,
}

impl Entry {
    fn open(root: &File, name: &CStr) -> io::Result<Option<Self>> {
        let path: File = match fs::openat(
            root,
            name,
            OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        ) {
            Ok(fd) => fd.into(),
            Err(rustix::io::Errno::NOENT) => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let original = path.metadata()?;
        if !original.is_file() || original.nlink() != 1 {
            return Err(invalid());
        }
        // Reopen the already-checked inode for reading. A replaced pathname
        // cannot redirect this open to a FIFO, symlink, or device.
        let file = File::open(format!("/proc/self/fd/{}", path.as_raw_fd()))?;
        let entry = Self { file, original };
        entry.check(root, name)?;
        Ok(Some(entry))
    }

    fn check_name(&self, root: &File, name: &CStr) -> io::Result<()> {
        let named =
            fs::statat(root, name, fs::AtFlags::SYMLINK_NOFOLLOW).map_err(io::Error::from)?;
        if identity(&self.original) != (named.st_dev, named.st_ino)
            || fs::FileType::from_raw_mode(named.st_mode) != fs::FileType::RegularFile
            || named.st_nlink != 1
        {
            return Err(invalid());
        }
        Ok(())
    }

    fn check(&self, root: &File, name: &CStr) -> io::Result<()> {
        self.check_name(root, name)?;
        let current = self.file.metadata()?;
        if current.uid() != self.original.uid()
            || current.mode() != self.original.mode()
            || current.len() != self.original.len()
            || (current.mtime(), current.mtime_nsec())
                != (self.original.mtime(), self.original.mtime_nsec())
            || (current.ctime(), current.ctime_nsec())
                != (self.original.ctime(), self.original.ctime_nsec())
        {
            return Err(invalid());
        }
        Ok(())
    }
}

fn check_entry(entry: Option<&Entry>, root: &File, name: &CStr) -> io::Result<()> {
    if let Some(entry) = entry {
        return entry.check(root, name);
    }
    match fs::statat(root, name, fs::AtFlags::SYMLINK_NOFOLLOW) {
        Err(rustix::io::Errno::NOENT) => Ok(()),
        _ => Err(invalid()),
    }
}

fn read_witness(database: Option<&Entry>) -> io::Result<bool> {
    let Some(database) = database else {
        return Ok(false);
    };
    if database.original.len() == 0 {
        return Ok(false);
    }
    let mut header = [0; HEADER_BYTES];
    database.file.read_exact_at(&mut header, 0)?;
    if &header[..16] != b"SQLite format 3\0" {
        return Err(invalid());
    }
    let id = u32::from_be_bytes(
        header[APPLICATION_ID..APPLICATION_ID + 4]
            .try_into()
            .map_err(|_| invalid())?,
    );
    match id {
        0 => Ok(false),
        WITNESS => Ok(true),
        _ => Err(invalid()),
    }
}

/// A checked marker and independent database witness rooted in an open profile.
pub struct ProfileKeyring {
    root_identity: (u64, u64),
    marker: Option<Entry>,
    database: Option<Entry>,
    nonce: Option<[u8; NONCE_BYTES]>,
}

impl ProfileKeyring {
    /// Read exact bounded bytes through the held profile's regular descriptors.
    pub fn read(root: &File) -> io::Result<Self> {
        let marker = Entry::open(root, MARKER)?;
        let database = Entry::open(root, DATABASE)?;
        if read_witness(database.as_ref())? != marker.is_some() {
            return Err(invalid());
        }
        let nonce = marker
            .as_ref()
            .map(|marker| {
                if marker.original.uid() != rustix::process::geteuid().as_raw()
                    || marker.original.mode() & 0o7777 != 0o600
                    || marker.original.len() != MARKER_BYTES as u64
                {
                    return Err(invalid());
                }
                let mut bytes = [0; MARKER_BYTES];
                marker.file.read_exact_at(&mut bytes, 0)?;
                let nonce = bytes[MAGIC.len()..MAGIC.len() + NONCE_BYTES]
                    .try_into()
                    .map_err(|_| invalid())?;
                let database = database.as_ref().ok_or_else(invalid)?;
                if bytes != marker_bytes(root, &marker.file, &database.file, nonce)? {
                    return Err(invalid());
                }
                Ok(nonce)
            })
            .transpose()?;
        let checked = Self {
            root_identity: identity(&root.metadata()?),
            marker,
            database,
            nonce,
        };
        checked.check(root)?;
        Ok(checked)
    }

    /// Check that neither original file nor an originally absent name changed.
    pub fn check(&self, root: &File) -> io::Result<()> {
        if identity(&root.metadata()?) != self.root_identity {
            return Err(invalid());
        }
        check_entry(self.marker.as_ref(), root, MARKER)?;
        check_entry(self.database.as_ref(), root, DATABASE)
    }

    /// Pin Core's exclusive empty database creation if the original profile omitted one.
    pub fn first_open(&self, root: &File) -> io::Result<Option<Self>> {
        if self.database.is_some() {
            self.check(root)?;
            return Ok(None);
        }
        if identity(&root.metadata()?) != self.root_identity {
            return Err(invalid());
        }
        check_entry(self.marker.as_ref(), root, MARKER)?;
        let current = Self::read(root)?;
        if current.nonce.is_some()
            || !current
                .database
                .as_ref()
                .is_some_and(|db| db.original.len() == 0)
        {
            return Err(invalid());
        }
        Ok(Some(current))
    }

    /// Recheck the held names and the policy on the actual SQLite connection.
    /// The caller must independently verify that SQLite opened the current name.
    pub fn check_connection(&self, root: &File, connection: &Connection) -> io::Result<()> {
        if identity(&root.metadata()?) != self.root_identity {
            return Err(invalid());
        }
        check_entry(self.marker.as_ref(), root, MARKER)?;
        if let Some(database) = &self.database {
            // Core's first writable open may update the reserved file header.
            database.check_name(root, DATABASE)?;
        } else if Entry::open(root, DATABASE)?.is_none() {
            return Err(invalid());
        }
        let application_id: u32 = connection
            .pragma_query_value(None, "application_id", |row| row.get(0))
            .map_err(|_| invalid())?;
        let stored: Option<Option<String>> = connection
            .query_row(
                "SELECT CASE WHEN length(CAST(value_json AS BLOB)) = ?2 THEN value_json END
             FROM settings WHERE key = ?1",
                rusqlite::params![SETTING, (2 * NONCE_BYTES + 2) as i64],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| invalid())?;
        match (self.nonce, application_id, stored) {
            (None, 0, None) => Ok(()),
            (Some(nonce), WITNESS, Some(Some(value)))
                if serde_json::from_str::<String>(&value).ok().as_deref()
                    == Some(&namespace(nonce)) =>
            {
                Ok(())
            }
            _ => Err(invalid()),
        }
    }

    /// Return the exact generated lowercase hexadecimal nonce for restored profiles.
    pub fn namespace(&self) -> Option<String> {
        self.nonce.map(namespace)
    }

    #[cfg(test)]
    pub(crate) fn is_restored(&self) -> bool {
        self.nonce.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::Path};

    fn restored(root: &Path) -> File {
        let directory = File::open(root).unwrap();
        let db = rusqlite::Connection::open(root.join("hub.db")).unwrap();
        db.execute_batch(
            "CREATE TABLE settings (key TEXT PRIMARY KEY, value_json TEXT, updated_at INTEGER)",
        )
        .unwrap();
        let nonce = RestoreNamespace::generate().unwrap();
        nonce.write_witness(&db).unwrap();
        drop(db);
        nonce.create_marker(&directory).unwrap();
        directory
    }

    #[test]
    fn only_a_historical_profile_with_zero_and_no_marker_uses_the_legacy_namespace() {
        let temp = tempfile::tempdir().unwrap();
        let root = File::open(temp.path()).unwrap();
        let no_files = ProfileKeyring::read(&root).unwrap();
        assert_eq!(no_files.namespace(), None);
        let db = rusqlite::Connection::open(temp.path().join("hub.db")).unwrap();
        db.execute_batch("CREATE TABLE fixture (id INTEGER)")
            .unwrap();
        assert!(no_files.check(&root).is_err());
        assert_eq!(ProfileKeyring::read(&root).unwrap().namespace(), None);
        db.pragma_update(None, "application_id", 721).unwrap();
        assert!(ProfileKeyring::read(&root).is_err());
        db.pragma_update(None, "application_id", WITNESS).unwrap();
        assert!(ProfileKeyring::read(&root).is_err());
    }

    #[test]
    fn exact_private_marker_survives_rename_and_refuses_same_bytes_at_a_new_inode() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("first");
        fs::create_dir(&path).unwrap();
        let root = restored(&path);
        let original = ProfileKeyring::read(&root).unwrap();
        let id = original.namespace().unwrap();
        assert_eq!(id.len(), 32);
        assert!(
            id.bytes()
                .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
        );

        let next = temp.path().join("renamed");
        fs::rename(&path, &next).unwrap();
        assert_eq!(
            ProfileKeyring::read(&root).unwrap().namespace().as_deref(),
            Some(id.as_str())
        );
        let marker = next.join(".profile-keyring");
        let removed = next.join("marker-removed");
        fs::rename(&marker, &removed).unwrap();
        assert!(ProfileKeyring::read(&root).is_err());
        fs::copy(&removed, &marker).unwrap();
        assert!(ProfileKeyring::read(&root).is_err());
        assert!(original.check(&root).is_err());
    }

    #[test]
    fn marker_and_header_reject_permission_changes_links_and_in_flight_database_replacement() {
        let temp = tempfile::tempdir().unwrap();
        let root = restored(temp.path());
        let marker = temp.path().join(".profile-keyring");
        fs::set_permissions(&marker, Permissions::from_mode(0o644)).unwrap();
        assert!(ProfileKeyring::read(&root).is_err());
        fs::set_permissions(&marker, Permissions::from_mode(0o600)).unwrap();
        let original = ProfileKeyring::read(&root).unwrap();
        let alias = temp.path().join("alias");
        fs::hard_link(&marker, &alias).unwrap();
        assert!(ProfileKeyring::read(&root).is_err());
        fs::remove_file(alias).unwrap();
        let removed = temp.path().join("previous");
        fs::rename(&marker, &removed).unwrap();
        std::os::unix::fs::symlink(&removed, &marker).unwrap();
        assert!(ProfileKeyring::read(&root).is_err());
        fs::remove_file(&marker).unwrap();
        fs::rename(removed, marker).unwrap();

        let database = temp.path().join("hub.db");
        let removed = temp.path().join("previous.db");
        fs::rename(&database, &removed).unwrap();
        fs::copy(&removed, &database).unwrap();
        assert!(original.check(&root).is_err());
        assert!(ProfileKeyring::read(&root).is_err());
    }

    #[test]
    fn in_place_nonce_edit_with_a_valid_marker_shape_fails_the_database_witness() {
        let temp = tempfile::tempdir().unwrap();
        let root = restored(temp.path());
        let database = rusqlite::Connection::open(temp.path().join("hub.db")).unwrap();
        let original = ProfileKeyring::read(&root).unwrap();
        original.check_connection(&root, &database).unwrap();

        let path = temp.path().join(".profile-keyring");
        let mut bytes = fs::read(&path).unwrap();
        bytes[MAGIC.len()] ^= 1;
        fs::write(path, bytes).unwrap();
        let changed = ProfileKeyring::read(&root).unwrap();
        assert!(changed.check_connection(&root, &database).is_err());
    }
}
