//! ADR0072 original supporting read. No mutation receipt, DB writer or upload grant.
#![allow(missing_docs)]
use super::*;
use crate::runtime::AccountStorageObservation;

/// The consumer passes its actual admitted job (and keeps its own clone through
/// byte IO). Host clones this SAME allocation through write and actual settlement.
pub type ProfilePhotoWorkOwner = Arc<dyn Send + Sync>;
const METHOD: &str = "profile.photos";

// Permanent vetoes close A–B–A changes even between periodic/read checkpoints.
// Entries retain only one cancellation token per observed original account.
#[derive(Default)]
pub(super) struct Epochs(Mutex<HashMap<(String, String), CancellationToken>>);
impl Epochs {
    pub(super) fn capture(&self, plugin: &str, account: &str) -> CancellationToken {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .entry((plugin.into(), account.into()))
            .or_default()
            .clone()
    }
    pub(super) fn invalidate(&self, plugin: &str, account: Option<&str>) {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .retain(|(p, a), token| {
                let keep = p != plugin || account.is_some_and(|account| a != account);
                if !keep {
                    token.cancel();
                }
                keep
            });
    }
}
pub(super) fn same_negotiation(a: &PluginState, b: &PluginState) -> bool {
    a == b
        && match (a, b) {
            (
                PluginState::Running {
                    capabilities: a, ..
                },
                PluginState::Running {
                    capabilities: b, ..
                },
            ) => Arc::ptr_eq(a, b),
            _ => true,
        }
}
pub(super) fn identity_changed(a: &AccountInfo, b: &AccountInfo) -> bool {
    a.me.as_ref().map(|m| &m.id) != b.me.as_ref().map(|m| &m.id)
        || a.wanted != b.wanted
        || a.phase != b.phase
        || a.reconnecting != b.reconnecting
        || a.state != b.state
}

