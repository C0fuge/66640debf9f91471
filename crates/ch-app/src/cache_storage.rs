//! Storage controls for committed, identifiable bundled-connector cache files.
use crate::{
    App, DirectoryLifetime,
    cache_file::{CacheFile, CacheFileError, CacheQuarantine, Fingerprint, OwnedCacheDirectory},
    events::{self, Invalidation},
    preferences,
    wire::{Failure, Result},
};
use ch_core::runtime::{AccountStorageBinding, Core};
use ch_db::{
    CACHE_EVICTION_SETTING_PREFIX as EVICTION_KEY_PREFIX, CACHE_PROVENANCE_SETTING_PREFIX, Db,
    backup::archive::CacheCandidate,
    rusqlite::{Connection, params},
    types::AccountRow,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, btree_map},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::sync::{Notify, Semaphore, broadcast};
use tokio_util::sync::CancellationToken;

const MIB: u64 = 1024 * 1024;
const PAGE_SIZE: usize = 128;
const DOWNLOAD_SLOTS: u32 = 2;
const MAX_EXTRA_ENTRIES: usize = 16_384;

#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Category {
    Thumbnails = 1,
    Downloads = 2,
    ProfilePhotos = 3,
}

impl Category {
    fn from_kind(kind: &str) -> Option<Self> {
        match kind {
            "thumb" => Some(Self::Thumbnails),
            "avatar" => Some(Self::ProfilePhotos),
            "full" => Some(Self::Downloads),
            kind if kind
                .strip_prefix("attachment:")
                .is_some_and(|id| id.len() == 64 && hex(id)) =>
            {
                Some(Self::Downloads)
            }
            _ => None,
        }
    }
}

fn hex(name: &str) -> bool {
    name.bytes()
        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn producer_dir(plugin: &str) -> Option<&'static str> {
    match plugin {
        "telegram" => Some("telegram-media"),
        "max" => Some("max-media"),
        _ => None,
    }
}

fn owned_path(root: &Path, plugin: &str, path: &Path) -> bool {
    let Some(directory) = producer_dir(plugin) else {
        return false;
    };
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    let Some((token, suffix)) = name.split_once('.') else {
        return false;
    };
    let allowed = match plugin {
        "telegram" => matches!(suffix, "jpg" | "bin"),
        "max" => matches!(
            suffix,
            "jpg" | "png" | "webp" | "gif" | "mp4" | "ogg" | "mp3" | "m4a" | "bin"
        ),
        _ => false,
    };
    allowed
        && token.len() == 32
        && hex(token)
        && path.as_os_str() == root.join(directory).join(name).as_os_str()
}

// Telegram's atomic_file uses uuid4().hex. The suffixes are shared by
// downloads, avatars, stickers, gallery photos, and stories. This is a
// usage measurement of the private cache, not provenance for removal.
fn telegram_cache_name(name: &str) -> bool {
    let Some((token, suffix)) = name.split_once('.') else {
        return false;
    };
    token.len() == 32
        && token.as_bytes()[12] == b'4'
        && matches!(token.as_bytes()[16], b'8' | b'9' | b'a' | b'b')
        && hex(token)
        && matches!(
            suffix,
            "jpg" | "png" | "webp" | "bin" | "tgs" | "webm" | "mp4"
        )
}

struct Entry {
    path: String,
    account: String,
    kind: String,
    category: Category,
    message: Option<i64>,
    file: Option<(Fingerprint, (i64, i64), u64)>,
    pending: Option<String>,
    proven: bool,
    quarantined: Option<((i64, i64), u64)>,
}

impl Entry {
    fn bytes(&self) -> u64 {
        self.file.map_or(0, |(_, _, bytes)| bytes) + self.quarantined.map_or(0, |(_, bytes)| bytes)
    }

    fn age(&self) -> Option<(i64, i64)> {
        self.file
            .map(|(_, time, _)| time)
            .or(self.quarantined.map(|(time, _)| time))
    }

