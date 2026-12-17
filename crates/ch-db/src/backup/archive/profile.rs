//! Version-two archives keep explicitly selected sensitive sections separate from the database.

use super::{
    Archive, BackupError, Builder, CacheEntry, CacheProducer, CacheSnapshot, Contents, File,
    INVALID, MAX_CACHE_BYTES, MAX_FILE_BYTES, MAX_FILES, MAX_MANIFEST_BYTES, Manifest, OsStr, Path,
    Publish, Read, Seek, SelectedArchive, SelectedDirectory, TOO_LARGE, append, copy_open_snapshot,
    database, directory_revision, expect_member, extract_payload, fs, fs_private_tempdir, io,
    member, safe_account, tar_end, transfer, validate_name,
};
use crate::app_lock::{ArchivedAppLock, MAX_BYTES as MAX_APP_LOCK_BYTES};
use crate::backup::{
    PrepareCredentials, RestoreCredentialSettlement, RestoreCredentialStage,
    restore_profile_in_with_sign_in,
    session_files::{self, CapturedSession, SessionAccount, SessionFile, SessionKind},
};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    os::{fd::AsRawFd, unix::fs::MetadataExt},
    path::PathBuf,
};

pub(super) const VERSION: u32 = 2;
pub(super) const MAX_SESSION_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const MAX_ACCOUNTS: usize = 256;
const MAX_SESSION_FILE_BYTES: u64 = SessionFile::Telegram.max_bytes();
const MAX_CREDENTIAL_BYTES: u64 = 2 * 1024 * 1024;
const CREDENTIALS_MEMBER: &str = "credentials.json";
const APP_LOCK_MEMBER: &str = "app-lock.json";
const SENSITIVE: BackupError = BackupError::Invalid("use the explicit sign-in data restore");

/// Exact account identity from the same SQLite snapshot as the archive.
#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ArchiveAccount {
    /// Original account identifier.
    pub id: String,
    /// Original bundled connector.
    pub producer: CacheProducer,
    /// Original database account birth marker.
    pub created_at: i64,
}

impl ArchiveAccount {
    /// Build the exact session whitelist for this connector and original account.
    pub fn session_account(&self) -> Result<SessionAccount, BackupError> {
        let kind = match self.producer {
            CacheProducer::Telegram => SessionKind::Telegram,
            CacheProducer::Max => SessionKind::Max,
        };
        SessionAccount::new(kind, &self.id)
    }

    /// Check that the exact account remains present in the selected database.
    pub fn matches_database(&self, database: &Connection) -> Result<bool, BackupError> {
        Ok(database.query_row(
            "SELECT EXISTS(SELECT 1 FROM main.account
             WHERE account_id=?1 AND plugin_id=?2 AND created_at=?3)",
            rusqlite::params![self.id, self.producer.plugin(), self.created_at],
            |row| row.get(0),
        )?)
    }
}

fn accounts(database: &Connection) -> Result<Vec<ArchiveAccount>, BackupError> {
    let mut statement = database.prepare(
        "SELECT account_id,plugin_id,created_at FROM main.account
         WHERE plugin_id IN ('telegram','max') ORDER BY account_id LIMIT ?1",
    )?;
    let mut rows = statement.query([(MAX_ACCOUNTS + 1) as i64])?;
    let mut result = Vec::new();
    while let Some(row) = rows.next()? {
        let id = row.get::<_, String>(0)?;
        if result.len() >= MAX_ACCOUNTS || !safe_account(&id) {
            return Err(INVALID);
        }
        let producer = CacheProducer::from_plugin(&row.get::<_, String>(1)?).ok_or(INVALID)?;
        result.push(ArchiveAccount {
            id,
            producer,
            created_at: row.get(2)?,
        });
    }
    Ok(result)
}

/// An original bundled session captured from a held profile.
pub struct ProfileSession {
    account: ArchiveAccount,
    captured: CapturedSession,
}