/// Lease-free producer/storage/run/self/negotiation evidence. Capture before the
/// original profile/contact observation; mint a purpose proof only in its successful
/// projection. Target/source authority remains the consumer's independent duty.
pub struct ProfilePhotoOrigin {
    connection: std::sync::Weak<Conn>,
    producer: super::super::NativeProducer,
    storage: AccountStorageObservation,
    self_id: String,
    support: Support,
    epoch: CancellationToken,
}
impl ProfilePhotoOrigin {
    pub fn account_id(&self) -> &str {
        self.producer.account()
    }
    pub fn self_id(&self) -> &str {
        &self.self_id
    }
    pub fn storage(&self) -> &AccountStorageObservation {
        &self.storage
    }
    pub fn is_current(&self) -> bool {
        self.connection
            .upgrade()
            .is_some_and(|conn| self.current(&conn))
    }
    fn detached(&self) -> Self {
        Self {
            connection: self.connection.clone(),
            producer: self.producer.clone(),
            storage: self.storage.clone(),
            self_id: self.self_id.clone(),
            support: self.support.clone(),
            epoch: self.epoch.clone(),
        }
    }
    fn current(&self, conn: &Conn) -> bool {
        !self.epoch.is_cancelled()
            && self.producer.live()
            && !self.storage.is_revoked()
            && self.producer.same_connection(&conn.producer)
            && conn.initialized.load(Ordering::Acquire)
            && conn.profile_photo_support_raw.load(Ordering::Acquire)
            && conn
                .origins
                .as_ref()
                .and_then(|v| v.freeze(self.account_id()))
                .is_some_and(|v| v.same(&self.producer.origin()))
            && conn.registry.upgrade().is_some_and(|registry| {
                let state = registry.lock();
                state.get(self.producer.plugin()).is_some_and(|entry| {
                    self.support.state_matches(&entry.state)
                        && entry.info.manifest.as_ref() == Some(&self.support.manifest)
                        && entry.accounts.get(self.account_id()).is_some_and(|record| {
                            record.same_storage(&self.storage)
                                && record.info.wanted
                                && !record.info.reconnecting
                                && record.info.state == AccountState::Connected
                                && record.info.phase == AccountPhase::Running
                                && record
                                    .info
                                    .me
                                    .as_ref()
                                    .is_some_and(|me| me.id == self.self_id)
                        })
                })
            })
    }
}
/// Exact correlated zero/one-path response. The private path is untrusted until
/// the consumer checks source authority and performs anchored account-cache IO.
/// Keep this object through adoption; it retains the actual original App job.
pub struct ProfilePhotoRead {
    origin: ProfilePhotoOrigin,
    user_id: String,
    path: Option<std::path::PathBuf>,
    deadline: Instant,
    cancel: CancellationToken,
    lineage: Arc<ReadLineage>,
    _actual: ProfilePhotoWorkOwner,
}
/// Metadata-only installed-session control. Creating this from a genuine read
/// grants no file permission; the consumer installs it only after bounded cache
/// IO. Admission expiry alone does not revoke already installed byte sessions.
#[derive(Clone)]
pub struct ProfilePhotoAuthority {
    origin: Arc<ProfilePhotoOrigin>,
    cancel: CancellationToken,
    lineage: Arc<ReadLineage>,
}
impl ProfilePhotoAuthority {
    pub fn origin(&self) -> &ProfilePhotoOrigin {
        &self.origin
    }
    pub fn is_current(&self) -> bool {
        !self.cancel.is_cancelled()
            && !self.lineage.collision.is_cancelled()
            && self.origin.is_current()
    }
}
impl ProfilePhotoRead {
    /// Retain this metadata check in the installed purpose target, then drop the
    /// read after actual file/adoption work to release the original metadata job.
    pub fn authority(&self) -> ProfilePhotoAuthority {
        ProfilePhotoAuthority {
            origin: Arc::new(self.origin.detached()),
            cancel: self.cancel.clone(),
            lineage: self.lineage.clone(),
        }
    }
    pub fn origin(&self) -> &ProfilePhotoOrigin {
        &self.origin
    }
    pub fn user_id(&self) -> &str {
        &self.user_id
    }
    pub fn path(&self) -> Option<&std::path::Path> {
        self.path.as_deref()
    }
    pub fn expires_at(&self) -> Instant {
        self.deadline
    }
    pub fn is_current(&self) -> bool {
        !self.cancel.is_cancelled()
            && !self.lineage.collision.is_cancelled()
            && Instant::now() < self.deadline
            && self.origin.is_current()
    }
}
pub(super) struct ReadLineage {
    collision: CancellationToken,
}
#[derive(Clone, PartialEq)]
struct Support {
    manifest: ch_protocol::manifest::Manifest,
    api: String,
    version: Option<String>,
    capabilities: ch_protocol::Capabilities,
    method: ch_protocol::MethodInfo,
}
fn declared(api: &str, caps: &ch_protocol::Capabilities) -> bool {
    ch_protocol::ApiVersion::parse(api).is_ok_and(|v| v.major == 1)
        && matches!(caps.get(METHOD), Some(ch_protocol::Flag::Bool(true)))
}
impl Support {
    fn capture(supervisor: &Supervisor, conn: &Conn) -> Option<Self> {
        if !conn.initialized.load(Ordering::Acquire)
            || !conn.profile_photo_support_raw.load(Ordering::Acquire)
        {
            return None;
        }
        let manifest = supervisor.info.manifest.as_ref()?;
        let PluginState::Running {
            api_version,
            plugin_version,
            capabilities,
        } = supervisor.registry.plugin_state(&conn.plugin_id)?
        else {
            return None;
        };
        if !declared(&manifest.api_version, &capabilities) || !declared(&api_version, &capabilities)
        {
            return None;
        }
        let method = *ch_protocol::method(METHOD)?;
        if method.direction != ch_protocol::CallDirection::CoreToPlugin
            || method.capability != Some(METHOD)
            || method.timeout_seconds != 60
            || method.progress
            || method.schema != "contacts.json"
            || !method.gated_params.is_empty()
        {
            return None;
        }
        Some(Self {
            manifest: manifest.clone(),
            api: api_version,
            version: plugin_version,
            capabilities: (*capabilities).clone(),
            method,
        })
    }
    fn state_matches(&self, state: &PluginState) -> bool {
        matches!(state,PluginState::Running {api_version,plugin_version,capabilities}
            if api_version==&self.api && plugin_version==&self.version && capabilities.as_ref()==&self.capabilities)
    }
}
pub(crate) enum Input {
    Capture {
        producer: super::super::NativeProducer,
        storage: Box<AccountStorageObservation>,
    },
    Read {
        origin: Box<ProfilePhotoOrigin>,
        user_id: String,
        deadline: Instant,
    },
}
impl Input {
    pub(crate) fn plugin(&self) -> &str {
        match self {
            Self::Capture { producer, .. } => producer.plugin(),
            Self::Read { origin, .. } => origin.producer.plugin(),
        }
    }
    pub(crate) fn read(origin: &ProfilePhotoOrigin, user_id: String, deadline: Instant) -> Self {
        Self::Read {
            origin: Box::new(origin.detached()),
            user_id,
            deadline,
        }
    }
}
pub(crate) enum Output {
    Origin(Box<ProfilePhotoOrigin>),
    Read(Box<ProfilePhotoRead>),
}
pub(crate) struct Call {
    pub input: Input,
    pub cancel: CancellationToken,
    pub actual: Option<ProfilePhotoWorkOwner>,
    pub reply: oneshot::Sender<Result<Output, HostError>>,
}
struct Work {
    input: Option<Input>,
    actual: Option<ProfilePhotoWorkOwner>,
    reply: Option<oneshot::Sender<Result<Output, HostError>>>,
}
pub(super) struct Record {
    connection: Arc<Conn>,
    id: i64,
    cancel: CancellationToken,
    deadline: Instant,
    finished: CancellationToken,
    published: AtomicBool,
    publication: Mutex<()>,
    retained: AtomicBool,
    work: Mutex<Work>,
}
impl Record {
    fn lock(&self) -> std::sync::MutexGuard<'_, Work> {
        self.work
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
    pub(super) fn retain(&self) {
        // Extraction under the same Work lock transfers cancellation into the
        // genuine read/authority. A stale deadline branch must not revoke that
        // settled result after finish has already claimed input.
        let mut work = self.lock();
        if work.input.is_none() {
            return;
        }
        self.retained.store(true, Ordering::Release);
        self.cancel.cancel();
        if let Some(reply) = work.reply.take() {
            let _ = reply.send(Err(unavailable()));
        }
    }
    pub(super) fn process_exited(&self) {
        self.retain();
        self.finish(None);
    }
    fn live(&self) -> bool {
        !self.cancel.is_cancelled()
            && Instant::now() < self.deadline
            && matches!(self.lock().input.as_ref(),Some(Input::Read {origin,..}) if origin.current(&self.connection))
    }
    fn finish(&self, raw: Option<&[u8]>) {
        let live = self.live() && self.published.load(Ordering::Acquire);
        let (input, actual, reply) = {
            let mut work = self.lock();
            let Some(input) = work.input.take() else {
                return;
            };
            (input, work.actual.take(), work.reply.take())
        };
        let result = (|| {
            if !live {
                return Err(unavailable());
            }
            let Input::Read {
                origin, user_id, ..
            } = input
            else {
                return Err(unavailable());
            };
            let path = decode_response(raw.ok_or_else(unavailable)?, self.id)
                .ok_or_else(unavailable)??;
            let lineage = Arc::new(ReadLineage {
                collision: CancellationToken::new(),
            });
            let mut reads = self.connection.profile_photo_reads();
            reads.retain(|_, r| r.strong_count() > 0);
            if reads.len() >= 128 {
                return Err(unavailable());
            }
            reads.insert(self.id, Arc::downgrade(&lineage));
            drop(reads);
            let value = ProfilePhotoRead {
                origin: *origin,
                user_id,
                path: path.map(Into::into),
                deadline: self.deadline,
                cancel: self.cancel.clone(),
                lineage,
                _actual: actual.ok_or_else(unavailable)?,
            };
            if !value.is_current() {
                return Err(unavailable());
            }
            Ok(Output::Read(Box::new(value)))
        })();
        self.connection.profile_photos().remove(&self.id);
        self.finished.cancel();
        if let Some(reply) = reply {
            let _ = reply.send(result);
        }
    }
}
impl FramePublication for Record {
    fn publication_gate(&self) -> Option<&Mutex<()>> {
        Some(&self.publication)
    }
    fn admit(&self) -> bool {
        let live = self.live();
        let mut pending = self.connection.pending();
        let same=pending.get(&self.id).is_some_and(|p|p.method==METHOD && matches!(&p.kind,PendingKind::ProfilePhotos(record) if std::ptr::eq(record.as_ref(),self)));
        if live && same && !self.cancel.is_cancelled() && Instant::now() < self.deadline {
            return true;
        }
        if same {
            pending.remove(&self.id);
        }
        drop(pending);
        self.retain();
        self.finish(None);
        false
    }
    fn published(&self) {
        self.published.store(true, Ordering::Release);
    }
}
fn unavailable() -> HostError {
    HostError::code(ErrorCode::Unavailable, "original profile photo unavailable")
}
fn positive(id: &str) -> bool {
    id.parse::<i64>()
        .is_ok_and(|n| n > 0 && n.to_string() == id)
}

