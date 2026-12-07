//! ADR0074: original published read provenance and one-use sealed final ACK.
//! Descriptive native metadata cannot construct authority through any public API.
#![allow(missing_docs)]
use super::*;
use crate::chat_leave::{ChatLeaveConversation, ChatLeaveGuard};
use crate::runtime::AccountStorageObservation;
use ch_protocol::chat_leave as profile;

pub type ChatLeaveWorkOwner = Arc<dyn Send + Sync>;

const METHODS: [&str; 2] = ["chats.get", "chats.leave"];

pub struct ChatLeaveOrigin {
    connection: std::sync::Weak<Conn>,
    producer: super::super::NativeProducer,
    storage: AccountStorageObservation,
    self_id: String,
    observation: ChatLeaveConversation,
    support: Support,
    epoch: CancellationToken,
}
impl ChatLeaveOrigin {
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
            epoch: self.epoch.clone(),
        }
    }
    pub(crate) fn live(&self) -> bool {
        self.connection
            .upgrade()
            .is_some_and(|conn| self.current(&conn))
    }
    fn current(&self, conn: &Conn) -> bool {
        !self.epoch.is_cancelled()
            && self.producer.live()
            && !self.storage.is_revoked()
            && self.producer.same_connection(&conn.producer)
            && conn.initialized.load(Ordering::Acquire)
            && conn.leave_support_raw.load(Ordering::Acquire)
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
pub struct ChatLeaveReview {
    origin: ChatLeaveOrigin,
    metadata: profile::ChatLeaveMetadata,
    lineage: Arc<ReadLineage>,
    pub(crate) admission: CancellationToken,
    original_cancel: CancellationToken,
    pub(crate) deadline: Instant,
}
impl ChatLeaveReview {
    pub fn origin(&self) -> &ChatLeaveOrigin {
        &self.origin
    }
    pub fn can_leave(&self) -> bool {
        self.metadata.can_leave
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
    pub fn expires_at(&self) -> Instant {
        self.deadline
    }
    fn tuple(&self) -> Result<profile::ChatLeaveReview, HostError> {
        // Immutable original tuple remains decodable for genuine late drain.
        // Liveness belongs to admission/publication/adoption, never to the
        // response settlement grammar of the retained actual record.
        if !self.metadata.can_leave {
            return Err(unavailable());
        }
        Ok(profile::ChatLeaveReview {
            proof_id: self.metadata.proof_id.clone().ok_or_else(unavailable)?,
            read_id: self.lineage.id,
        })
    }
}
/// Nonconstructible, noncloneable acknowledgement consumed by one canonical writer.
/// The exact read lineage, original conversation, actual job and thread fence travel
/// together; a generic Empty or caller chosen boundary never constructs this object.
pub struct ChatLeaveAck {
    origin: ChatLeaveOrigin,
    _tuple: profile::ChatLeaveReview,
    _final_id: i64,
    lineage: Arc<ReadLineage>,
    deadline: Instant,
    admission: CancellationToken,
    original_cancel: CancellationToken,
    pub(crate) observation: ChatLeaveConversation,
    pub(crate) actual: ChatLeaveWorkOwner,
    pub(crate) guard: Arc<ChatLeaveGuard>,
    pub(crate) thread: ChatLeaveWorkOwner,
    pub(crate) cancel: CancellationToken,
}
impl ChatLeaveAck {
    pub fn origin(&self) -> &ChatLeaveOrigin {
        &self.origin
    }
    pub fn expires_at(&self) -> Instant {
        self.deadline
    }
    pub fn is_current(&self) -> bool {
        self.origin.live()
            && !self.cancel.is_cancelled()
            && !self.admission.is_cancelled()
            && !self.original_cancel.is_cancelled()
            && !self.lineage.collision.is_cancelled()
            && Instant::now() < self.deadline
    }
}

pub(super) struct ReadLineage {
    id: i64,
    proof_id: Option<String>,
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
            || !conn.leave_support_raw.load(Ordering::Acquire)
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
        if !profile::declarations_supported_for(
            ch_protocol::API_VERSION,
            &manifest.api_version,
            &capabilities,
            &METHODS,
            &conn.plugin_id,
        ) || !profile::declarations_supported_for(
            ch_protocol::API_VERSION,
            &api_version,
            &capabilities,
            &METHODS,
            &conn.plugin_id,
        ) {
            return None;
        }
        let methods = [
            *ch_protocol::method(METHODS[0])?,
            *ch_protocol::method(METHODS[1])?,
        ];
        for (m, cap) in methods.iter().zip(["chat.get", "chat.leave"]) {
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
        observation: ChatLeaveConversation,
    },
    Read {
        origin: ChatLeaveOrigin,
        deadline: Instant,
        admission: CancellationToken,
    },
    Final {
        review: ChatLeaveReview,
        admission: CancellationToken,
        guard: Arc<ChatLeaveGuard>,
        thread: ChatLeaveWorkOwner,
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
        origin: &ChatLeaveOrigin,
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
    Origin(Box<ChatLeaveOrigin>),
    Read(Box<ChatLeaveReview>),
    Final(Box<ChatLeaveAck>),
}
pub(crate) struct Call {
    pub input: Input,
    pub cancel: CancellationToken,
    pub actual: Option<ChatLeaveWorkOwner>,
    pub reply: oneshot::Sender<Result<Output, HostError>>,
}
struct Work {
    input: Option<Input>,
    actual: Option<ChatLeaveWorkOwner>,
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
        self.retain_active();
    }
    pub(super) fn cancel_if_active(&self) {
        if self.retain_active() {
            self.connection.send_cancel(self.id);
        }
    }
    fn retain_active(&self) -> bool {
        // finish transfers the original cancellation token under the same Work
        // lock. A stale already-selected deadline cannot revoke that result.
        let mut work = self.lock();
        if work.input.is_none() {
            return false;
        }
        self.retained.store(true, Ordering::Release);
        self.cancel.cancel();
        if let Some(reply) = work.reply.take() {
            let _ = reply.send(Err(unavailable()));
        }
        true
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
                        proof_id: metadata.proof_id.clone(),
                        collision: CancellationToken::new(),
                    });
                    {
                        let mut reads = self.connection.leave_reads();
                        reads.retain(|_, r| r.strong_count() > 0);
                        if reads.len() >= 64 {
                            return Err(unavailable());
                        }
                        let collision = lineage.proof_id.as_ref().is_some_and(|proof| {
                            reads
                                .values()
                                .filter_map(std::sync::Weak::upgrade)
                                .any(|old| {
                                    if old.proof_id.as_ref() == Some(proof) {
                                        old.collision.cancel();
                                        true
                                    } else {
                                        false
                                    }
                                })
                        });
                        if collision {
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
                                .leave_reads()
                                .remove(&read_id)
                                .and_then(|r| r.upgrade())
                        {
                            read.collision.cancel();
                        }
                    });
                    // Keep the original admission token in the lineage lifetime.
                    let review = ChatLeaveReview {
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
                        || (review.metadata.can_leave && !review.origin.observation.review_check())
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
                    let ack = ChatLeaveAck {
                        observation: review.origin.observation.clone(),
                        origin: review.origin,
                        _tuple: tuple,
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
                    if !ack.is_current() {
                        return Err(unavailable());
                    }
                    Ok(Output::Final(Box::new(ack)))
                }
                _ => Err(unavailable()),
            }
        })();
        self.connection.leaves().remove(&self.id);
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
        let same=pending.get(&self.id).is_some_and(|p|p.method==self.method && matches!(&p.kind,PendingKind::ChatLeave(record) if std::ptr::eq(record.as_ref(),self)));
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
    HostError::code(ErrorCode::Unavailable, "original chat leave unavailable")
}
fn positive(id: &str) -> bool {
    id.parse::<i64>()
        .is_ok_and(|n| n > 0 && n.to_string() == id)
}
fn request(
    input: &Input,
) -> Result<(&ChatLeaveOrigin, Instant, &CancellationToken, Value), HostError> {
    match input {
        Input::Read {
            origin,
            deadline,
            admission,
        } => Ok((
            origin,
            *deadline,
            admission,
            serde_json::json!({"account_id":origin.account_id(),"chat_id":origin.chat_id()}),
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
            let params = profile::ChatLeaveProfileParams {
                account_id: review.origin.account_id().into(),
                chat_id: review.origin.chat_id().into(),
                delete: false,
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
    origin: &ChatLeaveOrigin,
) -> Option<profile::ChatLeaveMetadata> {
    if !photo_raw::unique(raw.as_bytes()) {
        return None;
    }
    let metadata = profile::decode_read_response_metadata_for(raw, id, origin.plugin()).ok()??;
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
    if metadata.can_leave {
        let kind = metadata.kind.as_deref()?;
        if (matches!(kind, "basicGroup" | "supergroup") && conversation.kind.as_str() != "group")
            || (kind == "broadcast" && conversation.kind.as_str() != "channel")
        {
            return None;
        }
        if conversation.title.as_deref() != metadata.peer_label.as_deref() {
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
            let epoch = supervisor
                .registry
                .leave_epochs
                .capture(producer.plugin(), producer.account());
            let origin = ChatLeaveOrigin {
                connection: Arc::downgrade(conn),
                producer,
                storage,
                observation,
                self_id,
                support,
                epoch,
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
        let read_capacity = if matches!(&input, Input::Read { .. }) {
            let mut reads = conn.leave_reads();
            reads.retain(|_, lineage| lineage.strong_count() > 0);
            reads.len() >= 64
        } else {
            false
        };
        if actual.is_none()
            || read_capacity
            || cancel.is_cancelled()
            || admission.is_cancelled()
            || Instant::now() >= deadline
            || !origin.current(conn)
            || Support::capture(supervisor, conn).as_ref() != Some(&origin.support)
            || conn.own_profiles().len() + conn.pinned_orders().len() + conn.folder_rule_jobs().len() + conn.sign_out_jobs().len()
                + conn.profile_photos().len()
                + conn.clears().len()
                + conn.leaves().len()
                + conn.joins().len()
                + conn.creations().len()
                >= 4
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
    let original_owner = match &input {
        Input::Read { origin, .. } => origin.detached(),
        Input::Final { review, .. } => review.origin.detached(),
        Input::Capture { .. } => unreachable!("capture completed before publication"),
    };
    let thread = match &input {
        Input::Final { guard, thread, .. } => Some((guard.clone(), thread.clone())),
        _ => None,
    };
    let writer_owner: ChatLeaveWorkOwner = Arc::new((actual_owner, thread));
    let record = Arc::new(Record {
        connection: conn.clone(),
        id,
        method,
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
    conn.leaves().insert(id, record.clone());
    pending.insert(
        id,
        Pending {
            owner: PendingOwner::default(),
            kind: PendingKind::ChatLeave(record.clone()),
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
        let mut tick = tokio::time::interval(Duration::from_millis(100));
        loop {
            tokio::select! {
                _=original_cancel.cancelled()=>break,
                _=admission.cancelled()=>break,
                _=cancel.cancelled()=>break,
                _=tokio::time::sleep_until(tokio::time::Instant::from_std(deadline))=>break,
                _=record.finished.cancelled()=>return,
                _=tick.tick()=>if !original_owner.live() {break;},
            }
        }
        record.cancel_if_active();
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
        profile::declarations_supported_for(
            ch_protocol::API_VERSION,
            result.get("api_version")?.as_str()?,
            &caps,
            &METHODS,
            &conn.plugin_id,
        )
        .then_some(())
    })()
    .is_some();
    if valid {
        conn.leave_support_raw.store(true, Ordering::Release);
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
        let mut reads = conn.leave_reads();
        reads.retain(|_, r| r.strong_count() > 0);
        for id in &ids {
            if let Some(read) = reads.get(id).and_then(std::sync::Weak::upgrade) {
                read.collision.cancel();
            }
        }
    }
    let records: Vec<_> = {
        let work = conn.leaves();
        ids.iter().filter_map(|id| work.get(id).cloned()).collect()
    };
    for record in &records {
        let _publication = record
            .publication
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let valid = valid_response(raw, &fields, record);
        let mut pending = conn.pending();
        let same = pending.get(&record.id).is_some_and(|p| {
            p.method == record.method
                && matches!(&p.kind,PendingKind::ChatLeave(actual) if Arc::ptr_eq(actual,record))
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
            record.cancel_if_active();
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
            if error_fields.len() != 3
                || error_fields
                    .iter()
                    .any(|(key, _)| !matches!(key.as_str(), "code" | "message" | "data"))
            {
                return None;
            }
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
            if let Some(ext) = object.get_mut("ext") {
                for namespace in ["telegram", "max"] {
                    if let Some(source) = ext.get_mut(namespace).and_then(Value::as_object_mut) {
                        source.remove("chat_leave");
                    }
                }
            }
            for value in object.values_mut() {
                strip_metadata(value);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
#[path = "chat_leave_tests.rs"]
mod tests;