    fn key(&self) -> String {
        format!("{EVICTION_KEY_PREFIX}{}", self.path)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Eviction {
    plugin: String,
    owner_created_at: i64,
    kind: String,
    message: Option<i64>,
    stamp: Fingerprint,
    token: String,
    directories: [(u64, u64); 2],
}

impl Eviction {
    fn matches(&self, owner: &CacheAccount, kind: &str, message: Option<i64>) -> bool {
        let row = owner.binding.owner();
        self.plugin == row.plugin_id
            && self.owner_created_at == row.created_at
            && self.kind == kind
            && self.message == message
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Provenance {
    account: String,
    plugin: String,
    owner_created_at: i64,
    kind: String,
    message: i64,
    stamp: Fingerprint,
}

impl Provenance {
    fn matches(
        &self,
        owner: &AccountRow,
        kind: &str,
        message: Option<i64>,
        stamp: Fingerprint,
    ) -> bool {
        self.account == owner.account_id
            && self.plugin == owner.plugin_id
            && self.owner_created_at == owner.created_at
            && self.kind == kind
            && Some(self.message) == message
            && self.stamp == stamp
    }

    fn key(path: &str) -> String {
        format!("{CACHE_PROVENANCE_SETTING_PREFIX}{path}")
    }
}

pub(crate) fn archive_file_current(
    conn: &Connection,
    owner: &AccountRow,
    candidate: &CacheCandidate,
    file: &CacheFile,
) -> bool {
    if owner.account_id != candidate.account
        || owner.plugin_id != candidate.producer.plugin()
        || owner.created_at != candidate.account_created
        || !candidate.matches_bytes(file.metadata().byte_len)
        || file.check_unchanged().is_err()
        || !candidate.matches_current_index(conn).unwrap_or(false)
    {
        return false;
    }
    match Category::from_kind(&candidate.kind) {
        Some(Category::Downloads) => candidate
            .provenance
            .as_deref()
            .and_then(|encoded| serde_json::from_str::<Provenance>(encoded).ok())
            .is_some_and(|proof| {
                proof.matches(
                    owner,
                    &candidate.kind,
                    candidate.message,
                    file.cache_stamp().0,
                )
            }),
        Some(Category::Thumbnails | Category::ProfilePhotos) => true,
        None => false,
    }
}

pub(crate) struct BundledDownload {
    key: String,
    receipt: Provenance,
}

impl BundledDownload {
    pub(crate) fn capture(
        root: &Path,
        run: &CancellationToken,
        owner: &AccountRow,
        kind: &str,
        message: i64,
        path: &str,
        file: &CacheFile,
    ) -> Option<Self> {
        if run.is_cancelled()
            || !owned_path(root, &owner.plugin_id, Path::new(path))
            || file.check_unchanged().is_err()
        {
            return None;
        }
        let receipt = Provenance {
            account: owner.account_id.clone(),
            plugin: owner.plugin_id.clone(),
            owner_created_at: owner.created_at,
            kind: kind.to_owned(),
            message,
            stamp: file.cache_stamp().0,
        };
        Some(Self {
            key: Provenance::key(path),
            receipt,
        })
    }

    pub(crate) fn record(
        self,
        conn: &Connection,
        run: &CancellationToken,
        file: &CacheFile,
    ) -> Result<()> {
        if run.is_cancelled() || file.check_unchanged().is_err() {
            return Ok(());
        }
        let path = self
            .key
            .strip_prefix(CACHE_PROVENANCE_SETTING_PREFIX)
            .ok_or(Failure::Internal)?;
        let indexed = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM media_file WHERE path=?1 AND account_id=?2 AND kind=?3 AND message_id=?4)",
            params![path, self.receipt.account, self.receipt.kind, self.receipt.message],
            |row| row.get::<_, bool>(0),
        ).map_err(ch_db::Error::from)?;
        if indexed && !run.is_cancelled() {
            ch_db::set_setting(conn, &self.key, &self.receipt)?;
        }
        Ok(())
    }
}

struct CacheAccount {
    binding: AccountStorageBinding,
    root: PathBuf,
}

impl CacheAccount {
    fn valid(&self, conn: &Connection) -> Result<bool> {
        let expected = self.binding.owner();
        Ok(!self.binding.is_revoked()
            && ch_db::get_account(conn, &expected.account_id)?.is_some_and(|owner| {
                owner.plugin_id == expected.plugin_id && owner.created_at == expected.created_at
            }))
    }
}

#[derive(Default)]
struct Usage {
    thumbnails: u64,
    downloads: u64,
    profile_photos: u64,
    extra: u64,
}

impl Usage {
    fn bytes_mut(&mut self, category: Category) -> &mut u64 {
        match category {
            Category::Thumbnails => &mut self.thumbnails,
            Category::Downloads => &mut self.downloads,
            Category::ProfilePhotos => &mut self.profile_photos,
        }
    }

    fn view(&self, folders: Vec<FolderChoice>, remaining: usize) -> Value {
        json!({
            "thumbnailsBytes": self.thumbnails.to_string(),
            "downloadsBytes": self.downloads.to_string(),
            "profilePhotosBytes": self.profile_photos.to_string(),
            "totalBytes": self.thumbnails.saturating_add(self.downloads).saturating_add(self.profile_photos).saturating_add(self.extra).to_string(),
            "folders": folders,
            "remaining": remaining,
        })
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FolderChoice {
    account_id: String,
    name: String,
}

// media_file is a WITHOUT ROWID table with path as its primary key. Use a
// bounded primary-key range on the exact producer directory, and filter by
// account and category before returning each page. The following ASCII byte
// after '/' is '0', so sibling directories are outside the range.
const PAGE_SQL: &str =
    "SELECT m.path, m.kind, m.message_id,
            CASE WHEN length(s.value_json) > 2048 THEN '' ELSE s.value_json END,
            CASE WHEN length(p.value_json) <= 2048 THEN p.value_json END
       FROM media_file AS m INDEXED BY sqlite_autoindex_media_file_1
       LEFT JOIN settings s ON s.key=?8||m.path
       LEFT JOIN settings p ON ?11=1 AND p.key=?10||m.path
     WHERE m.account_id=?1 AND m.path>?2 AND m.path<?3
       AND length(CAST(m.path AS BLOB)) BETWEEN ?4 AND ?5
       AND ((m.kind='thumb' AND ?6 IN (0, 1))
         OR (m.kind='avatar' AND ?6 IN (0, 3))
         OR ((m.kind='full' OR (length(m.kind)=75 AND m.kind GLOB 'attachment:*')) AND ?6 IN (0, 2)))
       AND (?9=0 OR s.key IS NOT NULL)
       AND (?11=0 OR p.key IS NOT NULL)
     ORDER BY m.path LIMIT ?7";

struct CacheCursor<'a> {
    account: &'a str,
    owner: &'a CacheAccount,
    after: String,
    end: String,
    name_start: i64,
}

struct CachePages<'a> {
    data: &'a Path,
    accounts: btree_map::Iter<'a, String, CacheAccount>,
    active: Option<CacheCursor<'a>>,
    category: Option<Category>,
    pending_only: bool,
    proven_only: bool,
}

impl<'a> CachePages<'a> {
    fn new(
        data: &'a Path,
        accounts: &'a BTreeMap<String, CacheAccount>,
        category: Option<Category>,
    ) -> Self {
        Self {
            data,
            accounts: accounts.iter(),
            active: None,
            category,
            pending_only: false,
            proven_only: false,
        }
    }

    fn next(&mut self, conn: &Connection) -> Result<Option<Vec<Entry>>> {
        loop {
            if let Some(cursor) = &mut self.active {
                let (entries, scanned) = Self::page(
                    self.data,
                    conn,
                    cursor,
                    self.category,
                    self.pending_only,
                    self.proven_only,
                )?;
                if scanned < PAGE_SIZE {
                    self.active = None;
                }
                if scanned != 0 {
                    return Ok(Some(entries));
                }
            }
            let Some((account, owner)) = self.accounts.next() else {
                return Ok(None);
            };
            if !owner.valid(conn)? {
                return Err(Failure::Conflict);
            }
            let plugin = &owner.binding.owner().plugin_id;
            let Some(producer) = producer_dir(plugin) else {
                continue;
            };
            let producer = owner.root.join(producer);
            let Some(path) = producer.to_str() else {
                continue;
            };
            let after = format!("{path}/");
            let name_start = i64::try_from(after.len()).map_err(|_| Failure::Internal)?;
            self.active = Some(CacheCursor {
                account,
                owner,
                after,
                end: format!("{path}0"),
                name_start,
            });
        }
    }

    fn page(
        data: &Path,
        conn: &Connection,
        cursor: &mut CacheCursor<'_>,
        category: Option<Category>,
        pending_only: bool,
        proven_only: bool,
    ) -> Result<(Vec<Entry>, usize)> {
        if cursor.owner.binding.is_revoked() {
            return Err(Failure::Conflict);
        }
        let mut stmt = conn.prepare_cached(PAGE_SQL).map_err(ch_db::Error::from)?;
        let mut rows = stmt
            .query(params![
                cursor.account,
                cursor.after,
                cursor.end,
                cursor.name_start + 36,
                cursor.name_start + 37,
                category.map_or(0, |category| category as u8),
                PAGE_SIZE as i64,
                EVICTION_KEY_PREFIX,
                pending_only,
                CACHE_PROVENANCE_SETTING_PREFIX,
                proven_only,
            ])
            .map_err(ch_db::Error::from)?;
        let mut entries = Vec::new();
        let mut scanned = 0;
        while let Some(row) = rows.next().map_err(ch_db::Error::from)? {
            scanned += 1;
            let path: String = row.get(0).map_err(ch_db::Error::from)?;
            cursor.after.clone_from(&path);
            let kind: String = row.get(1).map_err(ch_db::Error::from)?;
            let Some(category) = Category::from_kind(&kind) else {
                continue;
            };
            if !owned_path(
                &cursor.owner.root,
                &cursor.owner.binding.owner().plugin_id,
                Path::new(&path),
            ) {
                continue;
            }
            let pending: Option<String> = row.get(3).map_err(ch_db::Error::from)?;
            let message = row.get(2).map_err(ch_db::Error::from)?;
            let file = match CacheFile::open_managed(data, Path::new(&path)) {
                Ok(file) => {
                    let (stamp, time) = file.cache_stamp();
                    Some((stamp, time, file.metadata().byte_len))
                }
                Err(CacheFileError::Missing) => None,
                Err(_) if pending.is_some() => None,
                Err(_) => continue,
            };
            let quarantined = pending.as_deref().and_then(|record| {
                let record = serde_json::from_str::<Eviction>(record).ok()?;
                if !record.matches(cursor.owner, &kind, message) {
                    return None;
                }
                let quarantine =
                    CacheQuarantine::open(data, Path::new(&path), &record.token, false).ok()?;
                if quarantine.identity() != record.directories {
                    return None;
                }
                let file = quarantine.file(data).ok()?;
                let (stamp, time) = file.cache_stamp();
                record
                    .stamp
                    .same_after_rename(stamp)
                    .then(|| (time, file.metadata().byte_len))
            });
            let proof: Option<String> = row.get(4).map_err(ch_db::Error::from)?;
            let proven = file.is_some_and(|(stamp, _, _)| {
                proof.as_deref().is_some_and(|proof| {
                    serde_json::from_str::<Provenance>(proof).is_ok_and(|proof| {
                        proof.matches(cursor.owner.binding.owner(), &kind, message, stamp)
                    })
                })
            });
            entries.push(Entry {
                path,
                account: cursor.account.to_owned(),
                kind,
                category,
                message,
                file,
                pending,
                proven,
                quarantined,
            });
        }
        Ok((entries, scanned))
    }
}

#[derive(Clone, Copy)]
enum Operation {
    Read,
    Clear(Category),
    Enforce,
}

#[derive(Clone, Copy)]
struct ProducerGuards {
    downloads: bool,
    avatars: bool,
}

impl ProducerGuards {
    fn allows(self, category: Category) -> bool {
        match category {
            Category::Downloads => self.downloads,
            Category::ProfilePhotos => self.avatars,
            Category::Thumbnails => true,
        }
    }
}

pub(crate) struct Service {
    core: Arc<Core>,
    directory: DirectoryLifetime,
    changes: broadcast::Sender<Invalidation>,
    stop: CancellationToken,
    slot: Arc<Semaphore>,
    dirty: Arc<Notify>,
    avatar_producers: Arc<tokio::sync::RwLock<()>>,
}

impl Service {
    pub(crate) fn new(
        core: Arc<Core>,
        directory: DirectoryLifetime,
        changes: broadcast::Sender<Invalidation>,
        stop: CancellationToken,
        dirty: Arc<Notify>,
        avatar_producers: Arc<tokio::sync::RwLock<()>>,
    ) -> Arc<Self> {
        Arc::new(Self {
            core,
            directory,
            changes,
            stop,
            slot: Arc::new(Semaphore::new(1)),
            dirty,
            avatar_producers,
        })
    }

    pub(crate) async fn run(self: Arc<Self>, downloads: Arc<Semaphore>) {
        let mut changes = self.changes.subscribe();
        let mut next = Some(tokio::time::Instant::now() + Duration::from_secs(2));
        loop {
            let from = next;
            tokio::select! {
                _ = self.stop.cancelled() => return,
                _ = self.dirty.notified() => {
                    let at = tokio::time::Instant::now() + Duration::from_secs(2);
                    next = Some(next.map_or(at, |scheduled| scheduled.min(at)));
                }
                event = changes.recv() => {
                    if matches!(event, Ok(Invalidation::Preferences | Invalidation::Inventory) | Err(broadcast::error::RecvError::Lagged(_))) {
                        let at = tokio::time::Instant::now() + Duration::from_secs(2);
                    next = Some(next.map_or(at, |scheduled| scheduled.min(at)));
                    }
                }
                _ = async { if let Some(at) = from { tokio::time::sleep_until(at).await; }
                            else { std::future::pending::<()>().await; } } => {
                    let result = self.work(Operation::Enforce, None, &downloads).await;
                    let retry = matches!(result, Ok((_, true)) | Err(Failure::Conflict));
                    next = retry.then(|| tokio::time::Instant::now() + Duration::from_secs(15));
                }
            }
        }
    }

    fn check(&self) -> Result<()> {
        if self.core.storage_failed() {
            return Err(Failure::StorageUnavailable);
        }
        if self.stop.is_cancelled() {
            return Err(Failure::Unavailable);
        }
        self.directory
            .0
            .check_for(self.core.data_dir())
            .map_err(|_| Failure::Conflict)
    }

    async fn work(
        self: &Arc<Self>,
        operation: Operation,
        caller: Option<CancellationToken>,
        downloads: &Arc<Semaphore>,
    ) -> Result<(Value, bool)> {
        let queue = self.slot.clone();
        let slot = if matches!(operation, Operation::Read) {
            tokio::select! {
                biased;
                _ = self.stop.cancelled() => return Err(Failure::Unavailable),
                _ = async {
                    if let Some(caller) = &caller { caller.cancelled().await; }
                    else { std::future::pending::<()>().await; }
                } => return Err(Failure::Unavailable),
                permit = queue.acquire_owned() => permit.map_err(|_| Failure::Unavailable)?,
            }
        } else {
            queue.try_acquire_owned().map_err(|_| Failure::Conflict)?
        };
        let mut transfer_guard = None;
        let mut avatar_guard = None;
        if !matches!(operation, Operation::Read) {
            transfer_guard = downloads
                .clone()
                .try_acquire_many_owned(DOWNLOAD_SLOTS)
                .ok();
            avatar_guard = self.avatar_producers.clone().try_write_owned().ok();
        }
        let guards = ProducerGuards {
            downloads: transfer_guard.is_some(),
            avatars: avatar_guard.is_some(),
        };
        let candidates = self.core.accounts().list().await?;
        let mut owners = BTreeMap::new();
        for row in candidates {
            if producer_dir(&row.plugin_id).is_none() {
                continue;
            }
            let binding = self
                .core
                .accounts()
                .storage_binding_for(&row.account_id)
                .await?;
            if binding.owner().plugin_id != row.plugin_id
                || binding.owner().created_at != row.created_at
            {
                return Err(Failure::Conflict);
            }
            let root = self.core.host().config().cache_dir(&row.account_id);
            owners.insert(row.account_id, CacheAccount { binding, root });
        }
        if owners.is_empty() {
            return Ok((Usage::default().view(Vec::new(), 0), false));
        }
        let service = self.clone();
        let changes = self.changes.clone();
        self.core
            .ingest()
            .with_ingest(move |ingest| {
                let _transfers = transfer_guard;
                let _avatars = avatar_guard;
                service.check()?;
                if caller.as_ref().is_some_and(CancellationToken::is_cancelled) {
                    return Err(Failure::Unavailable);
                }
                let _readers = service
                    .core
                    .stage_mutations()
                    .read_scope()
                    .map_err(|_| Failure::Conflict)?;
                let db = ingest.db();
                let mut changed = BTreeSet::new();
                let result = service.apply(
                    db,
                    &owners,
                    operation,
                    caller.as_ref(),
                    guards,
                    &mut changed,
                );
                drop(slot);
                if !changed.is_empty() {
                    if matches!(&result, Ok((_, true))) {
                        service.dirty.notify_one();
                    }
                    for account in changed {
                        events::notify(&changes, &account);
                    }
                    let _ = changes.send(Invalidation::CacheStorage);
                }
                result
            })
            .await?
    }

    fn usage(
        &self,
        conn: &Connection,
        owners: &BTreeMap<String, CacheAccount>,
        caller: Option<&CancellationToken>,
    ) -> Result<(Usage, Vec<FolderChoice>)> {
        let data = self.core.data_dir();
        // Use the same index snapshot for the category totals and the exact
        // path exclusion. A newly indexed file can only enter one total.
        let snapshot = conn.unchecked_transaction().map_err(ch_db::Error::from)?;
        let conn = &snapshot;
        let mut pages = CachePages::new(data, owners, None);
        let mut usage = Usage::default();
        while let Some(entries) = pages.next(conn)? {
            self.check()?;
            if caller.is_some_and(CancellationToken::is_cancelled) {
                return Err(Failure::Unavailable);
            }
            for entry in entries {
                let total = usage.bytes_mut(entry.category);
                *total = total.saturating_add(entry.bytes());
            }
        }
        usage.extra = self.extra_usage(conn, owners, caller)?;
        let folders = owners
            .values()
            .filter_map(|owner| {
                let row = owner.binding.owner();
                OwnedCacheDirectory::open(data, &owner.root).ok()?;
                (!owner.binding.is_revoked()).then(|| FolderChoice {
                    account_id: row.account_id.clone(),
                    name: row
                        .label
                        .clone()
                        .filter(|label| !label.is_empty())
                        .unwrap_or_else(|| row.plugin_id.clone()),
                })
            })
            .collect();
        Ok((usage, folders))
    }

    fn extra_usage(
        &self,
        conn: &Connection,
        owners: &BTreeMap<String, CacheAccount>,
        caller: Option<&CancellationToken>,
    ) -> Result<u64> {
        let mut indexed = conn
            .prepare_cached("SELECT EXISTS(SELECT 1 FROM media_file WHERE path=?1)")
            .map_err(ch_db::Error::from)?;
        let mut remaining = MAX_EXTRA_ENTRIES;
        let mut total = 0u64;
        for owner in owners.values() {
            if owner.binding.owner().plugin_id != "telegram" || !self.bundled(owner) {
                continue;
            }
            self.check()?;
            if caller.is_some_and(CancellationToken::is_cancelled) {
                return Err(Failure::Unavailable);
            }
            if !owner.valid(conn)? {
                return Err(Failure::Conflict);
            }
            let producer = owner.root.join("telegram-media");
            let Ok(directory) = OwnedCacheDirectory::open(self.core.data_dir(), &producer) else {
                continue;
            };
            let Ok(entries) = directory.private_entries() else {
                continue;
            };
            let mut account_bytes = 0u64;
            let mut seen = BTreeSet::new();
            let mut complete = true;
            for entry in entries {
                if self.stop.is_cancelled() || caller.is_some_and(CancellationToken::is_cancelled) {
                    return Err(Failure::Unavailable);
                }
                if owner.binding.is_revoked() {
                    return Err(Failure::Conflict);
                }
                let Some(next) = remaining.checked_sub(1) else {
                    // Keep the indexed totals when the optional scan cannot finish.
                    return Ok(0);
                };
                remaining = next;
                let Ok(basename) = entry else {
                    complete = false;
                    break;
                };
                if !basename.to_str().is_some_and(telegram_cache_name) {
                    continue;
                }
                let path = producer.join(&basename);
                let Some(path) = path.to_str() else { continue };
                if indexed
                    .query_row([path], |row| row.get::<_, bool>(0))
                    .map_err(ch_db::Error::from)?
                {
                    continue;
                }
                if let Ok((identity, bytes)) = directory.private_file_usage(&basename)
                    && seen.insert(identity)
                {
                    account_bytes = account_bytes.saturating_add(bytes);
                }
            }
            if !owner.valid(conn)? {
                return Err(Failure::Conflict);
            }
            if complete && directory.check_private().is_ok() && self.bundled(owner) {
                total = total.saturating_add(account_bytes);
            }
        }
        self.check()?;
        if caller.is_some_and(CancellationToken::is_cancelled) {
            return Err(Failure::Unavailable);
        }
        Ok(total)
    }

    fn apply(
        &self,
        db: &Db,
        owners: &BTreeMap<String, CacheAccount>,
        operation: Operation,
        caller: Option<&CancellationToken>,
        guards: ProducerGuards,
        changed: &mut BTreeSet<String>,
    ) -> Result<(Value, bool)> {
        let mut recovery_retry = false;
        if !matches!(operation, Operation::Read) {
            recovery_retry = self.recover(db, owners, caller, guards, changed)?;
        }
        if let Operation::Enforce = operation {
            let cap = u64::from(preferences::media_cache_mib(db.conn())?) * MIB;
            let cap_retry =
                cap != 0 && (!guards.downloads || self.evict(db, owners, cap, changed)?);
            return Ok((Value::Null, recovery_retry || cap_retry));
        }
        let remaining = if let Operation::Clear(category) = operation {
            if !guards.allows(category) {
                return Err(Failure::Conflict);
            }
            self.clear_category(db, owners, category, caller, changed)?
        } else {
            0
        };
        let (usage, folders) = self.usage(db.conn(), owners, caller)?;
        Ok((usage.view(folders, remaining), false))
    }

    fn recover(
        &self,
        db: &Db,
        owners: &BTreeMap<String, CacheAccount>,
        caller: Option<&CancellationToken>,
        guards: ProducerGuards,
        changed: &mut BTreeSet<String>,
    ) -> Result<bool> {
        const NEXT_PREFIX: &str = "app.cache.eviction.v1;";
        let queued = db
            .conn()
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM settings WHERE key>?1 AND key<?2)",
                params![EVICTION_KEY_PREFIX, NEXT_PREFIX],
                |row| row.get::<_, bool>(0),
            )
            .map_err(ch_db::Error::from)?;
        if !queued {
            return Ok(false);
        }

        let _durable = DurableWrites::new(db.conn())?;
        let mut pages = CachePages::new(self.core.data_dir(), owners, None);
        pages.pending_only = true;
        let mut retry = false;
        while self.check().is_ok() && !caller.is_some_and(CancellationToken::is_cancelled) {
            let Some(entries) = pages.next(db.conn())? else {
                break;
            };
            for entry in entries {
                let owner = owners.get(&entry.account).ok_or(Failure::Internal)?;
                if self.bundled(owner)
                    && (!guards.allows(entry.category)
                        || !self.remove_entry(db, owner, &entry, caller, None, changed)?)
                {
                    retry = true;
                }
            }
        }
        Ok(retry)
    }