// Validate original spans, exact envelope/result and the existing strict known
// error pair BEFORE generic serde filtering. A refusal is sanitized read failure.
fn decode_response(raw: &[u8], id: i64) -> Option<Result<Option<String>, HostError>> {
    let fields = photo_raw::members(raw)?;
    if !photo_raw::unique(raw) || fields.len() != 3 {
        return None;
    }
    let get = |key: &str| fields.iter().find(|(k, _)| k == key).map(|(_, v)| *v);
    if serde_json::from_slice::<String>(get("jsonrpc")?).ok()? != "2.0"
        || serde_json::from_slice::<i64>(get("id")?).ok()? != id
    {
        return None;
    }
    if let Some(error) = get("error") {
        if raw.len() > 8192 || error.len() > 4096 {
            return None;
        }
        let fields = photo_raw::members(error)?;
        if fields.len() != 3
            || fields
                .iter()
                .any(|(k, _)| !matches!(k.as_str(), "code" | "message" | "data"))
        {
            return None;
        }
        let get = |key: &str| fields.iter().find(|(k, _)| k == key).map(|(_, v)| *v);
        let numeric = serde_json::from_slice::<i64>(get("code")?).ok()?;
        let _: String = serde_json::from_slice(get("message")?).ok()?;
        let data = photo_raw::members(get("data")?)?;
        let code: ErrorCode =
            serde_json::from_slice(data.iter().find(|(k, _)| k == "code")?.1).ok()?;
        let error: ErrorObject = serde_json::from_slice(error).ok()?;
        if !code.is_known() || code != error.code() || numeric != code.numeric() {
            return None;
        }
        return Some(Err(unavailable()));
    }
    let result = get("result")?;
    if raw.len() > 20480 || result.len() > 16384 {
        return None;
    }
    let fields = photo_raw::members(result)?;
    if fields.len() != 1 || fields[0].0 != "paths" {
        return None;
    }
    let paths: Vec<String> = serde_json::from_slice(fields[0].1).ok()?;
    if paths.len() > 1
        || paths
            .iter()
            .any(|p| p.trim().is_empty() || p.len() > 8192 || p.contains('\0'))
    {
        return None;
    }
    Some(Ok(paths.into_iter().next()))
}

