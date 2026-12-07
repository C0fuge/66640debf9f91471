//! ADR0073 sealed original own-profile read and one-use mutation settlement.
//! Scalar metadata and generic Profile values never construct this authority.
#![allow(missing_docs)]
use super::*;
use crate::runtime::AccountStorageObservation;
use ch_protocol::{dto::Profile, profile_update as profile};

pub type OwnProfileWorkOwner = Arc<dyn Send + Sync>;
const METHODS: [&str; 2] = ["profile.get", "profile.update"];

pub struct OwnProfileOrigin {
    connection: std::sync::Weak<Conn>,
    producer: super::super::NativeProducer,
    storage: AccountStorageObservation,
    self_id: String,
    support: Support,
    epoch: CancellationToken,
}
impl OwnProfileOrigin {
    pub(crate) fn plugin(&self) -> &str {
        self.producer.plugin()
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
    pub fn is_current(&self) -> bool {
        self.connection
            .upgrade()
            .is_some_and(|conn| self.current(&conn))
    }
    pub(crate) fn detached(&self) -> Self {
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
            && conn.own_profile_support_raw.load(Ordering::Acquire)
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

/// A caller selects only text deltas. Account/self/native tuple come exclusively
/// from the original sealed review; this value contains no authority itself.
#[derive(Clone, Default)]
pub struct OwnProfilePatch {
    pub first_name: Option<String>,
    pub last_name: Option<String>,
    pub bio: Option<String>,
}
pub struct OwnProfileRead {
    profile: Profile,
    review: OwnProfileReview,
    _actual: OwnProfileWorkOwner,
}
impl OwnProfileRead {
    pub fn profile(&self) -> &Profile {
        &self.profile
    }
    pub fn origin(&self) -> &OwnProfileOrigin {
        self.review.origin()
    }
    pub fn can_edit(&self) -> bool {
        self.review.can_edit()
    }
    pub fn fields(&self) -> Option<&profile::ProfileUpdateFields> {
        self.review.fields()
    }
    pub fn expires_at(&self) -> Instant {
        self.review.expires_at()
    }
    pub fn is_current(&self) -> bool {
        self.review.is_current()
    }
    /// Project while retaining this real read. Only after projection transfer its
    /// metadata-only review into the human-wait registry. This drops actual work.
    pub fn into_parts(self) -> (Profile, OwnProfileReview) {
        let Self {
            profile,
            review,
            _actual,
        } = self;
        drop(_actual);
        (profile, review)
    }
}
/// Noncloneable, lease-free original observation. Neither its native tuple nor
/// mutable serialization is exposed to consumers or renderers.
pub struct OwnProfileReview {
    origin: OwnProfileOrigin,
    metadata: Option<profile::ProfileUpdateMetadata>,
    lineage: Arc<ReadLineage>,
    pub(crate) admission: CancellationToken,
    original_cancel: CancellationToken,
    deadline: Instant,
}
impl OwnProfileReview {
    pub fn origin(&self) -> &OwnProfileOrigin {
        &self.origin
    }
    pub fn expires_at(&self) -> Instant {
        self.deadline
    }
    pub fn is_current(&self) -> bool {
        !self.admission.is_cancelled()
            && !self.original_cancel.is_cancelled()
            && !self.lineage.collision.is_cancelled()
            && Instant::now() < self.deadline
            && self.origin.is_current()
    }
    pub fn can_edit(&self) -> bool {
        self.is_current() && self.metadata.as_ref().is_some_and(|m| m.can_edit)
    }
    pub fn fields(&self) -> Option<&profile::ProfileUpdateFields> {
        if !self.can_edit() {
            return None;
        }
        self.metadata.as_ref()?.fields.as_ref()
    }
    fn tuple(&self) -> Result<profile::ProfileUpdateReview, HostError> {
        // Original immutable tuple remains valid for late *settlement* after
        // revocation. Liveness is checked independently at admission/adoption.
        let metadata = self
            .metadata
            .as_ref()
            .filter(|m| m.can_edit)
            .ok_or_else(unavailable)?;
        Ok(profile::ProfileUpdateReview {
            proof_id: metadata.proof_id.clone().ok_or_else(unavailable)?,
            read_id: self.lineage.id,
        })
    }
}
struct Completion {
    origin: OwnProfileOrigin,
    deadline: Instant,
    admission: CancellationToken,
    original_cancel: CancellationToken,
    cancel: CancellationToken,
    lineage: Arc<ReadLineage>,
    _actual: OwnProfileWorkOwner,
}
impl Completion {
    fn live(&self) -> bool {
        !self.admission.is_cancelled()
            && !self.original_cancel.is_cancelled()
            && !self.cancel.is_cancelled()
            && !self.lineage.collision.is_cancelled()
            && Instant::now() < self.deadline
            && self.origin.is_current()
    }
}
pub struct OwnProfileAck {
    profile: Profile,
    completion: Completion,
}
impl OwnProfileAck {
    pub fn profile(&self) -> &Profile {
        &self.profile
    }
    pub fn origin(&self) -> &OwnProfileOrigin {
        &self.completion.origin
    }
    pub fn expires_at(&self) -> Instant {
        self.completion.deadline
    }
    pub fn is_current(&self) -> bool {
        self.completion.live()
    }
}
pub struct OwnProfileRefusal {
    phase: String,
    completion: Completion,
}
impl OwnProfileRefusal {
    pub fn phase(&self) -> &str {
        &self.phase
    }
    pub fn origin(&self) -> &OwnProfileOrigin {
        &self.completion.origin
    }
    pub fn is_current(&self) -> bool {
        self.completion.live()
    }
}
/// Only one of these sealed outcomes can describe a final known result. An
/// ordinary HostError after possible dispatch is uncertainty, never refusal.
pub enum OwnProfileOutcome {
    Acknowledged(Box<OwnProfileAck>),
    Refused(Box<OwnProfileRefusal>),
}
pub(super) struct ReadLineage {
    id: i64,
    proof_id: Option<String>,
    collision: CancellationToken,
}

/// Immutable local review, still metadata only. Final callers cannot replace
/// its patch, native tuple, original account or preservation values.
pub struct OwnProfileUpdate {
    review: OwnProfileReview,
    params: profile::ProfileUpdateProfileParams,
    expected: profile::ProfileUpdateFields,
}
impl OwnProfileUpdate {
    pub fn origin(&self) -> &OwnProfileOrigin {
        self.review.origin()
    }
    pub fn expires_at(&self) -> Instant {
        self.review.expires_at()
    }
    pub fn is_current(&self) -> bool {
        self.review.can_edit()
    }
    pub fn before(&self) -> &profile::ProfileUpdateFields {
        self.review
            .metadata
            .as_ref()
            .and_then(|m| m.fields.as_ref())
            .expect("sealed known fields")
    }
    pub fn after(&self) -> &profile::ProfileUpdateFields {
        &self.expected
    }
    pub(crate) fn admission(&self) -> &CancellationToken {
        &self.review.admission
    }
    pub(crate) fn prepare(
        review: OwnProfileReview,
        patch: OwnProfilePatch,
    ) -> Result<Self, HostError> {
        let tuple = review.tuple()?;
        let before = review
            .metadata
            .as_ref()
            .and_then(|m| m.fields.as_ref())
            .ok_or_else(unavailable)?;
        let mut expected = before.clone();
        for (next, change) in [
            (&mut expected.first_name, &patch.first_name),
            (&mut expected.last_name, &patch.last_name),
            (&mut expected.bio, &patch.bio),
        ] {
            if let Some(value) = change {
                *next = value.clone();
            }
        }
        let params = profile::ProfileUpdateProfileParams {
            account_id: review.origin.account_id().into(),
            review: tuple,
            first_name: patch.first_name,
            last_name: patch.last_name,
            bio: patch.bio,
        };
        if params.validate().is_err() || expected == *before {
            return Err(HostError::code(
                ErrorCode::InvalidParams,
                "no supported original profile change",
            ));
        }
        Ok(Self {
            review,
            params,
            expected,
        })
    }
}
pub(crate) enum Input {
    Capture {
        producer: super::super::NativeProducer,
        storage: Box<AccountStorageObservation>,
    },
    Read {
        origin: Box<OwnProfileOrigin>,
        deadline: Instant,
        admission: CancellationToken,
    },
    Final {
        update: Box<OwnProfileUpdate>,
        admission: CancellationToken,
    },
}
impl Input {
    pub(crate) fn plugin(&self) -> &str {
        match self {
            Self::Capture { producer, .. } => producer.plugin(),
            Self::Read { origin, .. } => origin.plugin(),
            Self::Final { update, .. } => update.origin().plugin(),
        }
    }
    pub(crate) fn read(
        origin: &OwnProfileOrigin,
        deadline: Instant,
        admission: CancellationToken,
    ) -> Self {
        Self::Read {
            origin: Box::new(origin.detached()),
            deadline,
            admission,
        }
    }
}
pub(crate) enum Output {
    Origin(Box<OwnProfileOrigin>),
    Read(Box<OwnProfileRead>),
    Final(Box<OwnProfileOutcome>),
}
pub(crate) struct Call {
    pub input: Input,
    pub cancel: CancellationToken,
    pub actual: Option<OwnProfileWorkOwner>,
    pub reply: oneshot::Sender<Result<Output, HostError>>,
}
struct Work {
    input: Option<Input>,
    actual: Option<OwnProfileWorkOwner>,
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
        // finish owns a settled result as soon as it takes input under this
        // same lock. A watchdog tick already selected before finished is
        // signalled must not cancel the original token inside that result.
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
            && self.lock().input.as_ref().is_some_and(|input| {
                let Ok((origin, _, admission, _)) = request(input) else {
                    return false;
                };
                origin.current(&self.connection)
                    && !admission.is_cancelled()
                    && match input {
                        Input::Final { update, .. } => {
                            !update.review.original_cancel.is_cancelled()
                                && !update.review.lineage.collision.is_cancelled()
                        }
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
                    let (mut value, metadata) =
                        read_result(raw, self.id, &origin).ok_or_else(unavailable)?;
                    let lineage = Arc::new(ReadLineage {
                        id: self.id,
                        proof_id: metadata.as_ref().and_then(|m| m.proof_id.clone()),
                        collision: CancellationToken::new(),
                    });
                    let mut reads = self.connection.own_profile_reads();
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
                    drop(reads);
                    strip_profile(&mut value);
                    let read = OwnProfileRead {
                        profile: value,
                        review: OwnProfileReview {
                            origin: *origin,
                            metadata,
                            lineage,
                            admission,
                            original_cancel: self.cancel.clone(),
                            deadline,
                        },
                        _actual: actual,
                    };
                    if !read.is_current() {
                        return Err(unavailable());
                    }
                    Ok(Output::Read(Box::new(read)))
                }
                Input::Final { update, admission } => {
                    let OwnProfileUpdate {
                        review,
                        params,
                        expected,
                    } = *update;
                    let tuple = &params.review;
                    let completion = Completion {
                        origin: review.origin,
                        deadline: self.deadline,
                        admission,
                        original_cancel: review.original_cancel,
                        cancel: self.cancel.clone(),
                        lineage: review.lineage,
                        _actual: actual,
                    };
                    if !completion.live() {
                        return Err(unavailable());
                    }
                    if let Ok(frame) =
                        profile::decode_matching_refusal_response(raw, self.id, tuple)
                    {
                        let detail: profile::ProfileUpdateDetail = serde_json::from_value(
                            frame["error"]["data"]["profile_update"].clone(),
                        )
                        .map_err(|_| unavailable())?;
                        return Ok(Output::Final(Box::new(OwnProfileOutcome::Refused(
                            Box::new(OwnProfileRefusal {
                                phase: detail.phase,
                                completion,
                            }),
                        ))));
                    }
                    let value =
                        ack_profile(raw, self.id, tuple, completion.origin.self_id(), &expected)
                            .ok_or_else(unavailable)?;
                    Ok(Output::Final(Box::new(OwnProfileOutcome::Acknowledged(
                        Box::new(OwnProfileAck {
                            profile: value,
                            completion,
                        }),
                    ))))
                }
                Input::Capture { .. } => Err(unavailable()),
            }
        })();
        self.connection.own_profiles().remove(&self.id);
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
        let same=pending.get(&self.id).is_some_and(|p|p.method==self.method&&matches!(&p.kind,PendingKind::OwnProfile(record) if std::ptr::eq(record.as_ref(),self)));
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
    HostError::code(ErrorCode::Unavailable, "original own profile unavailable")
}
fn request(
    input: &Input,
) -> Result<(&OwnProfileOrigin, Instant, &CancellationToken, Value), HostError> {
    match input {
        Input::Read {
            origin,
            deadline,
            admission,
        } => Ok((
            origin,
            *deadline,
            admission,
            serde_json::json!({"account_id":origin.account_id()}),
        )),
        Input::Final { update, admission } => Ok((
            update.origin(),
            update.expires_at(),
            admission,
            serde_json::to_value(&update.params).map_err(|_| unavailable())?,
        )),
        Input::Capture { .. } => Err(unavailable()),
    }
}
fn read_result(
    raw: &str,
    id: i64,
    origin: &OwnProfileOrigin,
) -> Option<(Profile, Option<profile::ProfileUpdateMetadata>)> {
    let metadata = profile::decode_read_response_metadata(raw, id).ok()?;
    let v: Value = serde_json::from_str(raw).ok()?;
    if v["result"].as_object()?.len() != 1 {
        return None;
    }
    let value: Profile = serde_json::from_value(v["result"]["profile"].clone()).ok()?;
    (value.user_id == origin.self_id()).then_some((value, metadata))
}
fn read_error(raw: &[u8], id: i64) -> bool {
    (|| {
        if raw.len() > profile::MAX_ERROR_FRAME_BYTES || !photo_raw::unique(raw) {
            return None;
        }
        let fields = photo_raw::members(raw)?;
        if fields.len() != 3 {
            return None;
        }
        let get = |key: &str| fields.iter().find(|(k, _)| k == key).map(|(_, v)| *v);
        if serde_json::from_slice::<String>(get("jsonrpc")?).ok()? != "2.0"
            || serde_json::from_slice::<i64>(get("id")?).ok()? != id
        {
            return None;
        }
        let error = get("error")?;
        if error.len() > profile::MAX_ERROR_BYTES {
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
        let field = |key: &str| fields.iter().find(|(k, _)| k == key).map(|(_, v)| *v);
        let numeric: i64 = serde_json::from_slice(field("code")?).ok()?;
        let _: String = serde_json::from_slice(field("message")?).ok()?;
        let data = photo_raw::members(field("data")?)?;
        let code: ErrorCode =
            serde_json::from_slice(data.iter().find(|(k, _)| k == "code")?.1).ok()?;
        (code.is_known() && numeric == code.numeric()).then_some(())
    })()
    .is_some()
}
fn ack_profile(
    raw: &str,
    id: i64,
    tuple: &profile::ProfileUpdateReview,
    user: &str,
    expected: &profile::ProfileUpdateFields,
) -> Option<Profile> {
    let mut result = profile::decode_matching_profile_response(raw, id, tuple, user).ok()?;
    let mut value: Profile = serde_json::from_value(result["result"]["profile"].take()).ok()?;
    // Only this reviewed success can compare complete raw absent-or-empty fields;
    // arbitrary ordinary DTO null never constructs a read or final authority.
    if value.first_name.as_ref() != Some(&expected.first_name)
        || value.last_name.as_deref().unwrap_or("") != expected.last_name
        || value.bio.as_deref().unwrap_or("") != expected.bio
    {
        return None;
    }
    strip_profile(&mut value);
    Some(value)
}
fn valid_response(raw: &[u8], record: &Record) -> bool {
    let Ok(raw_text) = std::str::from_utf8(raw) else {
        return false;
    };
    let work = record.lock();
    match work.input.as_ref() {
        Some(Input::Read { origin, .. }) => {
            read_result(raw_text, record.id, origin).is_some() || read_error(raw, record.id)
        }
        Some(Input::Final { update, .. }) => {
            ack_profile(
                raw_text,
                record.id,
                &update.params.review,
                update.origin().self_id(),
                &update.expected,
            )
            .is_some()
                || profile::decode_matching_refusal_response(
                    raw_text,
                    record.id,
                    &update.params.review,
                )
                .is_ok()
        }
        _ => false,
    }
}
pub(super) fn publish(supervisor: &Supervisor, conn: &Arc<Conn>, call: Call) {
    let Call {
        input,
        cancel,
        actual,
        reply,
    } = call;
    if let Input::Capture { producer, storage } = input {
        let result = (|| {
            let support = Support::capture(supervisor, conn).ok_or_else(unavailable)?;
            let self_id = storage
                .owner()
                .me_user_id
                .clone()
                .filter(|id| profile::canonical_user_id(id))
                .ok_or_else(unavailable)?;
            let epoch = supervisor
                .registry
                .own_profile_epochs
                .capture(producer.plugin(), producer.account());
            let origin = OwnProfileOrigin {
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
        let _ = reply.send(result);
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
            || conn.leaves().len() + conn.own_profiles().len() + conn.pinned_orders().len() + conn.folder_rule_jobs().len() + conn.sign_out_jobs().len()
                + conn.profile_photos().len()
                + conn.clears().len()
                + conn.joins().len()
                + conn.creations().len()
                >= 4
        {
            return Err(unavailable());
        }
        if let Input::Final { update, .. } = &input
            && (update.review.lineage.collision.is_cancelled()
                || update.review.original_cancel.is_cancelled())
        {
            return Err(unavailable());
        }
        let method = if matches!(&input, Input::Read { .. }) {
            METHODS[0]
        } else {
            METHODS[1]
        };
        let id = NEXT_REQUEST_ID.fetch_add(1, Ordering::Relaxed);
        if id <= 0 {
            return Err(unavailable());
        }
        let timeout = supervisor
            .config
            .request_timeout(method)
            .min(deadline.saturating_duration_since(Instant::now()));
        let deadline = deadline.min(Instant::now() + timeout);
        let frame = encode(&Request::new(id, method, params)).map_err(|_| unavailable())?;
        Ok((origin.detached(), id, method, deadline, timeout, frame))
    })();
    let (owner, id, method, deadline, timeout, frame) = match prepared {
        Ok(v) => v,
        Err(error) => {
            let _ = reply.send(Err(error));
            return;
        }
    };
    let writer_owner = actual
        .as_ref()
        .expect("actual original consumer checked")
        .clone();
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
    conn.own_profiles().insert(id, record.clone());
    pending.insert(
        id,
        Pending {
            owner: PendingOwner::default(),
            kind: PendingKind::OwnProfile(record.clone()),
            method,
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
                _=tick.tick()=>if !owner.is_current()||!record.live() {break;},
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
        conn.own_profile_support_raw.store(true, Ordering::Release);
    }
}
pub(super) fn observe_response(conn: &Arc<Conn>, raw: &[u8]) -> bool {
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
    {
        let mut reads = conn.own_profile_reads();
        reads.retain(|_, r| r.strong_count() > 0);
        for id in &ids {
            if let Some(read) = reads.get(id).and_then(std::sync::Weak::upgrade) {
                read.collision.cancel();
            }
        }
    }
    let records: Vec<_> = {
        let work = conn.own_profiles();
        ids.iter().filter_map(|id| work.get(id).cloned()).collect()
    };
    for record in &records {
        let _publication = record
            .publication
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let valid = valid_response(raw, record);
        let mut pending = conn.pending();
        let same = pending.get(&record.id).is_some_and(|p| {
            p.method == record.method
                && matches!(&p.kind,PendingKind::OwnProfile(actual) if Arc::ptr_eq(actual,record))
        });
        let correlated = record.published.load(Ordering::Acquire)
            && (same
                || (!pending.contains_key(&record.id) && record.retained.load(Ordering::Acquire)));
        if same {
            pending.remove(&record.id);
            record.retained.store(true, Ordering::Release);
        }
        drop(pending);
        if valid && correlated {
            record.finish(std::str::from_utf8(raw).ok());
        } else {
            record.retain();
            conn.send_cancel(record.id);
        }
    }
    !records.is_empty()
}
fn strip_profile(value: &mut Profile) {
    if let Some(ext) = value.ext.as_mut() {
        for namespace in profile::METADATA_NAMESPACES {
            if let Some(source) = ext.get_mut(namespace).and_then(Value::as_object_mut) {
                source.remove("profile_update");
            }
        }
        for value in ext.values_mut() {
            strip_metadata(value);
        }
    }
}
pub(super) fn strip_metadata(result: &mut Value) {
    match result {
        Value::Array(values) => {
            for value in values {
                strip_metadata(value);
            }
        }
        Value::Object(object) => {
            if let Some(ext) = object.get_mut("ext").and_then(Value::as_object_mut) {
                for namespace in profile::METADATA_NAMESPACES {
                    if let Some(source) = ext.get_mut(namespace).and_then(Value::as_object_mut) {
                        source.remove("profile_update");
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
            || !conn.own_profile_support_raw.load(Ordering::Acquire)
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
        for (m, cap, timeout, progress) in [
            (methods[0], "profile", 60, false),
            (methods[1], "profile.edit", 600, true),
        ] {
            if m.direction != ch_protocol::CallDirection::CoreToPlugin
                || m.capability != Some(cap)
                || m.timeout_seconds != timeout
                || m.progress != progress
                || m.schema != "contacts.json"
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

#[cfg(test)]
#[path = "own_profile_tests.rs"]
mod tests;