    fn bundled(&self, owner: &CacheAccount) -> bool {
        self.core
            .host()
            .bundled_cache_writer(&owner.binding.owner().plugin_id)
    }

    fn clear_category(
        &self,
        db: &Db,
        owners: &BTreeMap<String, CacheAccount>,
        category: Category,
        caller: Option<&CancellationToken>,
        changed: &mut BTreeSet<String>,
    ) -> Result<usize> {
        let _durable = DurableWrites::new(db.conn())?;
        let mut pages = CachePages::new(self.core.data_dir(), owners, Some(category));
        let mut remaining = 0;
        while self.check().is_ok() && !caller.is_some_and(CancellationToken::is_cancelled) {
            let Some(entries) = pages.next(db.conn())? else {
                break;
            };
            for entry in entries {
                let owner = owners.get(&entry.account).ok_or(Failure::Internal)?;
                if entry.pending.is_some()
                    || !self.remove_entry(db, owner, &entry, caller, None, changed)?
                {
                    remaining += 1;
                }
            }
        }
        Ok(remaining)
    }

    fn evict(
        &self,
        db: &Db,
        owners: &BTreeMap<String, CacheAccount>,
        cap: u64,
        changed: &mut BTreeSet<String>,
    ) -> Result<bool> {
        let _durable = DurableWrites::new(db.conn())?;
        let eligible: BTreeSet<_> = owners
            .iter()
            .filter(|(_, owner)| self.bundled(owner))
            .map(|(id, _)| id)
            .collect();
        let mut pages = CachePages::new(self.core.data_dir(), owners, Some(Category::Downloads));
        pages.proven_only = true;
        let mut total = 0_u64;
        // The index age may reflect message updates, so compare actual file
        // modification times. Keep only the oldest page across all accounts.
        // Another pass can pick up the next page after these deletions commit.
        let mut oldest = BTreeMap::new();
        while let Some(entries) = pages.next(db.conn())? {
            self.check()?;
            for entry in entries {
                if !eligible.contains(&entry.account) {
                    continue;
                }
                if entry.pending.is_some() || !entry.proven {
                    continue;
                }
                let Some(time) = entry.age() else {
                    continue;
                };
                total = total.saturating_add(entry.bytes());
                let key = (time, entry.path.clone());
                if oldest.len() < PAGE_SIZE
                    || oldest.last_key_value().is_some_and(|(last, _)| &key < last)
                {
                    oldest.insert(key, entry);
                    if oldest.len() > PAGE_SIZE {
                        oldest.pop_last();
                    }
                }
            }
        }
        for (_, entry) in oldest {
            let owner = owners.get(&entry.account).ok_or(Failure::Internal)?;
            if total <= cap || !self.remove_entry(db, owner, &entry, None, Some(cap), changed)? {
                break;
            }
            total -= entry.bytes();
        }
        Ok(total > cap)
    }

