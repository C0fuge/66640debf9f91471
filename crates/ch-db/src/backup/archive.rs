//! Portable profile archives containing a sanitized database and indexed cache bytes.

mod database;
mod profile;
pub use profile::{
    ArchiveAccount, ProfileArchiveMembers, ProfileCredentialInstaller, ProfileCredentialPayload,
    ProfileSession,
};

use super::{
    BackupError, LiveDatabase, PrivateDatabase, Publish, SelectedDirectory, SelectedSnapshot,
    copy_open_snapshot, directory_revision, read_connection, require_unused_destination,
    restore_profile_in, validate_backup_name, validate_name, verify_accounts_disabled,
    verify_passcode_absent,
};
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    ffi::OsStr,
    fs::{self, File, Permissions},
    io::{self, Read, Seek, Write},
    os::{
        fd::AsRawFd,
        unix::fs::{DirBuilderExt, PermissionsExt},
    },
    path::{Path, PathBuf},
};
use tar::{Archive, Builder, Entry, EntryType, Header};

const VERSION: u32 = 1;
const MAX_FILES: usize = 16_384;
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_CACHE_BYTES: u64 = 16 * 1024 * 1024 * 1024;
const MAX_MANIFEST_BYTES: u64 = 8 * 1024 * 1024;
const INVALID: BackupError = BackupError::Invalid("invalid indexed cache archive");
const TOO_LARGE: BackupError = BackupError::Invalid("indexed cache archive exceeds its size limit");

/// A bundled connector with a known indexed cache layout.
#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CacheProducer {
    /// Telegram's bundled cache writer.
    Telegram,
    /// MAX's bundled cache writer.
    Max,
}

impl CacheProducer {
    /// Match a bundled plugin ID. Callers must also verify the actual writer is bundled.
    pub fn from_plugin(plugin: &str) -> Option<Self> {
        match plugin {
            "telegram" => Some(Self::Telegram),
            "max" => Some(Self::Max),
            _ => None,
        }
    }

    /// The stable connector ID.
    pub fn plugin(self) -> &'static str {
        match self {
            Self::Telegram => "telegram",
            Self::Max => "max",
        }
    }

    /// The private producer folder beneath that account's cache directory.
    pub fn directory(self) -> &'static str {
        match self {
            Self::Telegram => "telegram-media",
            Self::Max => "max-media",
        }
    }

    fn accepts(self, name: &str) -> bool {
        let Some((token, extension)) = name.split_once('.') else {
            return false;
        };
        lower_hex(token, 32)
            && token.as_bytes()[12] == b'4'
            && matches!(token.as_bytes()[16], b'8' | b'9' | b'a' | b'b')
            && match self {
                Self::Telegram => matches!(extension, "jpg" | "bin"),
                Self::Max => matches!(
                    extension,
                    "jpg" | "png" | "webp" | "gif" | "mp4" | "ogg" | "mp3" | "m4a" | "bin"
                ),
            }
    }

    fn accepts_index_entry(self, kind: &str, name: &str) -> bool {
        self.accepts(name)
            && (!matches!(kind, "avatar" | "thumb")
                || match self {
                    Self::Telegram => name.ends_with(".jpg"),
                    Self::Max => [".jpg", ".png", ".webp", ".gif"]
                        .iter()
                        .any(|extension| name.ends_with(extension)),
                })
    }
}

/// One indexed candidate from the exact database snapshot being archived.
pub struct CacheCandidate {
    /// Original account ID from the same snapshot.
    pub account: String,
    /// The original account birth marker.
    pub account_created: i64,
    /// Expected bundled connector.
    pub producer: CacheProducer,
    /// Original path. Verify it against the current owned account root before copying.
    pub source: PathBuf,
    /// Original category from the media index.
    pub kind: String,
    /// Original message row for a download or thumbnail.
    pub message: Option<i64>,
    /// Original declared length, if present in the index.
    pub indexed_bytes: Option<i64>,
    /// Original bundled-download receipt. This is kept in memory only.
    pub provenance: Option<String>,
}

impl CacheCandidate {
    /// Check the original declared size against the held or copied file.
    pub fn matches_bytes(&self, bytes: u64) -> bool {
        bytes > 0
            && match self.indexed_bytes {
                Some(indexed) => u64::try_from(indexed).ok() == Some(bytes),
                None => !matches!(self.kind.as_str(), "thumb" | "avatar"),
            }
    }

