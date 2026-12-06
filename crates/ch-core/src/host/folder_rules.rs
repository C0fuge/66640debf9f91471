//! ADR0076 sealed original folder-rules read and one-use mutation settlement.
//! Scalar metadata and generic DTO values never construct this authority.
#![allow(missing_docs)]
use super::*;
use crate::runtime::AccountStorageObservation;
use ch_protocol::folder_rules as profile;

pub type FolderRulesWorkOwner = Arc<dyn Send + Sync>;
const METHODS: [&str; 2] = ["folders.preview_rules", "folders.set_rules"];

pub struct FolderRulesOrigin {
    connection: std::sync::Weak<Conn>,
    producer: super::super::NativeProducer,
    storage: AccountStorageObservation,
    self_id: String,
    folder_id: String,
    admitted_deadline: Instant,
    support: Support,
    epoch: CancellationToken,
}
impl FolderRulesOrigin {
    pub(crate) fn admitted_deadline(&self) -> Instant {
        self.admitted_deadline
    }
    pub(crate) fn plugin(&self) -> &str {
        self.producer.plugin()
    }
    pub fn account_id(&self) -> &str {
        self.producer.account()
    }
    pub fn folder_id(&self) -> &str {
        &self.folder_id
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
            folder_id: self.folder_id.clone(),
            admitted_deadline: self.admitted_deadline,
            support: self.support.clone(),
            epoch: self.epoch.clone(),
        }
    }
    fn current(&self, conn: &Conn) -> bool {
        !self.epoch.is_cancelled()
            && self.producer.live()
            && !self.storage.is_revoked()
            && self.storage.owner().enabled
            && self.producer.same_connection(&conn.producer)
            && conn.initialized.load(Ordering::Acquire)
            && conn.folder_rules_support_raw.load(Ordering::Acquire)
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

/// A received original folder definition, retaining the actual shared account job until
/// safe projection is complete. Native IDs and tuples stay behind this seam.
pub struct FolderRulesRead {
    review: FolderRulesReview,
    _actual: FolderRulesWorkOwner,
}
impl FolderRulesRead {
    pub fn folder(&self) -> Option<&profile::EditableFolder> {
        self.review.folder()
    }
    pub fn origin(&self) -> &FolderRulesOrigin {
        self.review.origin()
    }
    pub fn can_edit(&self) -> bool {
        self.review.can_edit()
    }
    pub fn expires_at(&self) -> Instant {
        self.review.expires_at()
    }
    pub fn is_current(&self) -> bool {
        self.review.is_current()
    }
    /// Drops actual work. The returned one-use authority holds metadata only.
    pub fn into_review(self) -> FolderRulesReview {
        self.review
    }
}
/// Noncloneable detached original observation. No constructor, serialization,
/// proof tuple accessor, account lookup or equal later DTO can recreate it.
pub struct FolderRulesReview {
    origin: FolderRulesOrigin,
    result: profile::FolderRulesPreviewResult,
    lineage: Arc<ReadLineage>,
    pub(crate) admission: CancellationToken,
    original_cancel: CancellationToken,
    deadline: Instant,
}
impl FolderRulesReview {
    pub fn origin(&self) -> &FolderRulesOrigin {
        &self.origin
    }
    pub fn folder(&self) -> Option<&profile::EditableFolder> {
        self.result.folder.as_ref()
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
        self.is_current() && self.result.can_edit
    }
    fn tuple(&self) -> Result<profile::FolderRulesReview, HostError> {
        if !self.result.can_edit {
            return Err(unavailable());
        }
        Ok(profile::FolderRulesReview {
            proof_id: self.result.proof_id.clone().ok_or_else(unavailable)?,
            read_id: self.lineage.id,
        })
    }
}
struct Completion {
    origin: FolderRulesOrigin,
    deadline: Instant,
    admission: CancellationToken,
    original_cancel: CancellationToken,
    cancel: CancellationToken,
    lineage: Arc<ReadLineage>,
    _actual: FolderRulesWorkOwner,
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
/// Only an original correlated final with its exact consumed tuple creates ACK.
pub struct FolderRulesAck {
    completion: Completion,
}
impl FolderRulesAck {
    pub fn origin(&self) -> &FolderRulesOrigin {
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
/// Immutable supplied-only rule changes over the sealed original definition facts.
pub struct FolderRulesUpdate {
    review: FolderRulesReview,
    params: profile::FolderRulesProfileParams,
    proposed: profile::EditableRules,
}
impl FolderRulesUpdate {
    pub fn origin(&self) -> &FolderRulesOrigin {
        self.review.origin()
    }
    pub fn expires_at(&self) -> Instant {
        self.review.expires_at()
    }
    pub fn is_current(&self) -> bool {
        self.review.can_edit()
    }
    pub fn before(&self) -> &profile::EditableFolder {
        self.review
            .folder()
            .expect("only a supported sealed folder creates an update")
    }
    pub fn changes(&self) -> &profile::RuleChanges {
        &self.params.rules
    }
    pub fn proposed(&self) -> &profile::EditableRules {
        &self.proposed
    }
    pub(crate) fn admission(&self) -> &CancellationToken {
        &self.review.admission
    }
    pub(crate) fn prepare(
        review: FolderRulesReview,
        changes: profile::RuleChanges,
    ) -> Result<Self, HostError> {
        let before = review.folder().ok_or_else(unavailable)?;
        let original = &before.rules;
        changes.validate().map_err(|_| invalid_changes())?;
        // Every supplied key must differ, even in a mixed changed/unchanged set.
        if changes
            .include_kinds
            .as_ref()
            .is_some_and(|v| v == &original.include_kinds)
            || changes
                .exclude_muted
                .is_some_and(|v| v == original.exclude_muted)
            || changes
                .exclude_read
                .is_some_and(|v| v == original.exclude_read)
            || changes
                .exclude_archived
                .is_some_and(|v| v == original.exclude_archived)
        {
            return Err(invalid_changes());
        }
        let proposed = profile::EditableRules {
            include_kinds: changes
                .include_kinds
                .clone()
                .unwrap_or_else(|| original.include_kinds.clone()),
            exclude_muted: changes.exclude_muted.unwrap_or(original.exclude_muted),
            exclude_read: changes.exclude_read.unwrap_or(original.exclude_read),
            exclude_archived: changes
                .exclude_archived
                .unwrap_or(original.exclude_archived),
        };
        if !original.supported_expression(&before.reference_counts)
            || !proposed.supported_expression(&before.reference_counts)
            || before.folder_id != review.origin.folder_id
        {
            return Err(invalid_changes());
        }
        let params = profile::FolderRulesProfileParams {
            account_id: review.origin.account_id().into(),
            folder_id: review.origin.folder_id.clone(),
            rules: changes,
            review: review.tuple()?,
        };
        params.validate().map_err(|_| invalid_changes())?;
        Ok(Self {
            review,
            params,
            proposed,
        })
    }
}
fn invalid_changes() -> HostError {
    HostError::code(
        ErrorCode::InvalidParams,
        "changed supported original folder rules required",
    )
}
pub(crate) enum Input {
    Capture {
        producer: super::super::NativeProducer,
        storage: Box<AccountStorageObservation>,
        folder_id: String,
        admitted_deadline: Instant,
    },
    Read {
        origin: Box<FolderRulesOrigin>,
        deadline: Instant,
        admission: CancellationToken,
    },
    Final {
        update: Box<FolderRulesUpdate>,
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
        origin: &FolderRulesOrigin,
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
    Origin(Box<FolderRulesOrigin>),
    Read(Box<FolderRulesRead>),
    Final(Box<FolderRulesAck>),
}
pub(crate) struct Call {
    pub input: Input,
    pub cancel: CancellationToken,
    pub actual: Option<FolderRulesWorkOwner>,
    pub reply: oneshot::Sender<Result<Output, HostError>>,
}
struct Work {
    input: Option<Input>,
    actual: Option<FolderRulesWorkOwner>,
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
                    let result = read_result(raw, self.id, &origin).ok_or_else(unavailable)?;
                    let lineage = Arc::new(ReadLineage {
                        id: self.id,
                        proof_id: result.proof_id.clone(),
                        collision: CancellationToken::new(),
                    });
                    let mut reads = self.connection.folder_rules_reads();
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
                    let read = FolderRulesRead {
                        review: FolderRulesReview {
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
                Input::Final { update, admission } => {
                    let FolderRulesUpdate { review, params, .. } = *update;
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
                    profile::decode_matching_profile_response(raw, self.id, tuple)
                        .map_err(|_| unavailable())?;
                    Ok(Output::Final(Box::new(FolderRulesAck { completion })))
                }
                Input::Capture { .. } => Err(unavailable()),
            }
        })();
        self.connection.folder_rule_jobs().remove(&self.id);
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
        let same=pending.get(&self.id).is_some_and(|p|p.method==self.method&&matches!(&p.kind,PendingKind::FolderRules(record) if std::ptr::eq(record.as_ref(),self)));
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
    HostError::code(ErrorCode::Unavailable, "original folder rules unavailable")
}
fn request(
    input: &Input,
) -> Result<(&FolderRulesOrigin, Instant, &CancellationToken, Value), HostError> {
    match input {
        Input::Read {
            origin,
            deadline,
            admission,
        } => Ok((
            origin,
            *deadline,
            admission,
            serde_json::to_value(profile::FolderRulesReadParams {
                account_id: origin.account_id().into(),
                folder_id: origin.folder_id.clone(),
            })
            .map_err(|_| unavailable())?,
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
    origin: &FolderRulesOrigin,
) -> Option<profile::FolderRulesPreviewResult> {
    profile::decode_read_response(raw, id)
        .ok()
        .filter(|result| {
            result
                .folder
                .as_ref()
                .is_none_or(|folder| folder.folder_id == origin.folder_id)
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
                    let reads = record.connection.folder_rules_reads();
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
        folder_id,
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
                .folder_rules_epochs
                .capture(producer.plugin(), producer.account());
            let origin = FolderRulesOrigin {
                connection: Arc::downgrade(conn),
                producer,
                storage: *storage,
                self_id,
                folder_id,
                admitted_deadline,
                support,
                epoch,
            };
            if !profile::canonical_folder_id(&origin.folder_id)
                || cancel.is_cancelled()
                || Instant::now() >= admitted_deadline
                || !origin.current(conn)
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
            || !origin.current(conn)
            || Support::capture(supervisor, conn).as_ref() != Some(&origin.support)
            || conn.leaves().len()
                + conn.own_profiles().len()
                + conn.folder_rule_jobs().len() + conn.sign_out_jobs().len()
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
        work: Mutex::new(Work {
            input: Some(input),
            actual,
            reply: Some(reply),
        }),
    });
    let (tx, _) = oneshot::channel();
    let mut pending = conn.pending();
    conn.folder_rule_jobs().insert(id, record.clone());
    pending.insert(
        id,
        Pending {
            owner: PendingOwner::default(),
            kind: PendingKind::FolderRules(record.clone()),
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
        conn.folder_rules_support_raw.store(true, Ordering::Release);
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
        photo_raw::members(body)
            .is_some_and(|members| members.iter().any(|(k, _)| k == "folder_rules"))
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
                "invalid optional folder rules acknowledgement",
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
        let mut reads = conn.folder_rules_reads();
        reads.retain(|_, r| r.strong_count() > 0);
        for id in &ids {
            if let Some(read) = reads.get(id).and_then(std::sync::Weak::upgrade) {
                read.collision.cancel();
            }
        }
    }
    let records: Vec<_> = {
        let work = conn.folder_rule_jobs();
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
                && matches!(&p.kind,PendingKind::FolderRules(actual) if Arc::ptr_eq(actual,record))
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
            || !conn.folder_rules_support_raw.load(Ordering::Acquire)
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
            (methods[0], "folders.rules.preview", 60, false),
            (methods[1], "folders.rules", 60, false),
        ] {
            if m.direction != ch_protocol::CallDirection::CoreToPlugin
                || m.capability != Some(cap)
                || m.timeout_seconds != timeout
                || m.progress != progress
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

#[cfg(test)]
#[path = "folder_rules_tests.rs"]
mod tests;