    fn remove_entry(
        &self,
        db: &Db,
        owner: &CacheAccount,
        entry: &Entry,
        caller: Option<&CancellationToken>,
        cap: Option<u64>,
        changed: &mut BTreeSet<String>,
    ) -> Result<bool> {
        let permitted = || {
            self.check().is_ok()
                && !caller.is_some_and(CancellationToken::is_cancelled)
                && self.bundled(owner)
                && self
                    .core
                    .stage_mutations()
                    .check_binding(&owner.binding)
                    .is_ok()
        };
        if !permitted() {
            return Ok(false);
        }
        let data = self.core.data_dir();
        let path = Path::new(&entry.path);
        let source = match CacheFile::open_managed(data, path) {
            Ok(file) => Some(file),
            Err(CacheFileError::Missing) => None,
            Err(_) => return Ok(false),
        };
        let key = entry.key();
        let record = if let Some(pending) = &entry.pending {
            let Ok(record) = serde_json::from_str::<Eviction>(pending) else {
                return Ok(false);
            };
            if !record.matches(owner, &entry.kind, entry.message) {
                return Ok(false);
            }
            record
        } else {
            let tx = db.transaction()?;
            if !permitted() || !exact_index(&tx, owner, entry, cap)? {
                return Ok(false);
            }
            let Some(source) = &source else {
                if !matches!(
                    CacheFile::open_managed(data, path),
                    Err(CacheFileError::Missing)
                ) {
                    return Ok(false);
                }
                detach(&tx, entry)?;
                ch_db::delete_media_file(&tx, &entry.path)?;
                ch_db::delete_setting(&tx, &Provenance::key(&entry.path))?;
                tx.commit().map_err(ch_db::Error::from)?;
                changed.insert(entry.account.clone());
                return Ok(true);
            };
            let stamp = source.cache_stamp().0;
            if cap.is_some()
                && !ch_db::get_setting::<Provenance>(&tx, &Provenance::key(&entry.path))?
                    .is_some_and(|proof| {
                        proof.matches(owner.binding.owner(), &entry.kind, entry.message, stamp)
                    })
            {
                return Ok(false);
            }
            if entry.file.is_none_or(|(original, _, _)| original != stamp)
                || source.lock_exclusive().is_err()
            {
                return Ok(false);
            }
            let mut random = [0_u8; 16];
            getrandom::fill(&mut random).map_err(|_| Failure::Internal)?;
            let token: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
            let Ok(quarantine) = CacheQuarantine::open(data, path, &token, true) else {
                return Ok(false);
            };
            if quarantine.sync().is_err() {
                return Ok(false);
            }
            let row = owner.binding.owner();
            let record = Eviction {
                plugin: row.plugin_id.clone(),
                owner_created_at: row.created_at,
                kind: entry.kind.clone(),
                message: entry.message,
                stamp,
                token,
                directories: quarantine.identity(),
            };
            detach(&tx, entry)?;
            ch_db::set_setting(&tx, &key, &record)?;
            // This exact reference detach and original file proof survive a
            // failed rename, unlink or final index update.
            tx.commit().map_err(ch_db::Error::from)?;
            changed.insert(entry.account.clone());
            record
        };
        let Ok(quarantine) = CacheQuarantine::open(data, path, &record.token, false) else {
            return Ok(false);
        };
        if quarantine.identity() != record.directories {
            return Ok(false);
        }
        let tx = db.transaction()?;
        if !permitted() || !exact_index(&tx, owner, entry, cap)? {
            return Ok(false);
        }
        let file = match quarantine.file(data) {
            Ok(file) if record.stamp.same_after_rename(file.cache_stamp().0) => {
                if file.lock_exclusive().is_err() {
                    return Ok(false);
                }
                Some(file)
            }
            Ok(_) | Err(CacheFileError::UnsafeFile | CacheFileError::Changed) => {
                if quarantine.restore().is_ok() {
                    changed.insert(entry.account.clone());
                }
                return Ok(false);
            }
            Err(CacheFileError::Missing) => {
                if let Some(source) = &source {
                    if !record.stamp.same_after_rename(source.cache_stamp().0)
                        || source.lock_exclusive().is_err()
                    {
                        return Ok(false);
                    }
                    let Ok(moved) = quarantine.stage(data, source) else {
                        return Ok(false);
                    };
                    Some(moved)
                } else {
                    None
                }
            }
            Err(_) => return Ok(false),
        };
        if !permitted() {
            return Ok(false);
        }
        let settled = match &file {
            Some(file) => quarantine.remove(file, record.stamp),
            None => quarantine.sync(),
        };
        if settled.is_err() {
            return Ok(false);
        }
        if !matches!(
            CacheFile::open_managed(data, path),
            Err(CacheFileError::Missing)
        ) {
            return Ok(false);
        }
        ch_db::delete_media_file(&tx, &entry.path)?;
        ch_db::delete_setting(&tx, &key)?;
        ch_db::delete_setting(&tx, &Provenance::key(&entry.path))?;
        tx.commit().map_err(ch_db::Error::from)?;
        changed.insert(entry.account.clone());
        Ok(true)
    }
}

