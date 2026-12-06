//! ADR0071: original published read provenance and one-use sealed final ACK.
//! Descriptive native metadata cannot construct authority through any public API.
#![allow(missing_docs)]
use super::*;
use crate::clear_history::{ClearHistoryConversation, ClearHistoryGuard};
use crate::runtime::AccountStorageObservation;
use ch_protocol::clear_history as profile;

pub type ClearHistoryWorkOwner = Arc<dyn Send + Sync>;

const METHODS: [&str; 2] = ["chats.get", "chats.clear_history"];

pub struct ClearHistoryOrigin {
    connection: std::sync::Weak<Conn>,
    producer: super::super::NativeProducer,
    storage: AccountStorageObservation,
    self_id: String,
    observation: ClearHistoryConversation,
    support: Support,
}
impl ClearHistoryOrigin {
    pub(crate) fn plugin(&self) -> &str {
        self.producer.plugin()
    }
    pub fn chat_id(&self) -> &str {
        self.observation.chat_id()
    }
    pub fn account_id(&self) -> &str {
        self.producer.account()
    }
    pub fn self_id(&self) -> &str {
        &self.self_id
    }
    pub fn storage(&self) -> &AccountStorageObservation {
        &self.storage
    }
    pub(crate) fn detached(&self) -> Self {
        Self {
            connection: self.connection.clone(),
            producer: self.producer.clone(),
            storage: self.storage.clone(),
            self_id: self.self_id.clone(),
            observation: self.observation.clone(),
            support: self.support.clone(),
        }
    }
    pub(crate) fn live(&self) -> bool {
        self.connection
            .upgrade()
            .is_some_and(|conn| self.current(&conn))
    }
    fn current(&self, conn: &Conn) -> bool {
        self.producer.live()
            && !self.storage.is_revoked()
            && self.producer.same_connection(&conn.producer)
            && conn.initialized.load(Ordering::Acquire)
            && conn.clear_support_raw.load(Ordering::Acquire)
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

/// Lease-free review, retaining only original scalar evidence and revocable lineage.
pub struct ClearHistoryReview {
    origin: ClearHistoryOrigin,
    metadata: profile::ClearHistoryMetadata,
    lineage: Arc<ReadLineage>,
    pub(crate) admission: CancellationToken,
    original_cancel: CancellationToken,
    pub(crate) deadline: Instant,
}
impl ClearHistoryReview {
    pub fn origin(&self) -> &ClearHistoryOrigin {
        &self.origin
    }
    pub fn can_clear(&self) -> bool {
        self.metadata.can_clear
            && !self.admission.is_cancelled()
            && !self.original_cancel.is_cancelled()
            && !self.lineage.collision.is_cancelled()
            && self.origin.live()
            && Instant::now() < self.deadline
    }
    pub fn kind(&self) -> Option<&str> {
        self.metadata.kind.as_deref()
    }
    pub fn peer_label(&self) -> Option<&str> {
        self.metadata.peer_label.as_deref()
    }
    pub fn boundary_id(&self) -> Option<&str> {
        self.metadata.boundary_id.as_deref()
    }
    pub fn expires_at(&self) -> Instant {
        self.deadline
    }
    fn tuple(&self) -> Result<profile::ClearHistoryReview, HostError> {
        // Immutable original tuple remains decodable for genuine late drain.
        // Liveness belongs to admission/publication/adoption, never to the
        // response settlement grammar of the retained actual record.
        if !self.metadata.can_clear {
            return Err(unavailable());
        }
        Ok(profile::ClearHistoryReview {
            proof_id: self.metadata.proof_id.clone().ok_or_else(unavailable)?,
            read_id: self.lineage.id,
            boundary_id: self.metadata.boundary_id.clone().ok_or_else(unavailable)?,
        })
    }
}
/// Nonconstructible, noncloneable acknowledgement consumed by one canonical writer.
/// The exact read lineage, original conversation, actual job and thread fence travel
/// together; a generic Empty or caller chosen boundary never constructs this object.
pub struct ClearHistoryAck {
    origin: ClearHistoryOrigin,
    tuple: profile::ClearHistoryReview,
    _final_id: i64,
    lineage: Arc<ReadLineage>,
    deadline: Instant,
    admission: CancellationToken,
    original_cancel: CancellationToken,
    pub(crate) observation: ClearHistoryConversation,
    pub(crate) actual: ClearHistoryWorkOwner,
    pub(crate) guard: Arc<ClearHistoryGuard>,
    pub(crate) thread: ClearHistoryWorkOwner,
    pub(crate) cancel: CancellationToken,
}
impl ClearHistoryAck {
    pub fn origin(&self) -> &ClearHistoryOrigin {
        &self.origin
    }
    pub fn boundary_id(&self) -> i32 {
        self.tuple.boundary_id.parse().expect("sealed positive i32")
    }
    pub fn expires_at(&self) -> Instant {
        self.deadline
    }
    pub(crate) fn live(&self) -> bool {
        self.origin.live()
            && !self.cancel.is_cancelled()
            && !self.admission.is_cancelled()
            && !self.original_cancel.is_cancelled()
            && !self.lineage.collision.is_cancelled()
            && Instant::now() < self.deadline
    }
}

/// Shared by every Host clone. Replacing a generation revokes provisional reads,
/// issued reviews and future adoption of consumed attempts without releasing work.
#[derive(Default)]
pub(in crate::host) struct Admissions(Mutex<HashMap<(String, String), CancellationToken>>);
impl Admissions {
    pub(in crate::host) fn revoke(&self, plugin: &str, account: Option<&str>) -> CancellationToken {
        let mut entries = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for ((p, a), token) in entries.iter() {
            if p == plugin && account.is_none_or(|account| a == account) {
                token.cancel();
            }
        }
        let token = CancellationToken::new();
        if let Some(account) = account {
            entries.insert((plugin.to_owned(), account.to_owned()), token.clone());
        }
        token
    }
    pub(in crate::host) fn invalidate(&self, plugin: &str, account: Option<&str>) {
        let mut entries = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        entries.retain(|(p, a), token| {
            let keep = p != plugin || account.is_some_and(|account| a != account);
            if !keep {
                token.cancel();
            }
            keep
        });
    }
    pub(in crate::host) fn prune(&self, plugin: &str, account: &str) {
        let mut entries = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        entries.retain(|(p, a), token| p != plugin || a != account || !token.is_cancelled());
    }
    pub(in crate::host) fn consume(
        &self,
        plugin: &str,
        account: &str,
        original: &CancellationToken,
    ) -> Result<CancellationToken, HostError> {
        let mut entries = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if original.is_cancelled() {
            return Err(unavailable());
        }
        // Originals are unforgeable children of the one current admission. The
        // lock closes the getter/final race before sibling invalidation.
        if let Some(token) = entries.get(&(plugin.to_owned(), account.to_owned())) {
            token.cancel();
        }
        let token = CancellationToken::new();
        entries.insert((plugin.to_owned(), account.to_owned()), token.clone());
        Ok(token)
    }
}
pub(super) struct ReadLineage {
    id: i64,
    collision: CancellationToken,
}
#[derive(Clone, PartialEq)]
struct Support {
    manifest: ch_protocol::manifest::Manifest,
    api: String,
    version: Option<String>,
    capabilities: ch_protocol::Capabilities,
    methods: [ch_protocol::MethodInfo; 2],
}
impl Support {
    fn capture(supervisor: &Supervisor, conn: &Conn) -> Option<Self> {
        if !conn.initialized.load(Ordering::Acquire)
            || !conn.clear_support_raw.load(Ordering::Acquire)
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
        if !profile::declarations_supported(
            ch_protocol::API_VERSION,
            &manifest.api_version,
            &capabilities,
            &METHODS,
        ) || !profile::declarations_supported(
            ch_protocol::API_VERSION,
            &api_version,
            &capabilities,
            &METHODS,
        ) {
            return None;
        }
        let methods = [
            *ch_protocol::method(METHODS[0])?,
            *ch_protocol::method(METHODS[1])?,
        ];
        for (m, cap) in methods.iter().zip(["chat.get", "chat.clear"]) {
            if m.direction != ch_protocol::CallDirection::CoreToPlugin
                || m.capability != Some(cap)
                || m.timeout_seconds != 60
                || m.progress
                || m.schema != "chats.json"
                || !m.gated_params.is_empty()
            {
                return None;
            }
        }
        Some(Self {
            manifest: manifest.clone(),
            api: api_version,
            version: plugin_version,
            capabilities: (*capabilities).clone(),
            methods,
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
        observation: ClearHistoryConversation,
    },
    Read {
        origin: ClearHistoryOrigin,
        deadline: Instant,
        admission: CancellationToken,
    },
    Final {
        review: ClearHistoryReview,
        admission: CancellationToken,
        guard: Arc<ClearHistoryGuard>,
        thread: ClearHistoryWorkOwner,
    },
}
impl Input {
    pub(crate) fn plugin(&self) -> &str {
        match self {
            Self::Capture { producer, .. } => producer.plugin(),
            Self::Read { origin, .. } => origin.producer.plugin(),
            Self::Final { review, .. } => review.origin.producer.plugin(),
        }
    }
    pub(crate) fn read(
        origin: &ClearHistoryOrigin,
        deadline: Instant,
        admission: CancellationToken,
    ) -> Self {
        Self::Read {
            origin: origin.detached(),
            deadline,
            admission,
        }
    }
}
pub(crate) enum Output {
    Origin(Box<ClearHistoryOrigin>),
    Read(Box<ClearHistoryReview>),
    Final(Box<ClearHistoryAck>),
}
pub(crate) struct Call {
    pub input: Input,
    pub cancel: CancellationToken,
    pub actual: Option<ClearHistoryWorkOwner>,
    pub reply: oneshot::Sender<Result<Output, HostError>>,
}
struct Work {
    input: Option<Input>,
    actual: Option<ClearHistoryWorkOwner>,
    reply: Option<oneshot::Sender<Result<Output, HostError>>>,
}
pub(super) struct Record {
    connection: Arc<Conn>,
    id: i64,
    method: &'static str,
    cancel: CancellationToken,
    deadline: Instant,
    finished: CancellationToken,
    published: AtomicBool,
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
        self.retained.store(true, Ordering::Release);
        self.cancel.cancel();
        if let Some(reply) = self.lock().reply.take() {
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
            && self.lock().input.as_ref().is_some_and(|input| {
                request(input).is_ok_and(|(origin, _, admission, _)| {
                    origin.current(&self.connection) && !admission.is_cancelled()
                }) && match input {
                    Input::Final { review, .. } => !review.lineage.collision.is_cancelled(),
                    _ => true,
                }
            })
    }
    fn finish(&self, raw: Option<&str>) {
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
            let raw = raw.ok_or_else(unavailable)?;
            let actual = actual.ok_or_else(unavailable)?;
            match input {
                Input::Read {
                    origin,
                    deadline,
                    admission,
                } => {
                    let metadata = read_metadata(raw, self.id, &origin).ok_or_else(unavailable)?;
                    let lineage = Arc::new(ReadLineage {
                        id: self.id,
                        collision: CancellationToken::new(),
                    });
                    {
                        let mut reads = self.connection.clear_reads();
                        reads.retain(|_, r| r.strong_count() > 0);
                        if reads.len() >= 64 {
                            return Err(unavailable());
                        }
                        reads.insert(self.id, Arc::downgrade(&lineage));
                    }
                    let weak = Arc::downgrade(&self.connection);
                    let read_id = self.id;
                    let owner = origin.detached();
                    let retained = Arc::downgrade(&lineage);
                    let original_cancel = self.cancel.clone();
                    let original_admission = admission.clone();
                    tokio::spawn(async move {
                        let mut tick = tokio::time::interval(Duration::from_millis(100));
                        loop {
                            tokio::select! {
                                _=tokio::time::sleep_until(tokio::time::Instant::from_std(deadline))=>break,
                                _=original_cancel.cancelled()=>break,
                                _=tick.tick()=>if !owner.live() || retained.upgrade().is_none_or(|read|read.collision.is_cancelled()) {break;},
                            }
                        }
                        original_admission.cancel();
                        if let Some(conn) = weak.upgrade()
                            && let Some(read) = conn
                                .clear_reads()
                                .remove(&read_id)
                                .and_then(|r| r.upgrade())
                        {
                            read.collision.cancel();
                        }
                    });
                    // Keep the original admission token in the lineage lifetime.
                    let review = ClearHistoryReview {
                        origin,
                        metadata,
                        lineage,
                        deadline,
                        admission: admission.clone(),
                        original_cancel: self.cancel.clone(),
                    };
                    if admission.is_cancelled()
                        || self.cancel.is_cancelled()
                        || Instant::now() >= deadline
                        || !review.origin.current(&self.connection)
                        || (review.metadata.can_clear && !review.origin.observation.review_check())
                        || Instant::now() >= deadline
                    {
                        return Err(unavailable());
                    }
                    Ok(Output::Read(Box::new(review)))
                }
                Input::Final {
                    review,
                    admission,
                    guard,
                    thread,
                } => {
                    let tuple = review.tuple()?;
                    profile::decode_matching_profile_response(raw, self.id, &tuple)
                        .map_err(|_| unavailable())?;
                    let ack = ClearHistoryAck {
                        observation: review.origin.observation.clone(),
                        origin: review.origin,
                        tuple,
                        _final_id: self.id,
                        lineage: review.lineage,
                        original_cancel: review.original_cancel,
                        deadline: self.deadline,
                        admission,
                        actual,
                        guard,
                        thread,
                        cancel: self.cancel.clone(),
                    };
                    if !ack.live() {
                        return Err(unavailable());
                    }
                    Ok(Output::Final(Box::new(ack)))
                }
                _ => Err(unavailable()),
            }
        })();
        self.connection.clears().remove(&self.id);
        self.finished.cancel();
        if let Some(reply) = reply {
            let _ = reply.send(result);
        }
    }
}
impl FramePublication for Record {
    fn admit(&self) -> bool {
        let live = self.live();
        let mut pending = self.connection.pending();
        let same=pending.get(&self.id).is_some_and(|p|p.method==self.method && matches!(&p.kind,PendingKind::ClearHistory(record) if std::ptr::eq(record.as_ref(),self)));
        let canonical_current = {
            let work = self.lock();
            match work.input.as_ref() {
                Some(Input::Final { guard, .. }) => guard.publication_check(),
                Some(Input::Read { .. }) => true,
                _ => false,
            }
        };
        if live
            && same
            && canonical_current
            && !self.cancel.is_cancelled()
            && Instant::now() < self.deadline
        {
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
    HostError::code(ErrorCode::Unavailable, "original clear history unavailable")
}
fn positive(id: &str) -> bool {
    id.parse::<i64>()
        .is_ok_and(|n| n > 0 && n.to_string() == id)
}
fn request(
    input: &Input,
) -> Result<(&ClearHistoryOrigin, Instant, &CancellationToken, Value), HostError> {
    match input {
        Input::Read {
            origin,
            deadline,
            admission,
        } => Ok((
            origin,
            *deadline,
            admission,
            serde_json::json!({"account_id":origin.account_id(),"chat_id":origin.chat_id(),"topic_id":null}),
        )),
        Input::Final {
            review,
            admission,
            guard,
            ..
        } => {
            if !guard.matches(&review.origin.observation)
                || review.original_cancel.is_cancelled()
                || review.lineage.collision.is_cancelled()
            {
                return Err(unavailable());
            }
            let params = profile::ClearHistoryProfileParams {
                account_id: review.origin.account_id().into(),
                chat_id: review.origin.chat_id().into(),
                revoke: false,
                topic_id: None,
                review: review.tuple()?,
            };
            Ok((
                &review.origin,
                review.deadline,
                admission,
                serde_json::to_value(params).map_err(|_| unavailable())?,
            ))
        }
        _ => Err(unavailable()),
    }
}
fn read_metadata(
    raw: &str,
    id: i64,
    origin: &ClearHistoryOrigin,
) -> Option<profile::ClearHistoryMetadata> {
    if !photo_raw::unique(raw.as_bytes()) {
        return None;
    }
    let metadata = profile::decode_read_response_metadata(raw, id).ok()??;
    let value: Value = serde_json::from_str(raw).ok()?;
    let conversation: ch_protocol::dto::Conversation =
        serde_json::from_value(value.get("result")?.get("conversation")?.clone()).ok()?;
    if conversation.id != origin.chat_id()
        || conversation.kind.as_str() != origin.observation.kind()
        || conversation.is_self_chat == Some(true)
        || conversation.parent_chat_id.is_some()
        || conversation.is_forum == Some(true)
    {
        return None;
    }
    if metadata.can_clear {
        let kind = metadata.kind.as_deref()?;
        if (kind == "dm" && conversation.kind.as_str() != "dm")
            || (kind == "basicGroup" && conversation.kind.as_str() != "group")
        {
            return None;
        }
        if kind == "basicGroup" && conversation.title.as_deref() != metadata.peer_label.as_deref() {
            return None;
        }
    }
    Some(metadata)
}

pub(super) fn publish(supervisor: &Supervisor, conn: &Arc<Conn>, call: Call) {
    let Call {
        input,
        cancel,
        actual,
        reply,
    } = call;
    if let Input::Capture {
        producer,
        observation,
    } = input
    {
        let captured = (|| {
            let support = Support::capture(supervisor, conn).ok_or_else(unavailable)?;
            let storage = observation.storage().clone();
            let self_id = storage
                .owner()
                .me_user_id
                .clone()
                .filter(|id| positive(id))
                .ok_or_else(unavailable)?;
            let origin = ClearHistoryOrigin {
                connection: Arc::downgrade(conn),
                producer,
                storage,
                observation,
                self_id,
                support,
            };
            if !origin.current(conn) {
                return Err(unavailable());
            }
            Ok(Output::Origin(Box::new(origin)))
        })();
        let _ = reply.send(captured);
        return;
    }
    let prepared = (|| {
        let (origin, deadline, admission, params) = request(&input)?;
        if actual.is_none()
            || cancel.is_cancelled()
            || admission.is_cancelled()
            || Instant::now() >= deadline
            || !origin.current(conn)
            || Support::capture(supervisor, conn).as_ref() != Some(&origin.support)
            || conn.leaves().len() + conn.own_profiles().len() + conn.pinned_orders().len() + conn.folder_rule_jobs().len() + conn.sign_out_jobs().len() + conn.profile_photos().len() + conn.clears().len() + conn.joins().len() + conn.creations().len() >= 4
        {
            return Err(unavailable());
        }
        let method = match &input {
            Input::Read { .. } => METHODS[0],
            Input::Final { .. } => METHODS[1],
            _ => return Err(unavailable()),
        };
        let id = NEXT_REQUEST_ID.fetch_add(1, Ordering::Relaxed);
        if id <= 0 {
            return Err(unavailable());
        }
        let timeout = supervisor
            .config
            .request_timeout(method)
            .min(deadline.saturating_duration_since(Instant::now()));
        let frame = encode(&Request::new(id, method, params)).map_err(|_| unavailable())?;
        Ok((id, method, deadline, timeout, frame, admission.clone()))
    })();
    let (id, method, deadline, timeout, frame, admission) = match prepared {
        Ok(v) => v,
        Err(error) => {
            let _ = reply.send(Err(error));
            return;
        }
    };
    let Some(actual_owner) = actual.clone() else {
        let _ = reply.send(Err(unavailable()));
        return;
    };
    // Queue/write/flush own the SAME actual job and thread fence independently
    // of Pending, original response settlement, ACK delivery and outer waiters.
    let original_cancel = match &input {
        Input::Final { review, .. } => review.original_cancel.clone(),
        _ => cancel.clone(),
    };
    let thread = match &input {
        Input::Final { guard, thread, .. } => Some((guard.clone(), thread.clone())),
        _ => None,
    };
    let writer_owner: ClearHistoryWorkOwner = Arc::new((actual_owner, thread));
    let record = Arc::new(Record {
        connection: conn.clone(),
        id,
        method,
        cancel: cancel.clone(),
        deadline,
        finished: CancellationToken::new(),
        published: AtomicBool::new(false),
        retained: AtomicBool::new(false),
        work: Mutex::new(Work {
            input: Some(input),
            actual,
            reply: Some(reply),
        }),
    });
    let (tx, _) = oneshot::channel();
    let mut pending = conn.pending();
    conn.clears().insert(id, record.clone());
    pending.insert(
        id,
        Pending {
            owner: PendingOwner::default(),
            kind: PendingKind::ClearHistory(record.clone()),
            method,
            deadline: Instant::now() + timeout,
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
        tokio::select! {_=original_cancel.cancelled()=>{},_=admission.cancelled()=>{},_=cancel.cancelled()=>{},_=tokio::time::sleep_until(tokio::time::Instant::from_std(deadline))=>{},_=record.finished.cancelled()=>return}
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
        ) || !photo_raw::unique(raw)
            || fields.len() != 3
            || serde_json::from_slice::<String>(get("jsonrpc")?)
                .ok()?
                .as_str()
                != "2.0"
        {
            return None;
        }
        let result: Value = serde_json::from_slice(get("result")?).ok()?;
        let caps: ch_protocol::Capabilities =
            serde_json::from_value(result.get("capabilities")?.clone()).ok()?;
        profile::declarations_supported(
            ch_protocol::API_VERSION,
            result.get("api_version")?.as_str()?,
            &caps,
            &METHODS,
        )
        .then_some(())
    })()
    .is_some();
    if valid {
        conn.clear_support_raw.store(true, Ordering::Release);
    }
}
/// Scan every raw alias/duplicate ID before method filtering and generic decode.
/// Retained read IDs remain provenance only; reuse permanently revokes adoption.
pub(super) fn observe_response(conn: &Arc<Conn>, raw: &[u8]) -> bool {
    let Some(fields) = photo_raw::members(raw) else {
        return false;
    };
    let ids: std::collections::BTreeSet<_> = fields
        .iter()
        .filter(|(k, _)| k == "id")
        .filter_map(|(_, v)| photo_raw::id_candidate(v))
        .collect();
    // Direction namespaces remain independent ONLY for a strict original
    // request. Aliases, duplicates and mixed completion/request frames are not
    // allowed to hide behind a method member after the candidate scan.
    if independent_request(raw, &fields) {
        return false;
    }
    {
        let mut reads = conn.clear_reads();
        reads.retain(|_, r| r.strong_count() > 0);
        for id in &ids {
            if let Some(read) = reads.get(id).and_then(std::sync::Weak::upgrade) {
                read.collision.cancel();
            }
        }
    }
    let records: Vec<_> = {
        let work = conn.clears();
        ids.iter().filter_map(|id| work.get(id).cloned()).collect()
    };
    for record in &records {
        let valid = valid_response(raw, &fields, record);
        let mut pending = conn.pending();
        let same = pending.get(&record.id).is_some_and(|p| {
            p.method == record.method
                && matches!(&p.kind,PendingKind::ClearHistory(actual) if Arc::ptr_eq(actual,record))
        });
        let correlated = record.published.load(Ordering::Acquire)
            && (same
                || (!pending.contains_key(&record.id) && record.retained.load(Ordering::Acquire)));
        if same {
            pending.remove(&record.id);
            record.retained.store(true, Ordering::Release);
        }
        drop(pending);
        if correlated && valid {
            record.finish(std::str::from_utf8(raw).ok());
        } else {
            record.retain();
            conn.send_cancel(record.id);
        }
    }
    !records.is_empty()
}
fn valid_response(raw: &[u8], fields: &[(String, &[u8])], record: &Record) -> bool {
    (|| {
        if !photo_raw::unique(raw) || fields.len() != 3 {
            return None;
        }
        let get = |key: &str| fields.iter().find(|(k, _)| k == key).map(|(_, v)| *v);
        if serde_json::from_slice::<String>(get("jsonrpc")?)
            .ok()?
            .as_str()
            != "2.0"
            || serde_json::from_slice::<i64>(get("id")?).ok()? != record.id
        {
            return None;
        }
        if let Some(error) = get("error") {
            if raw.len() > profile::MAX_FRAME_BYTES {
                return None;
            }
            let error_fields = photo_raw::members(error)?;
            let field = |key: &str| error_fields.iter().find(|(k, _)| k == key).map(|(_, v)| *v);
            let numeric = serde_json::from_slice::<i64>(field("code")?).ok()?;
            let error: ErrorObject = serde_json::from_slice(error).ok()?;
            if !error.code().is_known() || numeric != error.code().numeric() {
                return None;
            }
            let data = photo_raw::members(field("data")?)?;
            let code: ErrorCode =
                serde_json::from_slice(data.iter().find(|(k, _)| k == "code")?.1).ok()?;
            if code != error.code() {
                return None;
            }
        } else {
            let raw = std::str::from_utf8(raw).ok()?;
            let work = record.lock();
            match work.input.as_ref()? {
                Input::Read { origin, .. } => {
                    read_metadata(raw, record.id, origin)?;
                }
                Input::Final { review, .. } => {
                    profile::decode_matching_profile_response(
                        raw,
                        record.id,
                        &review.tuple().ok()?,
                    )
                    .ok()?;
                }
                _ => return None,
            }
        }
        Some(())
    })()
    .is_some()
}
pub(super) fn independent_request(raw: &[u8], fields: &[(String, &[u8])]) -> bool {
    (|| {
        if !photo_raw::unique(raw)
            || !(3..=4).contains(&fields.len())
            || fields
                .iter()
                .any(|(key, _)| !matches!(key.as_str(), "jsonrpc" | "id" | "method" | "params"))
        {
            return None;
        }
        let get = |key: &str| fields.iter().find(|(k, _)| k == key).map(|(_, v)| *v);
        if serde_json::from_slice::<String>(get("jsonrpc")?)
            .ok()?
            .as_str()
            != "2.0"
            || serde_json::from_slice::<i64>(get("id")?).ok()? <= 0
            || serde_json::from_slice::<String>(get("method")?)
                .ok()?
                .is_empty()
        {
            return None;
        }
        if let Some(params) = get("params") {
            photo_raw::members(params)?;
        }
        Some(())
    })()
    .is_some()
}
/// Proof metadata is private even for ordinary broad getter consumers.
pub(super) fn strip_metadata(result: &mut Value) {
    match result {
        Value::Array(values) => {
            for value in values {
                strip_metadata(value);
            }
        }
        Value::Object(object) => {
            if let Some(telegram) = object
                .get_mut("ext")
                .and_then(|v| v.get_mut("telegram"))
                .and_then(Value::as_object_mut)
            {
                telegram.remove("clear_history");
            }
            for value in object.values_mut() {
                strip_metadata(value);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
#[path = "clear_history_tests.rs"]
mod tests;