/// Explicit version-two archive choices and optional sensitive payloads.
pub struct ProfileArchiveMembers<'a> {
    /// Whether to include the verified indexed cache.
    pub include_cache: bool,
    /// Exact bundled sessions verified against the captured database.
    pub sessions: Vec<ProfileSession>,
    /// Encoded credentials for the exact bounded set of supported accounts.
    pub credentials: Option<&'a [u8]>,
    /// Optional checked verifier from this same SQLite snapshot.
    pub app_lock: Option<&'a ArchivedAppLock>,
}

impl CacheSnapshot {
    /// Read the bounded supported accounts from the actual archived database.
    pub fn profile_accounts(&self) -> Result<Vec<ArchiveAccount>, BackupError> {
        database::verify_schema(&self.database.connection)?;
        accounts(&self.database.connection)
    }

    /// Build a typed credentials scope using the exact archived database.
    pub fn read_database<T>(&self, read: impl FnOnce(&Connection) -> T) -> T {
        read(&self.database.connection)
    }

    /// Capture one previously authorized account session into private scratch.
    pub fn capture_session(
        &self,
        account: ArchiveAccount,
    ) -> Result<Option<ProfileSession>, BackupError> {
        if !account.matches_database(&self.database.connection)? {
            return Err(INVALID);
        }
        let scope = account.session_account()?;
        Ok(session_files::capture(&scope, &self._scratch, &self._scratch)?
            .map(|captured| ProfileSession { account, captured }))
    }