pub(super) fn publish(supervisor: &Supervisor, conn: &Arc<Conn>, call: Call) {
    let Call {
        input,
        cancel,
        actual,
        reply,
    } = call;
    if let Input::Capture { producer, storage } = input {
        let captured = (|| {
            let support = Support::capture(supervisor, conn).ok_or_else(unavailable)?;
            let self_id = storage
                .owner()
                .me_user_id
                .clone()
                .filter(|v| positive(v))
                .ok_or_else(unavailable)?;
            let epoch = supervisor
                .registry
                .profile_photo_epochs
                .capture(producer.plugin(), producer.account());
            let origin = ProfilePhotoOrigin {
                connection: Arc::downgrade(conn),
                producer,
                storage: *storage,
                self_id,
                support,
                epoch,
            };
            if cancel.is_cancelled() || !origin.current(conn) {
                return Err(unavailable());
            }
            Ok(Output::Origin(Box::new(origin)))
        })();
        let _ = reply.send(captured);
        return;
    }
    let prepared = (|| {
        let Input::Read {
            origin,
            user_id,
            deadline,
        } = &input
        else {
            return Err(unavailable());
        };
        if actual.is_none()
            || cancel.is_cancelled()
            || Instant::now() >= *deadline
            || !positive(user_id)
            || !origin.current(conn)
            || Support::capture(supervisor, conn).as_ref() != Some(&origin.support)
            || conn.leaves().len() + conn.own_profiles().len() + conn.pinned_orders().len() + conn.folder_rule_jobs().len() + conn.sign_out_jobs().len() + conn.profile_photos().len()
                + conn.clears().len()
                + conn.joins().len()
                + conn.creations().len()
                >= 4
        {
            return Err(unavailable());
        }
        let id = NEXT_REQUEST_ID.fetch_add(1, Ordering::Relaxed);
        if id <= 0 {
            return Err(unavailable());
        }
        let timeout = supervisor
            .config
            .request_timeout(METHOD)
            .min(deadline.saturating_duration_since(Instant::now()));
        let deadline = (*deadline).min(Instant::now() + timeout);
        let frame = encode(&Request::new(
            id,
            METHOD,
            serde_json::json!({"account_id":origin.account_id(),"user_id":user_id,"limit":1}),
        ))
        .map_err(|_| unavailable())?;
        Ok((id, deadline, timeout, frame))
    })();
    let (id, deadline, timeout, frame) = match prepared {
        Ok(v) => v,
        Err(error) => {
            let _ = reply.send(Err(error));
            return;
        }
    };
    let writer_owner = actual
        .as_ref()
        .expect("checked actual original work")
        .clone();
    let original_owner = match &input {
        Input::Read { origin, .. } => origin.detached(),
        _ => unreachable!("prepared original read"),
    };
    let record = Arc::new(Record {
        connection: conn.clone(),
        id,
        cancel: cancel.clone(),
        deadline,
        finished: CancellationToken::new(),
        published: AtomicBool::new(false),
        publication: Mutex::new(()),
        retained: AtomicBool::new(false),
        work: Mutex::new(Work {
            input: Some(input),
            actual,
            reply: Some(reply),
        }),
    });
    let (tx, _) = oneshot::channel();
    let mut pending = conn.pending();
    conn.profile_photos().insert(id, record.clone());
    pending.insert(
        id,
        Pending {
            owner: PendingOwner::default(),
            kind: PendingKind::ProfilePhotos(record.clone()),
            method: METHOD,
            deadline,
            timeout,
            reply: tx,
            _done: None,
        },
    );
    if cancel.is_cancelled()
        || Instant::now() >= deadline
        || !conn.send_owned_frame(frame, writer_owner, record.clone())
    {
        pending.remove(&id);
        drop(pending);
        record.retain();
        record.finish(None);
        return;
    }
    drop(pending);
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_millis(100));
        loop {
            tokio::select! {
                _=cancel.cancelled()=>break,
                _=tokio::time::sleep_until(tokio::time::Instant::from_std(deadline))=>break,
                _=record.finished.cancelled()=>return,
                _=tick.tick()=>if !original_owner.is_current() {break;},
            }
        }
        record.retain();
        record.connection.send_cancel(id);
    });
}