fn exact_index(
    conn: &Connection,
    owner: &CacheAccount,
    entry: &Entry,
    cap: Option<u64>,
) -> Result<bool> {
    if !owner.valid(conn)? {
        return Ok(false);
    }
    if let Some(cap) = cap
        && u64::from(preferences::media_cache_mib(conn)?) * MIB != cap
    {
        return Ok(false);
    }
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM media_file WHERE path=?1 AND account_id=?2 AND kind=?3 AND message_id IS ?4)",
        params![entry.path, entry.account, entry.kind, entry.message], |row| row.get::<_, bool>(0),
    ).map_err(ch_db::Error::from)?)
}

struct DurableWrites<'a>(&'a Connection, i64);

impl<'a> DurableWrites<'a> {
    fn new(conn: &'a Connection) -> Result<Self> {
        let previous = conn
            .pragma_query_value(None, "synchronous", |row| row.get::<_, i64>(0))
            .map_err(ch_db::Error::from)?;
        if previous < 2 {
            conn.pragma_update(None, "synchronous", 2)
                .map_err(ch_db::Error::from)?;
        }
        Ok(Self(conn, previous))
    }
}

impl Drop for DurableWrites<'_> {
    fn drop(&mut self) {
        if self.1 < 2 {
            let _ = self.0.pragma_update(None, "synchronous", self.1);
        }
    }
}