    /// Check the original index, reference and download receipt in the live database.
    pub fn matches_current_index(&self, database: &Connection) -> Result<bool, BackupError> {
        database::matches_current_index(database, self)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Contents {
    bytes: u64,
    sha256: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct CacheEntry {
    account: String,
    producer: CacheProducer,
    name: String,
    contents: Contents,
}

impl CacheEntry {
    fn relative_path(&self) -> PathBuf {
        Path::new("accounts")
            .join(&self.account)
            .join("cache")
            .join(self.producer.directory())
            .join(&self.name)
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u32,
    database: Contents,
    files: Vec<CacheEntry>,
}

fn lower_hex(value: &str, length: usize) -> bool {
    value.len() == length
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn safe_account(value: &str) -> bool {
    ch_protocol::common::is_valid_id(value)
        && value.len() <= 255
        && !matches!(value, "." | "..")
        && !value.contains(['/', '\\'])
        && !value.chars().any(char::is_control)
}

fn member(index: usize) -> String {
    format!("cache/{index:06}")
}

/// A private copy of the exact live database and its held workspace root.
pub struct CacheSnapshot {
    database: PrivateDatabase,
    _scratch: SelectedDirectory,
}

impl CacheSnapshot {
    /// Snapshot the original open SQLite connection, including committed WAL data.
    pub fn capture(
        source: &Connection,
        live: &LiveDatabase,
        scratch: SelectedDirectory,
    ) -> Result<Self, BackupError> {
        live.check_connection(source)?;
        let bytes: i64 = source.query_row(
            "SELECT page_count * page_size FROM pragma_page_count(), pragma_page_size()",
            [],
            |row| row.get(0),
        )?;
        if !(0..=MAX_FILE_BYTES as i64).contains(&bytes) {
            return Err(TOO_LARGE);
        }
        let mut copy = PrivateDatabase::open(&scratch)?;
        let revision = directory_revision(&live.parent)?;
        copy_open_snapshot(source, &mut copy.connection)?;
        live.check_connection(source)?;
        if directory_revision(&live.parent)? != revision {
            return Err(BackupError::Invalid(
                "live database directory changed during the copy",
            ));
        }
        Ok(Self {
            database: copy,
            _scratch: scratch,
        })
    }

    /// Write a standard ustar archive through the original native publication fence.
    ///
    /// The caller can omit stale entries by returning false. It owns live account and
    /// filesystem checks and copies through a finite writer rather than exposing paths.
    pub fn publish(
        self,
        output: &SelectedDirectory,
        name: &OsStr,
        copy_cache: impl FnMut(&CacheCandidate, &mut dyn Write) -> Result<bool, BackupError>,
        check: impl Fn() -> Result<(), BackupError>,
        publish: impl FnOnce(Publish<'_>) -> Result<(), BackupError>,
    ) -> Result<(), BackupError> {
        self.publish_version(output, name, None, copy_cache, check, publish)
    }

    fn publish_version(
        self,
        output: &SelectedDirectory,
        name: &OsStr,
        profile: Option<ProfileArchiveMembers<'_>>,
        mut copy_cache: impl FnMut(&CacheCandidate, &mut dyn Write) -> Result<bool, BackupError>,
        check: impl Fn() -> Result<(), BackupError>,
        publish: impl FnOnce(Publish<'_>) -> Result<(), BackupError>,
    ) -> Result<(), BackupError> {
        check()?;
        validate_backup_name(name)?;
        output.check_current()?;
        let directory = output.file();
        let anchor = PathBuf::from(format!("/proc/self/fd/{}", directory.as_raw_fd()));
        let target = anchor.join(name);
        require_unused_destination(&target)?;
        let staging = fs_private_tempdir(&anchor)?;
        let mut staged = tempfile::NamedTempFile::new_in(staging.path())?;
        let mut tar = Builder::new(staged.as_file_mut());
        let database = &self.database.connection;
        database::verify_schema(database)?;
        let candidates = if profile.as_ref().is_none_or(|profile| profile.include_cache) {
            database::candidates(database)?
        } else {
            Vec::new()
        };
        let mut mappings = Vec::new();
        let mut files = Vec::new();
        let mut total = 0u64;
        for candidate in candidates {
            check()?;
            let payload = tempfile::tempfile_in(self.database.workspace.path())?;
            let mut writer = HashWriter::new(payload, MAX_FILE_BYTES.min(MAX_CACHE_BYTES - total));
            if !copy_cache(&candidate, &mut writer)? {
                continue;
            }
            let (mut payload, contents) = writer.finish();
            if !candidate.matches_bytes(contents.bytes) {
                continue;
            }
            check()?;
            let name = candidate
                .source
                .file_name()
                .and_then(OsStr::to_str)
                .ok_or(INVALID)?;
            let marker = member(files.len());
            mappings.push(database::Mapping {
                account: candidate.account.clone(),
                source: candidate.source.to_str().ok_or(INVALID)?.to_owned(),
                destination: marker.clone(),
                bytes: contents.bytes,
            });
            total += contents.bytes;
            payload.rewind()?;
            append(
                &mut tar,
                &marker,
                contents.bytes,
                CheckedReader {
                    input: payload,
                    check: &check,
                },
            )?;
            files.push(CacheEntry {
                account: candidate.account,
                producer: candidate.producer,
                name: name.to_owned(),
                contents,
            });
        }
        let profile_manifest = profile
            .map(|profile| profile.write_members(database, &mut tar, &check))
            .transpose()?;
        database::sanitize(database, &mappings)?;
        // The archive carries no live profile identity. Restore creates its
        // own witness on the final standalone database.
        database.pragma_update(None, "application_id", 0)?;
        let private = self.database.workspace.path();
        super::stage_database(&private.join("portable.sqlite"), |copy| {
            copy_open_snapshot(database, copy)?;
            verify_accounts_disabled(copy)?;
            verify_passcode_absent(copy)
        })?;
        let mut payload = File::open(private.join("portable.sqlite"))?;
        let contents = transfer(&mut payload, io::sink(), MAX_FILE_BYTES, &check)?;
        payload.rewind()?;
        append(
            &mut tar,
            "hub.db",
            contents.bytes,
            CheckedReader {
                input: payload,
                check: &check,
            },
        )?;
        let manifest = match profile_manifest {
            Some(mut profile) => {
                profile.database = contents;
                profile.files = files;
                serde_json::to_vec(&profile)
            }
            None => serde_json::to_vec(&Manifest {
                version: VERSION,
                database: contents,
                files,
            }),
        }
        .map_err(|_| INVALID)?;
        if manifest.len() as u64 > MAX_MANIFEST_BYTES {
            return Err(TOO_LARGE);
        }
        append(
            &mut tar,
            "manifest.json",
            manifest.len() as u64,
            manifest.as_slice(),
        )?;
        tar.finish()?;
        drop(tar);
        staged
            .as_file()
            .set_permissions(Permissions::from_mode(0o600))?;
        staged.as_file().sync_all()?;
        check()?;
        publish(Box::new(|| {
            output.check_current()?;
            require_unused_destination(&target)?;
            staged
                .persist_noclobber(target)
                .map_err(|error| error.error)?;
            Ok(())
        }))?;
        directory.sync_all().map_err(BackupError::Published)?;
        Ok(())
    }
}

/// Native-selected archive held by descriptor from selection through restore.
pub struct SelectedArchive(SelectedSnapshot);

impl SelectedArchive {
    /// Hold a bounded, single-link regular file without following symlinks.
    pub fn open(path: &Path) -> Result<Self, BackupError> {
        let source = SelectedSnapshot::open_regular(path)?;
        if source.metadata.len()
            > MAX_CACHE_BYTES
                + profile::MAX_SESSION_BYTES
                + MAX_FILE_BYTES
                + MAX_MANIFEST_BYTES
                + 32 * 1024 * 1024
        {
            return Err(TOO_LARGE);
        }
        Ok(Self(source))
    }

    /// Restore a complete archive into a new private profile with disabled accounts.
    pub fn restore(
        self,
        output: &SelectedDirectory,
        name: &OsStr,
        check: impl Fn() -> Result<(), BackupError>,
        publish: impl FnOnce(Publish<'_>) -> Result<(), BackupError>,
    ) -> Result<(), BackupError> {
        check()?;
        validate_name(name)?;
        let destination = output.path.join(name);
        let source = &self.0;
        restore_profile_in(
            output.file(),
            name,
            |profile, copy| {
                check()?;
                source.lock_for_copy()?;
                let revision = directory_revision(&source.parent)?;
                source.check_current()?;
                let workspace = fs_private_tempdir(profile)?;
                let manifest = extract(&source.file, workspace.path(), &check)?;
                source.check_current()?;
                if directory_revision(&source.parent)? != revision {
                    return Err(BackupError::Invalid(
                        "archive directory changed during the copy",
                    ));
                }
                check()?;
                let original = open_archive_database(&workspace.path().join("hub.db"))?;
                database::verify_schema(&original)?;
                let mappings =
                    database::validate_manifest(&original, &manifest.files, &destination)?;
                copy_open_snapshot(&original, copy)?;
                database::sanitize(copy, &mappings)?;
                restore_cache_files(&manifest.files, workspace.path(), profile, &check)?;
                Ok(())
            },
            |commit| {
                publish(Box::new(|| {
                    output.check_current()?;
                    source.check_current()?;
                    commit()
                }))
            },
        )
    }
}

fn open_archive_database(selected_database: &Path) -> Result<Connection, BackupError> {
    let mut header = [0; 20];
    File::open(selected_database)?.read_exact(&mut header)?;
    if &header[..16] != b"SQLite format 3\0" || header[18..20] != [1, 1] {
        return Err(INVALID);
    }
    read_connection(selected_database, OpenFlags::empty())
}

fn restore_cache_files(
    files: &[CacheEntry],
    workspace: &Path,
    profile: &Path,
    check: &impl Fn() -> Result<(), BackupError>,
) -> Result<(), BackupError> {
    let mut directories = BTreeSet::new();
    for (index, file) in files.iter().enumerate() {
        check()?;
        let target = profile.join(file.relative_path());
        let parent = target.parent().ok_or(INVALID)?;
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(parent)?;
        rustix::fs::renameat_with(
            rustix::fs::CWD,
            workspace.join(index.to_string()),
            rustix::fs::CWD,
            &target,
            rustix::fs::RenameFlags::NOREPLACE,
        )
        .map_err(io::Error::from)?;
        directories.extend(
            parent
                .ancestors()
                .take_while(|path| *path != profile)
                .map(Path::to_owned),
        );
    }
    for directory in directories.into_iter().rev() {
        check()?;
        File::open(directory)?.sync_all()?;
    }
    Ok(())
}

fn fs_private_tempdir(directory: &Path) -> io::Result<tempfile::TempDir> {
    tempfile::Builder::new()
        .prefix(".ch-archive-")
        .permissions(Permissions::from_mode(0o700))
        .tempdir_in(directory)
}

fn append(
    archive: &mut Builder<&mut File>,
    name: &str,
    length: u64,
    reader: impl Read,
) -> Result<(), BackupError> {
    let mut header = Header::new_ustar();
    header.set_mode(0o600);
    header.set_entry_type(EntryType::Regular);
    header.set_size(length);
    archive.append_data(&mut header, name, reader)?;
    Ok(())
}

fn expect_member<R: Read>(
    entry: &Entry<'_, R>,
    name: &str,
    maximum: u64,
) -> Result<(), BackupError> {
    if entry.header().as_ustar().is_none()
        || entry.header().entry_type() != EntryType::Regular
        || entry.path_bytes().as_ref() != name.as_bytes()
        || entry.link_name_bytes().is_some()
        || entry.size() == 0
    {
        return Err(INVALID);
    }
    if entry.size() > maximum {
        return Err(TOO_LARGE);
    }
    Ok(())
}

fn extract(
    source: &File,
    workspace: &Path,
    check: &impl Fn() -> Result<(), BackupError>,
) -> Result<Manifest, BackupError> {
    let mut archive = Archive::new(source);
    let mut files = Vec::new();
    let mut total = 0u64;
    let database;
    let manifest;
    {
        let mut entries = archive.entries()?.raw(true);
        loop {
            check()?;
            let payload = entries.next().ok_or(INVALID)??;
            if payload.path_bytes().as_ref() == b"hub.db" {
                expect_member(&payload, "hub.db", MAX_FILE_BYTES)?;
                database =
                    extract_payload(payload, &workspace.join("hub.db"), MAX_FILE_BYTES, check)?;
                break;
            }
            if files.len() == MAX_FILES {
                return Err(TOO_LARGE);
            }
            let remaining = (MAX_CACHE_BYTES - total).min(MAX_FILE_BYTES);
            expect_member(&payload, &member(files.len()), remaining)?;
            let contents = extract_payload(
                payload,
                &workspace.join(files.len().to_string()),
                remaining,
                check,
            )?;
            total += contents.bytes;
            files.push(contents);
        }
        let mut entry = entries.next().ok_or(INVALID)??;
        expect_member(&entry, "manifest.json", MAX_MANIFEST_BYTES)?;
        let mut bytes = Vec::new();
        transfer(&mut entry, &mut bytes, MAX_MANIFEST_BYTES, check)?;
        manifest = serde_json::from_slice::<Manifest>(&bytes).map_err(|_| INVALID)?;
        if entries.next().is_some() {
            return Err(INVALID);
        }
    }
    tar_end(archive)?;
    if manifest.version != VERSION
        || manifest.database != database
        || manifest.files.len() != files.len()
    {
        return Err(INVALID);
    }
    validate_cache_contents(&manifest.files, files)?;
    Ok(manifest)
}

fn tar_end<R: Read>(archive: Archive<R>) -> Result<(), BackupError> {
    // tar stops on the first zero header. A second zero block and EOF are
    // required, so concatenated or hidden members cannot masquerade as padding.
    let mut trailer = [0; 512];
    let mut input = archive.into_inner();
    input.read_exact(&mut trailer)?;
    if trailer.iter().any(|byte| *byte != 0) || input.read(&mut trailer[..1])? != 0 {
        return Err(INVALID);
    }
    Ok(())
}

fn validate_cache_contents(
    expected: &[CacheEntry],
    files: Vec<Contents>,
) -> Result<(), BackupError> {
    if expected.len() != files.len() {
        return Err(INVALID);
    }
    let mut names = BTreeSet::new();
    for (entry, copied) in expected.iter().zip(files) {
        if entry.contents != copied
            || !safe_account(&entry.account)
            || !entry.producer.accepts(&entry.name)
            || !names.insert(entry.relative_path())
        {
            return Err(INVALID);
        }
    }
    Ok(())
}

fn extract_payload<R: Read>(
    mut payload: Entry<'_, R>,
    destination: &Path,
    max: u64,
    check: &impl Fn() -> Result<(), BackupError>,
) -> Result<Contents, BackupError> {
    let mut output = File::create_new(destination)?;
    output.set_permissions(Permissions::from_mode(0o600))?;
    let contents = transfer(&mut payload, &mut output, max, check)?;
    if contents.bytes != payload.size() {
        return Err(INVALID);
    }
    output.sync_all()?;
    Ok(contents)
}

struct CheckedReader<R, F> {
    input: R,
    check: F,
}

impl<R: Read, F: Fn() -> Result<(), BackupError>> Read for CheckedReader<R, F> {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        (self.check)().map_err(|_| io::Error::other("archive operation revoked"))?;
        self.input.read(data)
    }
}

struct HashWriter<W> {
    output: W,
    hash: Sha256,
    bytes: u64,
    maximum: u64,
}

impl<W> HashWriter<W> {
    fn new(output: W, maximum: u64) -> Self {
        Self {
            output,
            hash: Sha256::new(),
            bytes: 0,
            maximum,
        }
    }

    fn finish(self) -> (W, Contents) {
        (
            self.output,
            Contents {
                bytes: self.bytes,
                sha256: format!("{:x}", self.hash.finalize()),
            },
        )
    }
}

impl<W: Write> Write for HashWriter<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() as u64 > self.maximum - self.bytes {
            return Err(io::Error::other("archive member exceeds its size limit"));
        }
        let written = self.output.write(bytes)?;
        self.hash.update(&bytes[..written]);
        self.bytes += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.output.flush()
    }
}

fn transfer(
    mut input: impl Read,
    output: impl Write,
    maximum: u64,
    check: &impl Fn() -> Result<(), BackupError>,
) -> Result<Contents, BackupError> {
    let mut writer = HashWriter::new(output, maximum);
    let mut buffer = [0; 64 * 1024];
    loop {
        check()?;
        let length = input.read(&mut buffer)?;
        if length == 0 {
            return Ok(writer.finish().1);
        }
        if length as u64 > maximum - writer.bytes {
            return Err(TOO_LARGE);
        }
        writer.write_all(&buffer[..length])?;
    }
}

#[cfg(test)]
mod tests;