pub(super) fn observe_initialize(conn: &Conn, raw: &[u8]) {
    let valid = (|| {
        let fields = photo_raw::members(raw)?;
        let get = |key: &str| fields.iter().find(|(k, _)| k == key).map(|(_, v)| *v);
        let id = serde_json::from_slice::<i64>(get("id")?).ok()?;
        if !matches!(
            conn.pending().get(&id).map(|p| &p.kind),
            Some(PendingKind::Initialize)
        ) || fields.len() != 3
            || !photo_raw::unique(raw)
            || serde_json::from_slice::<String>(get("jsonrpc")?).ok()? != "2.0"
        {
            return None;
        }
        let result: Value = serde_json::from_slice(get("result")?).ok()?;
        let caps: ch_protocol::Capabilities =
            serde_json::from_value(result.get("capabilities")?.clone()).ok()?;
        declared(result.get("api_version")?.as_str()?, &caps).then_some(())
    })()
    .is_some();
    if valid {
        conn.profile_photo_support_raw
            .store(true, Ordering::Release);
    }
}
/// Every retained family is scanned by the real reader before projection; do
/// not short-circuit sibling scanners when this family recognizes a candidate.
pub(super) fn observe_response(conn: &Arc<Conn>, raw: &[u8]) -> bool {
    let Some(fields) = photo_raw::members(raw) else {
        return false;
    };
    let ids: std::collections::BTreeSet<_> = fields
        .iter()
        .filter(|(k, _)| k == "id")
        .filter_map(|(_, v)| photo_raw::id_candidate(v))
        .collect();
    if clear_history::independent_request(raw, &fields) {
        return false;
    }
    {
        let mut reads = conn.profile_photo_reads();
        reads.retain(|_, r| r.strong_count() > 0);
        for id in &ids {
            if let Some(read) = reads.get(id).and_then(std::sync::Weak::upgrade) {
                read.collision.cancel();
            }
        }
    }
    let records: Vec<_> = {
        let work = conn.profile_photos();
        ids.iter().filter_map(|id| work.get(id).cloned()).collect()
    };
    for record in &records {
        let valid = decode_response(raw, record.id).is_some();
        // Writer takes this gate before any work/pending locks and releases it
        // at the end of one synchronous poll, including Pending/error. A real
        // response cannot mistake visible bytes for an unpublished request.
        let _publication = record.publication.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut pending = conn.pending();
        let same=pending.get(&record.id).is_some_and(|p|p.method==METHOD && matches!(&p.kind,PendingKind::ProfilePhotos(actual) if Arc::ptr_eq(actual,record)));
        let correlated = record.published.load(Ordering::Acquire)
            && (same
                || (!pending.contains_key(&record.id) && record.retained.load(Ordering::Acquire)));
        if same {
            pending.remove(&record.id);
            record.retained.store(true, Ordering::Release);
        }
        drop(pending);
        if valid && correlated {
            record.finish(Some(raw));
        } else {
            record.retain();
            conn.send_cancel(record.id);
        }
    }
    !records.is_empty()
}
#[cfg(test)]
#[path = "profile_photos_tests.rs"]
mod tests;