fn detach(conn: &Connection, entry: &Entry) -> Result<()> {
    if matches!(entry.kind.as_str(), "full" | "thumb")
        && let Some(message) = entry.message
        && let Some(mut row) = ch_db::get_message_by_id(conn, message)?
        && ch_db::get_conversation_by_id(conn, row.conversation_id)?
            .is_some_and(|chat| chat.account_id == entry.account)
        && let Some(media) = row.media.as_mut()
    {
        let value = if entry.kind == "full" {
            &mut media.path
        } else {
            &mut media.thumb_path
        };
        if value.as_deref() == Some(&entry.path) {
            *value = None;
            ch_db::update_message(conn, &row)?;
        }
    }
    if entry.category == Category::ProfilePhotos {
        detach_avatars(
            conn,
            "SELECT id FROM conversation WHERE account_id=?1 AND avatar_path=?2
             AND (?3 IS NULL OR id>?3) ORDER BY id LIMIT ?4",
            entry,
            |id| {
                if let Some(mut chat) = ch_db::get_conversation_by_id(conn, id)? {
                    chat.avatar_path = None;
                    ch_db::update_conversation(conn, &chat)?;
                }
                Ok(())
            },
        )?;
        detach_avatars(
            conn,
            "SELECT id FROM platform_handle WHERE account_id=?1 AND avatar_path=?2
             AND (?3 IS NULL OR id>?3) ORDER BY id LIMIT ?4",
            entry,
            |id| {
                ch_db::set_handle_avatar(conn, id, None)?;
                Ok(())
            },
        )?;
    }
    Ok(())
}