    /// Write version two with the explicitly selected sections.
    pub fn publish_profile(
        self,
        output: &SelectedDirectory,
        name: &OsStr,
        members: ProfileArchiveMembers<'_>,
        copy_cache: impl FnMut(&super::CacheCandidate, &mut dyn io::Write) -> Result<bool, BackupError>,
        check: impl Fn() -> Result<(), BackupError>,
        publish: impl FnOnce(Publish<'_>) -> Result<(), BackupError>,
    ) -> Result<(), BackupError> {
        self.publish_version(output, name, Some(members), copy_cache, check, publish)
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ProfileManifest {
    version: u32,
    pub(super) database: Contents,
    pub(super) files: Vec<CacheEntry>,
    sessions: Vec<SessionGroup>,
    credentials: Option<CredentialGroup>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    app_lock: Option<Contents>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SessionGroup {
    account: ArchiveAccount,
    files: Vec<SessionContents>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SessionContents {
    basename: String,
    contents: Contents,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct CredentialGroup {
    accounts: Vec<ArchiveAccount>,
    contents: Contents,
}

fn session_member(index: usize) -> String {
    format!("sessions/{index:06}")
}

impl ProfileArchiveMembers<'_> {
    pub(super) fn write_members(
        self,
        database: &Connection,
        tar: &mut Builder<&mut File>,
        check: &impl Fn() -> Result<(), BackupError>,
    ) -> Result<ProfileManifest, BackupError> {
        let mut scopes = BTreeSet::new();
        let mut session_groups = Vec::new();
        let mut file_index = 0;
        let mut bytes = 0;
        for session in self.sessions {
            check()?;
            if !session.account.matches_database(database)?
                || !scopes.insert(session.account.id.clone())
                || scopes.len() > MAX_ACCOUNTS
            {
                return Err(INVALID);
            }
            let mut files = Vec::new();
            for member in session.captured.account().files() {
                let mut file = session.captured.open(*member)?;
                let contents = transfer(
                    &mut file,
                    io::sink(),
                    member.max_bytes().min(MAX_SESSION_BYTES - bytes),
                    check,
                )?;
                if contents.bytes == 0 {
                    return Err(INVALID);
                }
                bytes += contents.bytes;
                file.rewind()?;
                append(
                    tar,
                    &session_member(file_index),
                    contents.bytes,
                    VerifiedSessionReader {
                        file,
                        expected: &contents,
                        check,
                        bytes: 0,
                        hash: Sha256::new(),
                    },
                )?;
                file_index += 1;
                files.push(SessionContents {
                    basename: member.basename().into(),
                    contents,
                });
            }
            session_groups.push(SessionGroup {
                account: session.account,
                files,
            });
        }
        let credentials = self
            .credentials
            .map(|payload| {
                if payload.is_empty() {
                    return Err(INVALID);
                }
                let contents = transfer(payload, io::sink(), MAX_CREDENTIAL_BYTES, check)?;
                append(tar, CREDENTIALS_MEMBER, contents.bytes, payload)?;
                Ok::<_, BackupError>(CredentialGroup {
                    accounts: accounts(database)?,
                    contents,
                })
            })
            .transpose()?;
        let app_lock = self
            .app_lock
            .map(|verifier| {
                if !verifier.matches(database)? {
                    return Err(INVALID);
                }
                let payload = verifier.encode()?;
                let contents = transfer(
                    payload.as_slice(),
                    io::sink(),
                    MAX_APP_LOCK_BYTES as u64,
                    check,
                )?;
                append(tar, APP_LOCK_MEMBER, contents.bytes, payload.as_slice())?;
                Ok::<_, BackupError>(contents)
            })
            .transpose()?;
        Ok(ProfileManifest {
            version: VERSION,
            database: Contents {
                bytes: 0,
                sha256: String::new(),
            },
            files: Vec::new(),
            sessions: session_groups,
            credentials,
            app_lock,
        })
    }
}

/// Install decoded credentials only inside the fresh, unpublished restore stage.
pub type ProfileCredentialInstaller<'a> = Box<
    dyn FnOnce(
            RestoreCredentialStage<'_>,
            ProfileCredentialPayload,
        ) -> Result<RestoreCredentialSettlement, BackupError>
        + 'a,
>;

/// A bounded staged credential member with its exact original archive digest.
pub struct ProfileCredentialPayload {
    file: File,
    contents: Contents,
}

impl ProfileCredentialPayload {
    /// Read and verify the bytes once, into a caller-owned zeroizing buffer.
    pub fn read_verified(self, output: &mut Vec<u8>) -> Result<(), BackupError> {
        if !output.is_empty()
            || transfer(self.file, output, MAX_CREDENTIAL_BYTES, &|| Ok(()))? != self.contents
        {
            return Err(INVALID);
        }
        Ok(())
    }
}

struct VerifiedSessionReader<'a, F> {
    file: File,
    expected: &'a Contents,
    check: &'a F,
    bytes: u64,
    hash: Sha256,
}

impl<F: Fn() -> Result<(), BackupError>> Read for VerifiedSessionReader<'_, F> {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        if data.is_empty() {
            return Ok(0);
        }
        (self.check)().map_err(|_| io::Error::other("archive operation revoked"))?;
        let length = self.file.read(data)?;
        self.bytes += length as u64;
        if self.bytes > self.expected.bytes
            || length == 0
                && (self.bytes != self.expected.bytes
                    || format!("{:x}", self.hash.clone().finalize()) != self.expected.sha256)
        {
            return Err(io::Error::other("staged archive session differs"));
        }
        self.hash.update(&data[..length]);
        Ok(length)
    }
}

impl SelectedArchive {
    /// Restore a profile archive. Sensitive sections need the explicit native route.
    pub fn restore_profile(
        self,
        output: &SelectedDirectory,
        name: &OsStr,
        allow_sign_in: bool,
        install: Option<ProfileCredentialInstaller<'_>>,
        check: impl Fn() -> Result<(), BackupError>,
        publish: impl FnOnce(Publish<'_>) -> Result<(), BackupError>,
    ) -> Result<(), BackupError> {
        check()?;
        validate_name(name)?;
        output.check_current()?;
        let source = &self.0;
        source.lock_for_copy()?;
        let anchor = PathBuf::from(format!("/proc/self/fd/{}", output.file().as_raw_fd()));
        let workspace = fs_private_tempdir(&anchor)?;
        let revision = directory_revision(&source.parent)?;
        source.check_current()?;
        let manifest = read_profile(&source.file, workspace.path(), allow_sign_in, &check)?;
        source.check_current()?;
        if directory_revision(&source.parent)? != revision {
            return Err(INVALID);
        }
        let original = super::open_archive_database(&workspace.path().join("hub.db"))?;
        database::verify_schema(&original)?;
        let destination = output.path.join(name);
        let mappings = database::validate_manifest(&original, &manifest.files, &destination)?;
        let sign_in_data = !manifest.sessions.is_empty() || manifest.credentials.is_some();
        let app_lock = manifest
            .app_lock
            .as_ref()
            .map(|expected| {
                let input = File::open(workspace.path().join(APP_LOCK_MEMBER))?;
                let mut payload = zeroize::Zeroizing::new(Vec::new());
                if transfer(input, &mut *payload, MAX_APP_LOCK_BYTES as u64, &check)? != *expected {
                    return Err(INVALID);
                }
                ArchivedAppLock::decode(&payload)
                    .map_err(|_| BackupError::Invalid("invalid archived app lock verifier"))
            })
            .transpose()?;
        let sensitive = sign_in_data || app_lock.is_some();
        let required = if sign_in_data {
            accounts(&original)?
        } else {
            Vec::new()
        };
        let mut seen = BTreeSet::new();
        for group in &manifest.sessions {
            if !required.contains(&group.account) || !seen.insert(&group.account.id) {
                return Err(INVALID);
            }
        }
        if let Some(credentials) = &manifest.credentials
            && credentials.accounts != required
        {
            return Err(INVALID);
        }
        let installer = if let Some(credentials) = &manifest.credentials {
            let installer = install.ok_or(SENSITIVE)?;
            let credentials = ProfileCredentialPayload {
                file: File::open(workspace.path().join(CREDENTIALS_MEMBER))?,
                contents: credentials.contents.clone(),
            };
            Some(
                Box::new(move |stage: RestoreCredentialStage<'_>| installer(stage, credentials))
                    as PrepareCredentials<'_>,
            )
        } else {
            None
        };
        restore_profile_in_with_sign_in(
            output.file(),
            name,
            |profile, copy| {
                check()?;
                copy_open_snapshot(&original, copy)?;
                database::sanitize(copy, &mappings)?;
                if let Some(verifier) = &app_lock {
                    check()?;
                    verifier.restore(copy)?;
                }
                super::restore_cache_files(&manifest.files, workspace.path(), profile, &check)?;
                let held_stage = SelectedDirectory::open(&profile.canonicalize()?)?;
                let original_stage = fs::metadata(profile)?;
                if held_stage.identity()? != (original_stage.dev(), original_stage.ino()) {
                    return Err(INVALID);
                }
                let mut file_index = 0;
                for group in &manifest.sessions {
                    check()?;
                    let account = group.account.session_account()?;
                    let mut files = Vec::new();
                    for (&member, archived) in account.files().iter().zip(&group.files) {
                        let file = File::open(
                            workspace
                                .path()
                                .join(session_member(file_index).replace('/', "-")),
                        )?;
                        files.push((
                            member,
                            VerifiedSessionReader {
                                file,
                                expected: &archived.contents,
                                check: &check,
                                bytes: 0,
                                hash: Sha256::new(),
                            },
                        ));
                        file_index += 1;
                    }
                    session_files::restore(&account, &held_stage, files)?;
                }
                Ok(())
            },
            sensitive,
            installer,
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

fn read_profile(
    source: &File,
    workspace: &Path,
    allow_sign_in: bool,
    check: &impl Fn() -> Result<(), BackupError>,
) -> Result<ProfileManifest, BackupError> {
    let mut archive = Archive::new(source);
    let mut cached = Vec::new();
    let mut sessions = Vec::new();
    let mut cache_bytes = 0;
    let mut session_bytes = 0;
    let mut credentials = None;
    let mut app_lock = None;
    let manifest;
    {
        let mut entries = archive.entries()?.raw(true);
        let mut database = entries.next().ok_or(INVALID)??;
        while database.path_bytes().starts_with(b"cache/") {
            if cached.len() == MAX_FILES {
                return Err(TOO_LARGE);
            }
            let remaining = (MAX_CACHE_BYTES - cache_bytes).min(MAX_FILE_BYTES);
            expect_member(&database, &member(cached.len()), remaining)?;
            let contents = extract_payload(
                database,
                &workspace.join(cached.len().to_string()),
                remaining,
                check,
            )?;
            cache_bytes += contents.bytes;
            cached.push(contents);
            database = entries.next().ok_or(INVALID)??;
        }
        while database.path_bytes().starts_with(b"sessions/") {
            if !allow_sign_in {
                return Err(SENSITIVE);
            }
            if sessions.len() == MAX_ACCOUNTS * 2 {
                return Err(TOO_LARGE);
            }
            let name = session_member(sessions.len());
            let remaining = (MAX_SESSION_BYTES - session_bytes).min(MAX_SESSION_FILE_BYTES);
            expect_member(&database, &name, remaining)?;
            let contents = extract_payload(
                database,
                &workspace.join(name.replace('/', "-")),
                remaining,
                check,
            )?;
            session_bytes += contents.bytes;
            sessions.push(contents);
            database = entries.next().ok_or(INVALID)??;
        }
        if database.path_bytes().as_ref() == CREDENTIALS_MEMBER.as_bytes() {
            if !allow_sign_in {
                return Err(SENSITIVE);
            }
            expect_member(&database, CREDENTIALS_MEMBER, MAX_CREDENTIAL_BYTES)?;
            credentials = Some(extract_payload(
                database,
                &workspace.join(CREDENTIALS_MEMBER),
                MAX_CREDENTIAL_BYTES,
                check,
            )?);
            database = entries.next().ok_or(INVALID)??;
        }
        if database.path_bytes().as_ref() == APP_LOCK_MEMBER.as_bytes() {
            if !allow_sign_in {
                return Err(SENSITIVE);
            }
            expect_member(&database, APP_LOCK_MEMBER, MAX_APP_LOCK_BYTES as u64)?;
            app_lock = Some(extract_payload(
                database,
                &workspace.join(APP_LOCK_MEMBER),
                MAX_APP_LOCK_BYTES as u64,
                check,
            )?);
            database = entries.next().ok_or(INVALID)??;
        }
        expect_member(&database, "hub.db", MAX_FILE_BYTES)?;
        let database_contents =
            extract_payload(database, &workspace.join("hub.db"), MAX_FILE_BYTES, check)?;
        let mut entry = entries.next().ok_or(INVALID)??;
        expect_member(&entry, "manifest.json", MAX_MANIFEST_BYTES)?;
        let mut contents = Vec::new();
        transfer(&mut entry, &mut contents, MAX_MANIFEST_BYTES, check)?;
        manifest = match serde_json::from_slice::<ProfileManifest>(&contents) {
            Ok(manifest) if manifest.version == VERSION => manifest,
            _ if sessions.is_empty() && credentials.is_none() && app_lock.is_none() => {
                let original =
                    serde_json::from_slice::<Manifest>(&contents).map_err(|_| INVALID)?;
                if original.version != super::VERSION {
                    return Err(INVALID);
                }
                ProfileManifest {
                    version: original.version,
                    database: original.database,
                    files: original.files,
                    sessions: Vec::new(),
                    credentials: None,
                    app_lock: None,
                }
            }
            _ => return Err(INVALID),
        };
        if manifest.database != database_contents || entries.next().is_some() {
            return Err(INVALID);
        }
    }
    tar_end(archive)?;
    super::validate_cache_contents(&manifest.files, cached)?;
    if manifest.credentials.as_ref().map(|group| &group.contents) != credentials.as_ref()
        || manifest.app_lock != app_lock
    {
        return Err(INVALID);
    }
    if manifest.sessions.len() > MAX_ACCOUNTS {
        return Err(INVALID);
    }
    let mut received = sessions.into_iter();
    for group in &manifest.sessions {
        if !safe_account(&group.account.id) {
            return Err(INVALID);
        }
        let account = group.account.session_account()?;
        if account.files().len() != group.files.len() {
            return Err(INVALID);
        }
        for (&expected, member) in account.files().iter().zip(&group.files) {
            if member.basename != expected.basename()
                || member.contents.bytes > expected.max_bytes()
                || received.next().as_ref() != Some(&member.contents)
            {
                return Err(INVALID);
            }
        }
    }
    if received.next().is_some() {
        return Err(INVALID);
    }
    if allow_sign_in
        && manifest.sessions.is_empty()
        && manifest.credentials.is_none()
        && manifest.app_lock.is_none()
    {
        return Err(BackupError::Invalid("archive has no sign-in data"));
    }
    Ok(manifest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backup::LiveDatabase;
    use sha2::{Digest, Sha256};
    use std::{
        os::unix::fs::{DirBuilderExt, PermissionsExt},
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        },
    };

    #[test]
    fn v2_ordinary_restore_rejects_sensitive_members_before_install_and_review_restores_disabled() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let source = root.join("hub.db");
        let db = crate::Db::open(&source).unwrap();
        db.conn().execute_batch(
            "INSERT INTO plugin(plugin_id,name,first_seen_at,last_seen_at) VALUES ('max','Fixture',0,0);
             INSERT INTO account(account_id,plugin_id,created_at,updated_at,enabled)
             VALUES ('sample','max',3,4,1);",
        ).unwrap();
        let state = root.join("accounts/sample/state");
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&state)
            .unwrap();
        let identity = serde_json::json!({
            "version": 1,
            "owner": format!("{:x}", Sha256::digest(b"sample")),
            "device_id": "sandbox-device",
            "mt_instance_id": "sandbox-instance",
        })
        .to_string();
        let session = br#"{"device_id":"sandbox-device","token":"synthetic-only","phone":""}"#;
        for (name, data) in [
            ("identity.json", identity.as_bytes()),
            ("session.json", session.as_slice()),
        ] {
            let path = state.join(name);
            fs::write(&path, data).unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
        }
        let live = LiveDatabase::open(&source).unwrap();
        let output = SelectedDirectory::open(root).unwrap();
        let snapshot =
            CacheSnapshot::capture(db.conn(), &live, SelectedDirectory::open(root).unwrap())
                .unwrap();
        let account = snapshot.profile_accounts().unwrap().remove(0);
        let captured = snapshot.capture_session(account).unwrap().unwrap();
        let credentials = br#"{"fixture":"synthetic only"}"#;
        snapshot
            .publish_profile(
                &output,
                OsStr::new("profile.chbackup"),
                ProfileArchiveMembers {
                    include_cache: false,
                    sessions: vec![captured],
                    credentials: Some(credentials),
                    app_lock: None,
                },
                |_, _| panic!("the disabled cache choice must not read any cache"),
                || Ok(()),
                |commit| commit(),
            )
            .unwrap();
        let archive = root.join("profile.chbackup");
        let refused = SelectedArchive::open(&archive).unwrap().restore_profile(
            &output,
            OsStr::new("ordinary"),
            false,
            Some(Box::new(|_, _| {
                panic!("ordinary restore must never invoke the credential installer")
            })),
            || Ok(()),
            |commit| commit(),
        );
        assert!(matches!(
            refused,
            Err(BackupError::Invalid(
                "use the explicit sign-in data restore"
            ))
        ));
        assert!(!root.join("ordinary").exists());
        let installed = Arc::new(AtomicBool::new(false));
        let rollback = installed.clone();
        let recorded = installed.clone();
        SelectedArchive::open(&archive)
            .unwrap()
            .restore_profile(
                &output,
                OsStr::new("reviewed"),
                true,
                Some(Box::new(
                    move |stage: RestoreCredentialStage<'_>, payload: ProfileCredentialPayload| {
                        stage.check()?;
                        assert!(!stage.database().query_row(
                            "SELECT enabled FROM account",
                            [],
                            |row| row.get::<_, bool>(0)
                        )?);
                        let mut bytes = Vec::new();
                        payload.read_verified(&mut bytes)?;
                        assert_eq!(bytes, credentials);
                        recorded.store(true, Ordering::SeqCst);
                        Ok(RestoreCredentialSettlement::new(move || {
                            rollback.store(false, Ordering::SeqCst);
                            Ok(())
                        }))
                    },
                )),
                || Ok(()),
                |commit| commit(),
            )
            .unwrap();
        assert!(installed.load(Ordering::SeqCst));
        let restored = root.join("reviewed");
        assert_eq!(
            fs::read(restored.join("accounts/sample/state/session.json")).unwrap(),
            session
        );
        let restored_db = crate::backup::open_read_only(&restored.join("hub.db")).unwrap();
        crate::backup::verify_accounts_disabled(&restored_db).unwrap();
        assert_eq!(
            restored_db
                .query_row("SELECT count(*) FROM outbox", [], |row| row
                    .get::<_, i64>(0))
                .unwrap(),
            0
        );
    }

    fn app_lock_fixture(database: &Connection) -> crate::app_lock::Stored {
        let record = crate::app_lock::Stored {
            version: 1,
            rounds: crate::app_lock::ROUNDS,
            salt: *b"synthetic salt--",
            verifier: *b"synthetic-passcode-verifier-here",
            idle_seconds: 300,
            failures: 4,
            retry_until: 123_456,
        };
        crate::set_setting(database, crate::app_lock::KEY, &record).unwrap();
        record
    }

    #[test]
    fn v2_app_lock_round_trip_is_opt_in_and_resets_only_attempt_state() {
        use crate::app_lock::Stored;

        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let source = root.join("hub.db");
        let db = crate::Db::open(&source).unwrap();
        db.conn().execute_batch(
            "INSERT INTO plugin(plugin_id,name,first_seen_at,last_seen_at) VALUES ('max','Fixture',0,0);
             INSERT INTO account(account_id,plugin_id,created_at,updated_at,enabled)
             VALUES ('sample','max',3,4,1);",
        ).unwrap();
        let original = app_lock_fixture(db.conn());
        let live = LiveDatabase::open(&source).unwrap();
        let output = SelectedDirectory::open(root).unwrap();
        let export = |name: &str, include: bool| {
            let snapshot =
                CacheSnapshot::capture(db.conn(), &live, SelectedDirectory::open(root).unwrap())
                    .unwrap();
            let verifier = include.then(|| {
                snapshot
                    .read_database(ArchivedAppLock::capture)
                    .unwrap()
                    .unwrap()
            });
            snapshot
                .publish_profile(
                    &output,
                    OsStr::new(name),
                    ProfileArchiveMembers {
                        include_cache: false,
                        sessions: Vec::new(),
                        credentials: None,
                        app_lock: verifier.as_ref(),
                    },
                    |_, _| panic!("cache is disabled"),
                    || Ok(()),
                    |commit| commit(),
                )
                .unwrap();
        };
        export("default.chbackup", false);
        export("app-lock.chbackup", true);

        let default = root.join("default.chbackup");
        SelectedArchive::open(&default)
            .unwrap()
            .restore_profile(
                &output,
                OsStr::new("default"),
                false,
                None,
                || Ok(()),
                |commit| commit(),
            )
            .unwrap();
        let ordinary = crate::backup::open_read_only(&root.join("default/hub.db")).unwrap();
        assert!(Stored::read(&ordinary).unwrap().is_none());

        let sensitive = root.join("app-lock.chbackup");
        let inspection = fs_private_tempdir(root).unwrap();
        let meta = read_profile(
            &File::open(&sensitive).unwrap(),
            inspection.path(),
            true,
            &|| Ok(()),
        )
        .unwrap();
        assert!(meta.app_lock.is_some());
        let portable =
            super::super::open_archive_database(&inspection.path().join("hub.db")).unwrap();
        assert!(Stored::read(&portable).unwrap().is_none());
        assert_eq!(
            ArchivedAppLock::decode(&fs::read(inspection.path().join(APP_LOCK_MEMBER)).unwrap())
                .unwrap()
                .encode()
                .unwrap()
                .as_slice(),
            fs::read(inspection.path().join(APP_LOCK_MEMBER)).unwrap(),
        );
        let refused = SelectedArchive::open(&sensitive).unwrap().restore_profile(
            &output,
            OsStr::new("refused"),
            false,
            None,
            || Ok(()),
            |commit| commit(),
        );
        assert!(matches!(
            refused,
            Err(BackupError::Invalid(
                "use the explicit sign-in data restore"
            ))
        ));
        assert!(!root.join("refused").exists());
        assert!(
            SelectedArchive::open(&sensitive)
                .unwrap()
                .restore(
                    &output,
                    OsStr::new("v1-refused"),
                    || Ok(()),
                    |commit| commit(),
                )
                .is_err()
        );
        assert!(!root.join("v1-refused").exists());

        SelectedArchive::open(&sensitive)
            .unwrap()
            .restore_profile(
                &output,
                OsStr::new("reviewed"),
                true,
                None,
                || Ok(()),
                |commit| commit(),
            )
            .unwrap();
        let restored = crate::backup::open_read_only(&root.join("reviewed/hub.db")).unwrap();
        crate::backup::verify_accounts_disabled(&restored).unwrap();
        let record = Stored::read(&restored).unwrap().unwrap();
        let mut expected = original.clone();
        expected.failures = 0;
        expected.retry_until = 0;
        assert!(record == expected);
        assert!(Stored::read(db.conn()).unwrap().as_ref() == Some(&original));
    }

    #[test]
    fn v2_rejects_an_invalid_app_lock_even_with_a_matching_member_hash() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let database_file = root.join("hub.db");
        drop(crate::Db::open(&database_file).unwrap());
        let database = Connection::open(&database_file).unwrap();
        database
            .pragma_update(None, "journal_mode", "DELETE")
            .unwrap();
        let source = app_lock_fixture(&database);
        let invalid = crate::app_lock::Stored {
            rounds: source.rounds - 1,
            failures: 0,
            retry_until: 0,
            ..source
        };
        crate::set_setting(&database, crate::app_lock::KEY, &invalid).unwrap();
        assert!(ArchivedAppLock::capture(&database).is_err());
        drop(database);
        let output = SelectedDirectory::open(root).unwrap();
        let invalid = serde_json::to_vec(&invalid).unwrap();
        let input = fs::read(database_file).unwrap();
        let archive = root.join("malformed.chbackup");
        let mut file = File::create_new(&archive).unwrap();
        let mut tar = Builder::new(&mut file);
        let app_lock = transfer(
            invalid.as_slice(),
            io::sink(),
            MAX_APP_LOCK_BYTES as u64,
            &|| Ok(()),
        )
        .unwrap();
        append(
            &mut tar,
            APP_LOCK_MEMBER,
            app_lock.bytes,
            invalid.as_slice(),
        )
        .unwrap();
        let database = transfer(input.as_slice(), io::sink(), MAX_FILE_BYTES, &|| Ok(())).unwrap();
        append(&mut tar, "hub.db", database.bytes, input.as_slice()).unwrap();
        let metadata = serde_json::to_vec(&ProfileManifest {
            version: VERSION,
            database,
            files: Vec::new(),
            sessions: Vec::new(),
            credentials: None,
            app_lock: Some(app_lock),
        })
        .unwrap();
        append(
            &mut tar,
            "manifest.json",
            metadata.len() as u64,
            metadata.as_slice(),
        )
        .unwrap();
        tar.finish().unwrap();
        drop(tar);
        drop(file);

        let result = SelectedArchive::open(&archive).unwrap().restore_profile(
            &output,
            OsStr::new("bad"),
            true,
            None,
            || Ok(()),
            |_| panic!("invalid verifier must fail before publication"),
        );
        assert!(matches!(
            result,
            Err(BackupError::Invalid("invalid archived app lock verifier"))
        ));
        assert!(!root.join("bad").exists());
    }
}