/// Managed send completions are another retained family on this same reader.
/// A malformed multi-ID frame must not hide a managed candidate behind the last
/// serde-selected ID while revoking a profile/clear/create/join/photo record.
/// Preserve its existing unknown disposition and original late observer.
pub(super) fn observe_managed_collisions(conn: &Arc<Conn>, raw: &[u8]) -> bool {
    let Some(fields) = photo_raw::members(raw) else {
        return false;
    };
    if clear_history::independent_request(raw, &fields) {
        return false;
    }
    let ids: std::collections::BTreeSet<_> = fields
        .iter()
        .filter(|(k, _)| k == "id")
        .filter_map(|(_, v)| photo_raw::id_candidate(v))
        .collect();
    let mut handled = false;
    for id in ids {
        let exact = (|| {
            if fields.len() != 3 || !photo_raw::unique(raw) {
                return None;
            }
            let get = |key: &str| fields.iter().find(|(k, _)| k == key).map(|(_, v)| *v);
            if serde_json::from_slice::<String>(get("jsonrpc")?).ok()? != "2.0"
                || serde_json::from_slice::<i64>(get("id")?).ok()? != id
            {
                return None;
            }
            if get("result").is_none() && get("error").is_none() {
                return None;
            }
            Some(())
        })()
        .is_some();
        if exact {
            continue;
        }
        let pending = {
            let mut pending = conn.pending();
            if matches!(
                pending.get(&id).map(|p| &p.kind),
                Some(PendingKind::ManagedFile(_))
            ) {
                pending.remove(&id)
            } else {
                None
            }
        };
        if let Some(pending) = pending {
            if let PendingKind::ManagedFile(completion) = pending.kind {
                completion.timeout();
                conn.late().insert(id, completion);
                let _ = pending.reply.send(Err(ErrorObject::new(
                    ErrorCode::Unavailable,
                    "original managed response unavailable",
                )));
                conn.send_cancel(id);
                handled = true;
            }
        } else if let Some(completion) = conn.late().get(&id) {
            completion.timeout();
            handled = true;
        }
    }
    handled
}