fn detach_avatars(
    conn: &Connection,
    sql: &str,
    entry: &Entry,
    mut detach: impl FnMut(i64) -> Result<()>,
) -> Result<()> {
    let mut stmt = conn.prepare_cached(sql).map_err(ch_db::Error::from)?;
    let mut after = None;
    loop {
        let ids = stmt
            .query_map(
                params![entry.account, entry.path, after, PAGE_SIZE as i64],
                |row| row.get::<_, i64>(0),
            )
            .map_err(ch_db::Error::from)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(ch_db::Error::from)?;
        for &id in &ids {
            detach(id)?;
        }
        if ids.len() < PAGE_SIZE {
            return Ok(());
        }
        after = ids.last().copied();
    }
}

#[doc(hidden)]
pub struct CacheFolder {
    folder: OwnedCacheDirectory,
    path: PathBuf,
    binding: AccountStorageBinding,
    _directory: DirectoryLifetime,
}

impl App {
    pub(crate) async fn cache_usage(
        &self,
        category: Option<Category>,
        caller: CancellationToken,
    ) -> Result<Value> {
        let operation = category.map_or(Operation::Read, Operation::Clear);
        self.cache_storage
            .work(operation, Some(caller), &self.media.downloads)
            .await
            .map(|(view, _)| view)
    }

