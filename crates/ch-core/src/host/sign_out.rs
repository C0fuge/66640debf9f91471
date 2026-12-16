//! ADR0077 original current-account sign-out and owned completion.
//! Scalar metadata and generic DTO values never construct this authority.
#![allow(missing_docs)]
use super::*;
use crate::runtime::AccountStorageObservation;
use ch_protocol::sign_out as profile;

pub type SignOutWorkOwner = Arc<dyn Send + Sync>;
const METHODS: [&str; 2] = ["account.preview_sign_out", "account.sign_out"];

pub struct SignOutOrigin {
    connection: std::sync::Weak<Conn>,
    producer: super::super::NativeProducer,
    storage: AccountStorageObservation,
    self_id: String,
    admitted_deadline: Instant,
    support: Support,
    runtime: super::super::OriginalRuntimeSecrets,
    epoch: CancellationToken,
}
impl SignOutOrigin {
    pub(crate) fn admitted_deadline(&self) -> Instant {
        self.admitted_deadline
    }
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
            admitted_deadline: self.admitted_deadline,
            support: self.support.clone(),
            runtime: self.runtime.clone(),
            epoch: self.epoch.clone(),
        }
    }
    fn current(&self, conn: &Conn) -> bool {
        !self.epoch.is_cancelled()
            && self.runtime.supported()
            && self.producer.live()
            && !self.storage.is_revoked()
            && self.storage.owner().enabled
            && self.producer.same_connection(&conn.producer)
            && conn.initialized.load(Ordering::Acquire)
            && conn.sign_out_support_raw.load(Ordering::Acquire)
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

/// A received original current-account sign-out preview, retaining the actual shared account job until
/// safe projection is complete. Native IDs and tuples stay behind this seam.
pub struct SignOutRead {
    review: SignOutReview,
    _actual: SignOutWorkOwner,
}
impl SignOutRead {
    pub fn self_user(&self) -> Option<&profile::SignOutSelf> {
        self.review.self_user()
    }
    pub fn origin(&self) -> &SignOutOrigin {
        self.review.origin()
    }
    pub fn can_sign_out(&self) -> bool {
        self.review.can_sign_out()
    }
    pub fn expires_at(&self) -> Instant {
        self.review.expires_at()
    }
    pub fn is_current(&self) -> bool {
        self.review.is_current()
    }
    /// Drops actual work. The returned one-use authority holds metadata only.
    pub fn into_review(self) -> SignOutReview {
        self.review
    }
}
/// Noncloneable detached original observation. No constructor, serialization,
/// proof tuple accessor, account lookup or equal later DTO can recreate it.
pub struct SignOutReview {
    origin: SignOutOrigin,
    result: profile::SignOutPreviewResult,
    lineage: Arc<ReadLineage>,
    pub(crate) admission: CancellationToken,
    original_cancel: CancellationToken,
    deadline: Instant,
}
impl SignOutReview {
    pub fn origin(&self) -> &SignOutOrigin {
        &self.origin
    }
    pub fn self_user(&self) -> Option<&profile::SignOutSelf> {
        self.result.self_user.as_ref()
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
    pub fn can_sign_out(&self) -> bool {
        self.is_current() && self.result.can_sign_out
    }
    fn tuple(&self) -> Result<profile::SignOutReview, HostError> {
        if !self.result.can_sign_out {
            return Err(unavailable());
        }
        Ok(profile::SignOutReview {
            proof_id: self.result.proof_id.clone().ok_or_else(unavailable)?,
            read_id: self.lineage.id,
        })
    }
}
struct Completion {
    origin: SignOutOrigin,
    deadline: Instant,
    lineage: Arc<ReadLineage>,
    _actual: SignOutWorkOwner,
    continuation: Arc<crate::runtime::AccountSignOutContinuation>,
}
impl Completion {
    fn live(&self) -> bool {
        self.continuation.completed()
            && !self.continuation.is_replaced()
            && !self.origin.epoch.is_cancelled()
            && self.origin.runtime.current()
            && !self.lineage.collision.is_cancelled()
    }
}
/// Only an original correlated final with its exact consumed tuple creates ACK.
pub struct SignOutAck {
    completion: Completion,
}
impl SignOutAck {
    pub fn origin(&self) -> &SignOutOrigin {
        &self.completion.origin
    }
    pub fn expires_at(&self) -> Instant {
        self.completion.deadline
    }
    pub fn is_current(&self) -> bool {
        self.completion.live()
    }
}
pub(super) struct ReadLineage {
    id: i64,
    proof_id: Option<String>,
    collision: CancellationToken,
}
/// Consumed original sign-out review. No target, policy or cleanup override.
pub struct SignOutUpdate {
    review: SignOutReview,
    params: profile::SignOutProfileParams,
}
impl SignOutUpdate {
    pub fn origin(&self) -> &SignOutOrigin {
        self.review.origin()
    }
    pub fn expires_at(&self) -> Instant {
        self.review.expires_at()
    }
    pub fn is_current(&self) -> bool {
        self.review.can_sign_out()
    }
    pub fn self_user(&self) -> &profile::SignOutSelf {
        self.review.self_user().expect("supported original self")
    }
    pub(crate) fn suspension_check(&self) -> Arc<dyn Fn() -> bool + Send + Sync> {
        let origin = self.origin().detached();
        let deadline = self.expires_at();
        let admission = self.review.admission.clone();
        let cancel = self.review.original_cancel.clone();
        let lineage = self.review.lineage.clone();
        Arc::new(move || {
            !admission.is_cancelled()
                && !cancel.is_cancelled()
                && !lineage.collision.is_cancelled()
                && Instant::now() < deadline
                && origin.is_current()
        })
    }
    pub(crate) fn suspended_current(&self) -> bool {
        !self.review.admission.is_cancelled()
            && !self.review.original_cancel.is_cancelled()
            && !self.review.lineage.collision.is_cancelled()
            && Instant::now() < self.expires_at()
            && self.origin().producer.live()
            && self.origin().runtime.current()
            && !self.origin().storage.is_revoked()
    }
    pub(crate) fn admission(&self) -> &CancellationToken {
        &self.review.admission
    }
    pub(crate) fn prepare(review: SignOutReview) -> Result<Self, HostError> {
        if !review.can_sign_out() {
            return Err(unavailable());
        }
        let params = profile::SignOutProfileParams {
            account_id: review.origin.account_id().into(),
            review: review.tuple()?,
        };
        params.validate().map_err(|_| unavailable())?;
        Ok(Self { review, params })
    }
}
pub(crate) enum Input {
    Capture {
        producer: super::super::NativeProducer,
        storage: Box<AccountStorageObservation>,
        admitted_deadline: Instant,
    },
    Read {
        origin: Box<SignOutOrigin>,
        deadline: Instant,
        admission: CancellationToken,
    },
    Final {
        update: Box<SignOutUpdate>,
        admission: CancellationToken,
        continuation: Arc<crate::runtime::AccountSignOutContinuation>,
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
        origin: &SignOutOrigin,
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
    Origin(Box<SignOutOrigin>),
    Read(Box<SignOutRead>),
    Final(Box<SignOutAck>),
}
pub(crate) struct Call {
    pub input: Input,
    pub cancel: CancellationToken,
    pub actual: Option<SignOutWorkOwner>,
    pub reply: oneshot::Sender<Result<Output, HostError>>,
}
struct Work {
    input: Option<Input>,
    actual: Option<SignOutWorkOwner>,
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
    account: String,
    stop_id: AtomicI64,
    stop_published: AtomicBool,
    callback: Mutex<Callbacks>,
    final_raw: Mutex<Option<String>>,
}
#[derive(Default)]
struct Callbacks {
    claimed: std::collections::BTreeSet<String>,
    done: std::collections::BTreeSet<String>,
    auth_claimed: bool,
    failed: bool,
}
pub(super) struct StopPublication(pub(super) Arc<Record>);
impl FramePublication for StopPublication {
    fn publication_gate(&self) -> Option<&Mutex<()>> {
        Some(&self.0.publication)
    }
    fn admit(&self) -> bool {
        self.0.owned_live() && self.0.stop_id.load(Ordering::Acquire) > 0
    }
    fn published(&self) {
        self.0.stop_published.store(true, Ordering::Release);
    }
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
    pub(super) fn account(&self) -> &str {
        &self.account
    }
    pub(super) fn stop_id(&self, id: i64) {
        self.stop_id.store(id, Ordering::Release);
    }
    pub(super) fn stop_frame(self: &Arc<Self>, frame: Vec<u8>) -> Option<Out> {
        // finish transfers these fields out of Record as soon as the original
        // stop response settles. The queued/partial/flush writer must retain
        // the SAME owners independently, including when its ACK consumer is gone.
        let actual: SignOutWorkOwner = {
            let work = self.lock();
            let Input::Final { continuation, .. } = work.input.as_ref()? else {
                return None;
            };
            Arc::new((continuation.clone(), work.actual.as_ref()?.clone()))
        };
        Some(Out::OwnedFrame(
            frame,
            actual,
            Arc::new(StopPublication(self.clone())),
        ))
    }
    fn owned_live(&self) -> bool {
        self.lock().input.as_ref().is_some_and(|input| match input {
            Input::Final {
                update,
                continuation,
                ..
            } => {
                continuation.current()
                    && !update.origin().epoch.is_cancelled()
                    && update.origin().runtime.current()
                    && !update.review.lineage.collision.is_cancelled()
                    && update
                        .origin()
                        .producer
                        .same_connection(&self.connection.producer)
            }
            _ => false,
        })
    }
    fn continuation(&self) -> Option<Arc<crate::runtime::AccountSignOutContinuation>> {
        match self.lock().input.as_ref()? {
            Input::Final { continuation, .. } => Some(continuation.clone()),
            _ => None,
        }
    }
    fn live(&self) -> bool {
        !self.cancel.is_cancelled()
            && Instant::now() < self.deadline
            && self.lock().input.as_ref().is_some_and(|input| {
                let Ok((origin, _, admission, _)) = request(input) else {
                    return false;
                };
                (match input {
                    Input::Final { continuation, .. } => {
                        continuation.current()
                            && origin.runtime.current()
                            && !origin.epoch.is_cancelled()
                            && (continuation.completed()
                                || origin.producer.same_connection(&self.connection.producer))
                    }
                    _ => origin.current(&self.connection),
                }) && !admission.is_cancelled()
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
                    let result = read_result(raw, self.id, &origin).ok_or_else(unavailable)?;
                    let lineage = Arc::new(ReadLineage {
                        id: self.id,
                        proof_id: result.proof_id.clone(),
                        collision: CancellationToken::new(),
                    });
                    let mut reads = self.connection.sign_out_reads();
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
                    let read = SignOutRead {
                        review: SignOutReview {
                            origin: *origin,
                            result,
                            lineage,
                            admission,
                            original_cancel: self.cancel.clone(),
                            deadline,
                        },
                        _actual: actual,
                    };
                    let expires = read.expires_at();
                    let revoked = read.review.original_cancel.clone();
                    tokio::spawn(async move {
                        tokio::time::sleep_until(tokio::time::Instant::from_std(expires)).await;
                        revoked.cancel();
                    });
                    if !read.is_current() {
                        return Err(unavailable());
                    }
                    Ok(Output::Read(Box::new(read)))
                }
                Input::Final {
                    update,
                    admission,
                    continuation,
                } => {
                    let SignOutUpdate { review, params, .. } = *update;
                    let tuple = &params.review;
                    let completion = Completion {
                        origin: review.origin,
                        deadline: self.deadline,

                        lineage: review.lineage,
                        _actual: actual,
                        continuation,
                    };
                    let _ = admission;
                    if !completion.live() {
                        return Err(unavailable());
                    }
                    profile::decode_matching_profile_response(raw, self.id, tuple)
                        .map_err(|_| unavailable())?;
                    Ok(Output::Final(Box::new(SignOutAck { completion })))
                }
                Input::Capture { .. } => Err(unavailable()),
            }
        })();
        self.connection.sign_out_jobs().remove(&self.id);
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
        let same=pending.get(&self.id).is_some_and(|p|p.method==self.method&&matches!(&p.kind,PendingKind::SignOut(record) if std::ptr::eq(record.as_ref(),self)));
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
    HostError::code(ErrorCode::Unavailable, "original sign-out unavailable")
}
fn request(
    input: &Input,
) -> Result<(&SignOutOrigin, Instant, &CancellationToken, Value), HostError> {
    match input {
        Input::Read {
            origin,
            deadline,
            admission,
        } => Ok((
            origin,
            *deadline,
            admission,
            serde_json::to_value(profile::SignOutReadParams {
                account_id: origin.account_id().into(),
            })
            .map_err(|_| unavailable())?,
        )),
        Input::Final {
            update, admission, ..
        } => Ok((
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
    origin: &SignOutOrigin,
) -> Option<profile::SignOutPreviewResult> {
    profile::decode_read_response(raw, id)
        .ok()
        .filter(|result| {
            result
                .self_user
                .as_ref()
                .is_none_or(|user| user.user_id == origin.self_id)
        })
}
fn read_error(raw: &[u8], id: i64) -> bool {
    (|| {
        if raw.len() > profile::MAX_FRAME_BYTES || !photo_raw::unique(raw) {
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
        if error.len() > profile::MAX_BYTES {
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
fn valid_response(raw: &[u8], record: &Record) -> bool {
    let Ok(text) = std::str::from_utf8(raw) else {
        return false;
    };
    let work = record.lock();
    match work.input.as_ref() {
        Some(Input::Read { origin, .. }) => {
            if let Some(result) = read_result(text, record.id, origin) {
                if let Some(proof) = result.proof_id {
                    // Native owns per-run nonreusing token issuance. Host keeps
                    // the bounded original live/retained lineage inventory;
                    // retired values cannot recreate authority without their
                    // exact original published read ID and sealed owner.
                    let reads = record.connection.sign_out_reads();
                    let mut collision = false;
                    for old in reads.values().filter_map(std::sync::Weak::upgrade) {
                        if old.proof_id.as_ref() == Some(&proof) {
                            old.collision.cancel();
                            collision = true;
                        }
                    }
                    if collision {
                        return false;
                    }
                }
                true
            } else {
                read_error(raw, record.id)
            }
        }
        Some(Input::Final { update, .. }) => {
            profile::decode_matching_profile_response(text, record.id, &update.params.review)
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
    if let Input::Capture {
        producer,
        storage,
        admitted_deadline,
    } = input
    {
        let result = (|| {
            let support = Support::capture(supervisor, conn).ok_or_else(unavailable)?;
            let self_id = storage
                .owner()
                .me_user_id
                .clone()
                .filter(|id| ch_protocol::profile_update::canonical_user_id(id))
                .ok_or_else(unavailable)?;
            let epoch = supervisor
                .registry
                .sign_out_epochs
                .capture(producer.plugin(), producer.account());
            let runtime = supervisor
                .registry
                .lock()
                .get(producer.plugin())
                .and_then(|entry| entry.accounts.get(producer.account()))
                .and_then(|record| record.runtime_secrets.clone())
                .filter(|runtime| runtime.supported())
                .ok_or_else(unavailable)?;
            let origin = SignOutOrigin {
                connection: Arc::downgrade(conn),
                producer,
                storage: *storage,
                self_id,
                admitted_deadline,
                support,
                runtime,
                epoch,
            };
            if cancel.is_cancelled() || Instant::now() >= admitted_deadline || !origin.current(conn)
            {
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
            || !(match &input {
                Input::Final { continuation, .. } => continuation.current(),
                _ => origin.current(conn),
            })
            || Support::capture(supervisor, conn).as_ref() != Some(&origin.support)
            || conn.leaves().len()
                + conn.own_profiles().len()
                + conn.sign_out_jobs().len()
                + conn.folder_rule_jobs().len()
                + conn.pinned_orders().len()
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
        account: owner.account_id().into(),
        stop_id: AtomicI64::new(0),
        stop_published: AtomicBool::new(false),
        callback: Mutex::default(),
        final_raw: Mutex::default(),
        work: Mutex::new(Work {
            input: Some(input),
            actual,
            reply: Some(reply),
        }),
    });
    let (tx, _) = oneshot::channel();
    let mut pending = conn.pending();
    conn.sign_out_jobs().insert(id, record.clone());
    pending.insert(
        id,
        Pending {
            owner: PendingOwner::default(),
            kind: PendingKind::SignOut(record.clone()),
            method,
            deadline,
            timeout,
            reply: tx,
            _done: None,
        },
    );
    if cancel.is_cancelled()
        || Instant::now() >= deadline
        || !match &record.lock().input {
            Some(Input::Final { .. }) => conn
                .writer
                .try_send(Out::OwnedFrame(frame, record.clone(), record.clone()))
                .is_ok(),
            _ => conn.send_owned_frame(frame, writer_owner, record.clone()),
        }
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
                _=tick.tick()=>if !record.live() {break;},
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
        conn.sign_out_support_raw.store(true, Ordering::Release);
    }
}
/// Keep the frozen broad setter's default Empty/absent/null compatibility,
/// checking any original non-null extension before generic Value projection.
pub(super) fn observe_legacy_response(conn: &Arc<Conn>, raw: &[u8]) -> bool {
    let Some(fields) = photo_raw::members(raw) else {
        return false;
    };
    if clear_history::independent_request(raw, &fields) {
        return false;
    }
    let results: Vec<_> = fields
        .iter()
        .filter(|(k, _)| k == "result")
        .map(|(_, v)| *v)
        .collect();
    let optional = results.iter().any(|body| {
        photo_raw::members(body).is_some_and(|members| members.iter().any(|(k, _)| k == "sign_out"))
    });
    if !optional {
        return false;
    }
    let valid = photo_raw::unique(raw)
        && results.len() == 1
        && results.iter().all(|body| {
            std::str::from_utf8(body)
                .is_ok_and(|text| profile::validate_optional_result(text).is_ok())
        });
    let ids: std::collections::BTreeSet<_> = fields
        .iter()
        .filter(|(k, _)| k == "id")
        .filter_map(|(_, v)| photo_raw::id_candidate(v))
        .collect();
    let mut rejected = false;
    for id in ids {
        let exact = fields.iter().filter(|(k, _)| k == "id").count() == 1
            && fields
                .iter()
                .find(|(k, _)| k == "id")
                .is_some_and(|(_, v)| serde_json::from_slice::<i64>(v).ok() == Some(id));
        let mut pending = conn.pending();
        if (!valid || !exact)
            && pending
                .get(&id)
                .is_some_and(|p| p.method == METHODS[1] && matches!(p.kind, PendingKind::Call))
        {
            let p = pending.remove(&id).expect("same original pending");
            drop(pending);
            let _ = p.reply.send(Err(ErrorObject::new(
                ErrorCode::InvalidRequest,
                "invalid optional sign-out acknowledgement",
            )));
            rejected = true;
        }
    }
    rejected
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
        let mut reads = conn.sign_out_reads();
        reads.retain(|_, r| r.strong_count() > 0);
        for id in &ids {
            if let Some(read) = reads.get(id).and_then(std::sync::Weak::upgrade) {
                read.collision.cancel();
            }
        }
    }
    let records: Vec<_> = {
        let work = conn.sign_out_jobs();
        work.values()
            .filter(|record| {
                ids.contains(&record.id) || ids.contains(&record.stop_id.load(Ordering::Acquire))
            })
            .cloned()
            .collect()
    };
    for record in &records {
        if record.stop_id.load(Ordering::Acquire) > 0
            && ids.contains(&record.stop_id.load(Ordering::Acquire))
        {
            record.observe_stop(raw);
            continue;
        }
        let _publication = record
            .publication
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let valid = valid_response(raw, record);
        let mut pending = conn.pending();
        let same = pending.get(&record.id).is_some_and(|p| {
            p.method == record.method
                && matches!(&p.kind,PendingKind::SignOut(actual) if Arc::ptr_eq(actual,record))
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
            if record.method == METHODS[1] {
                record.begin_stop(raw);
            } else {
                record.finish(std::str::from_utf8(raw).ok());
            }
        } else {
            record.retain();
            conn.send_cancel(record.id);
        }
    }
    !records.is_empty()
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
            || !conn.sign_out_support_raw.load(Ordering::Acquire)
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
            (methods[0], "sign_out.preview", 60, false),
            (methods[1], "sign_out", 60, false),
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

impl Record {
    fn begin_stop(self: &Arc<Self>, raw: &[u8]) {
        let Some(continuation) = self.continuation() else {
            self.retain();
            return;
        };
        let callback = self
            .callback
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let all_done = self.lock().input.as_ref().is_some_and(|input| match input {
            Input::Final { update, .. } => callback.done == *update.origin().runtime.keys(),
            _ => false,
        });
        if callback.failed
            || !all_done
            || !continuation.authentication_committed()
            || !self.owned_live()
        {
            drop(callback);
            self.retain();
            return;
        }
        drop(callback);
        let Ok(raw) = std::str::from_utf8(raw) else {
            self.retain();
            return;
        };
        let mut final_raw = self
            .final_raw
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if final_raw.is_some() {
            self.retain();
            return;
        }
        *final_raw = Some(raw.into());
        drop(final_raw);
        // This is scheduled only after reading the complete original final response.
        // Native's ordinary account.stop drains that original SDK writer before replying.
        if self
            .connection
            .request(
                PendingKind::SignOutStop(self.clone()),
                "account.stop",
                serde_json::json!({"account_id":self.account}),
                Duration::from_secs(60),
                None,
                &self.connection,
            )
            .is_none()
        {
            self.retain();
        }
    }
    fn observe_stop(self: &Arc<Self>, raw: &[u8]) {
        let _publication = self
            .publication
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let id = self.stop_id.load(Ordering::Acquire);
        let valid = (|| {
            if !self.stop_published.load(Ordering::Acquire) || !photo_raw::unique(raw) {
                return None;
            }
            let fields = photo_raw::members(raw)?;
            if fields.len() != 3 {
                return None;
            }
            let get = |key: &str| fields.iter().find(|(k, _)| k == key).map(|(_, v)| *v);
            if serde_json::from_slice::<String>(get("jsonrpc")?).ok()? != "2.0"
                || serde_json::from_slice::<i64>(get("id")?).ok()? != id
                || !photo_raw::members(get("result")?).is_some_and(|fields| fields.is_empty())
            {
                return None;
            }
            Some(())
        })()
        .is_some();
        let same = self.connection.pending().get(&id).is_some_and(
            |p| matches!(&p.kind,PendingKind::SignOutStop(original) if Arc::ptr_eq(original,self)),
        );
        let correlated = same
            || (!self.connection.pending().contains_key(&id)
                && self.retained.load(Ordering::Acquire));
        if !valid || !correlated || !self.owned_live() {
            self.retain();
            return;
        }
        self.connection.pending().remove(&id);
        let Some(registry) = self.connection.registry.upgrade() else {
            self.retain();
            return;
        };
        let request = LifecycleRequest::new(&self.connection.identity, id);
        registry.finish_lifecycle(&self.connection.plugin_id, &self.account, &request, true);
        if let Some(origins) = &self.connection.origins {
            origins.stop_confirmed(&self.account, &request);
        }
        let Some(continuation) = self.continuation() else {
            self.retain();
            return;
        };
        // The controlled lifecycle acknowledgement settles actual SDK account work.
        // It is distinct from the original combined remote/local final facts.
        if !continuation.mark_completed() {
            self.retain();
            return;
        }
        let info = {
            let mut state = registry.lock();
            let Some(account) = state
                .get_mut(&self.connection.plugin_id)
                .and_then(|entry| entry.accounts.get_mut(&self.account))
            else {
                self.retain();
                return;
            };
            account.info.wanted = false;
            account.info.phase = AccountPhase::Stopped;
            account.info.state = AccountState::AuthRequired;
            account.info.reconnecting = false;
            account.revoke_run();
            account.info.clone()
        };
        continuation.publish_state(info.clone());
        let _ = registry.changes.send(StateChange::Account(info));
        let raw = self
            .final_raw
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        self.finish(raw.as_deref());
    }
}

/// Privileged original cleanup/status callbacks are interpreted on original raw
/// spans, before the ordinary retirement fence and duplicate-collapsing Event DTO.
pub(super) fn observe_incoming(
    conn: &Arc<Conn>,
    registry: &Arc<Registry>,
    secrets: &Arc<dyn SecretStore>,
    raw: &[u8],
) -> bool {
    let Some(fields) = photo_raw::members(raw) else {
        return false;
    };
    let methods: Vec<_> = fields
        .iter()
        .filter(|(k, _)| k == "method")
        .filter_map(|(_, v)| serde_json::from_slice::<String>(v).ok())
        .collect();
    let cleanup = methods.iter().any(|m| m == "secrets.delete")
        && fields.iter().filter(|(k, _)| k == "params").any(|(_, v)| {
            photo_raw::members(v).is_some_and(|p| p.iter().any(|(k, _)| k == "sign_out"))
        });
    let status = methods.iter().any(|m| m == "status");
    if !cleanup && !status {
        return false;
    }
    let records: Vec<_> = conn
        .sign_out_jobs()
        .values()
        .filter(|record| record.method == METHODS[1])
        .cloned()
        .collect();
    if records.is_empty() && !cleanup {
        return false;
    }
    let value: Option<Value> = photo_raw::unique(raw)
        .then(|| serde_json::from_slice(raw).ok())
        .flatten();
    let id = value
        .as_ref()
        .and_then(|v| serde_json::from_value::<RequestId>(v.get("id")?.clone()).ok());
    let error = || {
        ErrorObject::new(
            ErrorCode::Unavailable,
            "original sign-out callback unavailable",
        )
    };
    if cleanup {
        let decoded = std::str::from_utf8(raw)
            .ok()
            .and_then(|raw| profile::decode_callback_request(raw).ok());
        let params = decoded.as_ref().and_then(|v| {
            serde_json::from_value::<profile::SignOutSecretsDeleteParams>(v["params"].clone()).ok()
        });
        let Some(params) = params else {
            for record in records {
                record
                    .callback
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .failed = true;
                let _ = registry
                    .sign_out_lanes
                    .check_scope(&conn.plugin_id, Some(record.account()));
                record.retain();
            }
            conn.respond(id, Err(error()));
            return true;
        };
        let record = records.into_iter().find(|record| {
            record.id == params.sign_out.final_id
                && record.account == params.account_id
                && record
                    .lock()
                    .input
                    .as_ref()
                    .is_some_and(|input| match input {
                        Input::Final { update, .. } => {
                            update.params.review.proof_id == params.sign_out.proof_id
                                && update.params.review.read_id == params.sign_out.read_id
                        }
                        _ => false,
                    })
        });
        let Some(record) = record else {
            let originals: Vec<_> = conn
                .sign_out_jobs()
                .values()
                .filter(|record| record.account == params.account_id)
                .cloned()
                .collect();
            for original in originals {
                original
                    .callback
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .failed = true;
                original.retain();
            }
            let _ = registry
                .sign_out_lanes
                .check_scope(&conn.plugin_id, Some(&params.account_id));
            conn.respond(id, Err(error()));
            return true;
        };
        let published = {
            let _publication = record
                .publication
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            record.published.load(Ordering::Acquire)
        };
        if !published || !record.owned_live() {
            record.retain();
            conn.respond_owned(id, Err(error()), record);
            return true;
        }
        let mut callbacks = record
            .callback
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if callbacks.failed
            || callbacks.auth_claimed
            || !callbacks.claimed.insert(params.key.clone())
        {
            drop(callbacks);
            record.retain();
            conn.respond_owned(id, Err(error()), record);
            return true;
        }
        drop(callbacks);
        let grant = record.lock().input.as_ref().and_then(|input| match input {
            Input::Final { update, .. } => update.origin().runtime.claim(&params.key).ok(),
            _ => None,
        });
        let Some(grant) = grant else {
            record.retain();
            conn.respond_owned(id, Err(error()), record);
            return true;
        };
        let Some(continuation) = record.continuation() else {
            record.retain();
            conn.respond_owned(id, Err(error()), record);
            return true;
        };
        let grant = grant.original_owner(Arc::new(move || continuation.current()));
        let secrets = secrets.clone();
        let conn = conn.clone();
        tokio::spawn(async move {
            let success =
                secrets.delete_original_runtime(grant).await.is_ok() && record.owned_live();
            {
                let mut callbacks = record
                    .callback
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if success {
                    callbacks.done.insert(params.key);
                } else {
                    callbacks.failed = true;
                }
            }
            if !success {
                record.retain();
            }
            conn.respond_owned(
                id,
                if success {
                    Ok(serde_json::json!({}))
                } else {
                    Err(ErrorObject::new(
                        ErrorCode::Unavailable,
                        "original sign-out cleanup unavailable",
                    ))
                },
                record,
            );
        });
        return true;
    }
    let Some(value) = value else {
        for record in records {
            record.retain();
        }
        conn.respond(id, Err(error()));
        return true;
    };
    let account = value
        .get("params")
        .and_then(|p| p.get("account_id"))
        .and_then(Value::as_str);
    let Some(record) = records
        .into_iter()
        .find(|record| Some(record.account.as_str()) == account)
    else {
        return false;
    };
    let published = {
        let _publication = record
            .publication
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        record.published.load(Ordering::Acquire)
    };
    // The standard SDK emits this NON-ACK notification after its controlled
    // stop handler, before the stop reply. It belongs only to the privately
    // retained original final/positively published stop, and grants nothing.
    let stopped = {
        let _publication = record
            .publication
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        record.stop_published.load(Ordering::Acquire)
    };
    if value.as_object().is_some_and(|fields| fields.len() == 3)
        && value.get("id").is_none()
        && value["jsonrpc"] == "2.0"
        && value["method"] == "status"
        && value["params"]
            .as_object()
            .is_some_and(|fields| fields.len() == 3)
        && value["params"]["state"] == "disconnected"
        && value["params"]["reconnecting"] == false
        && stopped
        && record.stop_id.load(Ordering::Acquire) > 0
        && record.owned_live()
        && record
            .final_raw
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_some()
        && record
            .continuation()
            .is_some_and(|continuation| continuation.authentication_committed())
    {
        return true;
    }
    let valid = value.as_object().is_some_and(|fields| fields.len() == 4)
        && value["jsonrpc"] == "2.0"
        && value["method"] == "status"
        && id.is_some()
        && value["params"]
            .as_object()
            .is_some_and(|fields| fields.len() == 3)
        && value["params"]["state"] == "auth_required"
        && value["params"]["reconnecting"] == false;
    let Some(continuation) = record.continuation() else {
        record.retain();
        conn.respond_owned(id, Err(error()), record);
        return true;
    };
    let mut callbacks = record
        .callback
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let all_done = record
        .lock()
        .input
        .as_ref()
        .is_some_and(|input| match input {
            Input::Final { update, .. } => callbacks.done == *update.origin().runtime.keys(),
            _ => false,
        });
    if !valid
        || !published
        || !record.owned_live()
        || callbacks.failed
        || callbacks.auth_claimed
        || !all_done
    {
        callbacks.failed = true;
        drop(callbacks);
        let _ = registry
            .sign_out_lanes
            .check_scope(&conn.plugin_id, Some(record.account()));
        record.retain();
        conn.respond_owned(id, Err(error()), record);
        return true;
    }
    callbacks.auth_claimed = true;
    drop(callbacks);
    let registry = registry.clone();
    let conn = conn.clone();
    tokio::spawn(async move {
        let success = {
            let source = Arc::downgrade(&record);
            continuation
                .commit_auth_required(Arc::new(move || {
                    source.upgrade().is_some_and(|record| record.owned_live())
                }))
                .await
                .is_ok()
        } && record.owned_live();
        if success {
            let info = {
                let mut state = registry.lock();
                state
                    .get_mut(&conn.plugin_id)
                    .and_then(|entry| entry.accounts.get_mut(&record.account))
                    .map(|account| {
                        account.info.state = AccountState::AuthRequired;
                        account.info.reconnecting = false;
                        account.info.detail = None;
                        account.info.wanted = false;
                        account.info.clone()
                    })
            };
            if let Some(info) = info {
                continuation.publish_state(info.clone());
                let _ = registry.changes.send(StateChange::Account(info));
            }
        } else {
            record
                .callback
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .failed = true;
            record.retain();
        }
        conn.respond_owned(
            id,
            if success {
                Ok(serde_json::json!({}))
            } else {
                Err(ErrorObject::new(
                    ErrorCode::Unavailable,
                    "original authentication completion unavailable",
                ))
            },
            record,
        );
    });
    true
}

#[cfg(test)]
#[path = "sign_out_tests.rs"]
mod tests;

/// Actual original generic Native work. This is an ownership holder, never a
/// separate admission pool or sign-out permission. The original account lane
/// allocation survives public timeout, caller loss and malformed responses.
pub(super) struct OrdinaryCall {
    conn: std::sync::Weak<Conn>,
    id: i64,
    method: &'static str,
    _actual: Arc<super::super::sign_out_fence::Work>,
    auto_download: Option<Arc<crate::runtime::auto_download::AutoDownloadFrame>>,
    published: AtomicBool,
    publication: Mutex<()>,
}
impl OrdinaryCall {
    pub(super) fn new(
        conn: &Arc<Conn>,
        id: i64,
        method: &'static str,
        actual: Arc<super::super::sign_out_fence::Work>,
        auto_download: Option<Arc<crate::runtime::auto_download::AutoDownloadFrame>>,
    ) -> Arc<Self> {
        Arc::new(Self {
            conn: Arc::downgrade(conn),
            id,
            method,
            _actual: actual,
            auto_download,
            published: AtomicBool::new(false),
            publication: Mutex::new(()),
        })
    }

    pub(super) fn is_automatic(&self) -> bool {
        self.auto_download.is_some()
    }

    pub(super) fn matches_media_ready(&self, event: &ch_protocol::events::MediaReadyEvent) -> bool {
        self.auto_download.as_ref().is_some_and(|frame| frame.matches(event))
    }

    pub(super) fn was_published(&self) -> bool {
        let _publication = self.publication.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        self.published.load(Ordering::Acquire)
    }
}
impl FramePublication for OrdinaryCall {
    fn publication_gate(&self) -> Option<&Mutex<()>> {
        Some(&self.publication)
    }
    fn admit(&self) -> bool {
        let Some(conn) = self.conn.upgrade() else {
            return false;
        };
        if self.is_automatic() && conn.registry.upgrade().is_none() {
            return false;
        }
        let valid = conn.pending().get(&self.id).is_some_and(|p| {
            p.method == self.method
                && matches!(p.kind, PendingKind::Call)
                && Instant::now() < p.deadline
        });
        if !valid && !self.published.load(Ordering::Acquire) {
            conn.original_calls().remove(&self.id);
        }
        valid
    }
    fn published(&self) {
        self.published.store(true, Ordering::Release);
    }

    fn auto_download(&self) -> Option<(&crate::runtime::auto_download::AutoDownloadFrame, Arc<Registry>)> {
        Some((self.auto_download.as_deref()?, self.conn.upgrade()?.registry.upgrade()?))
    }

    fn refuse_publication(&self) {
        if let Some(conn) = self.conn.upgrade() {
            conn.original_calls().remove(&self.id);
            if let Some(pending) = conn.pending().remove(&self.id) {
                let _ = pending.reply.send(Err(ErrorObject::new(ErrorCode::Cancelled, "media source changed")));
            }
        }
    }
}
/// Only an original strict terminal frame or actual process/task teardown
/// releases generic Native ownership; an empty Pending map is never quiescence.
pub(super) fn observe_generic_response(conn: &Conn, raw: &[u8]) {
    let Some(fields) = photo_raw::members(raw) else {
        return;
    };
    if fields.len() != 3 || !photo_raw::unique(raw) {
        return;
    }
    let get = |key: &str| fields.iter().find(|(k, _)| k == key).map(|(_, v)| *v);
    if get("jsonrpc")
        .and_then(|v| serde_json::from_slice::<String>(v).ok())
        .as_deref()
        != Some("2.0")
    {
        return;
    }
    let Some(id) = get("id")
        .and_then(|v| serde_json::from_slice::<i64>(v).ok())
        .filter(|id| *id > 0)
    else {
        return;
    };
    let record = { conn.original_calls().get(&id).cloned() };
    let Some(record) = record else {
        return;
    };
    let _publication = record
        .publication
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if !record.published.load(Ordering::Acquire) {
        return;
    }
    let valid = if let Some(result) = get("result") {
        std::str::from_utf8(result).is_ok_and(|text| match record.method {
            "account.sign_out" => profile::validate_optional_result(text).is_ok(),
            "folders.set_rules" => {
                ch_protocol::folder_rules::validate_optional_result(text).is_ok()
            }
            "chats.reorder_pinned" => {
                ch_protocol::pinned_order::validate_optional_result(text).is_ok()
            }
            _ => true,
        })
    } else {
        get("error").is_some_and(|body| serde_json::from_slice::<ErrorObject>(body).is_ok())
    };
    if valid {
        conn.original_calls().remove(&id);
    }
}