    #[doc(hidden)]
    pub async fn capture_cache_folder(&self, account_id: &str) -> Option<CacheFolder> {
        let _privacy = self.app_lock.access().await.ok()?;
        if !ch_protocol::common::is_valid_id(account_id) {
            return None;
        }
        let binding = self
            .core
            .accounts()
            .storage_binding_for(account_id)
            .await
            .ok()?;
        producer_dir(&binding.owner().plugin_id)?;
        let path = self.core.host().config().cache_dir(account_id);
        let service = self.cache_storage.clone();
        tokio::task::spawn_blocking(move || {
            service.check().ok()?;
            let folder = OwnedCacheDirectory::open(service.core.data_dir(), &path).ok()?;
            (!binding.is_revoked()).then(|| CacheFolder {
                folder,
                path,
                binding,
                _directory: service.directory.clone(),
            })
        })
        .await
        .ok()
        .flatten()
    }

    #[doc(hidden)]
    pub fn show_cache_folder(&self, folder: &CacheFolder, show: impl FnOnce(&Path)) -> bool {
        if !Arc::ptr_eq(&self._lock, &folder._directory.0)
            || self.app_lock.is_locked()
            || self.cache_storage.check().is_err()
            || folder.binding.is_revoked()
            || folder.folder.check_current().is_err()
        {
            return false;
        }
        show(&folder.path);
        true
    }
}

#[cfg(test)]
#[path = "cache_storage_tests.rs"]
mod tests;
