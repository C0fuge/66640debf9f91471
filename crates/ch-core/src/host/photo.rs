//! One original managed source, attached ONLY at actual parent publication.
//! No serde/Clone implementation exists for any authority-bearing object here.
use super::*;
use crate::managed_stage::{
    RetainedPhotoSource, StagePublisher, VerifiedPhotoStage,
    manifest::{PhotoIntent, PhotoOperation},
};
use ch_protocol::group_photo::{
    GroupPhotoSource, GroupPreviewPhotoResult, SourcesGroupPhotoParams, SourcesGroupPhotoResult,
};

/// Original accepted native interval plus exact lease-free storage generation.
/// Capture before selection/review awaits and consume for preview; Host never
/// substitutes a new connection or current matching account for this object.
pub struct PhotoOrigin {
    producer: super::super::NativeProducer,
    storage: crate::runtime::AccountStorageObservation,
}
impl PhotoOrigin {
    pub(crate) fn storage(&self)->&crate::runtime::AccountStorageObservation { &self.storage }
    pub(crate) fn captured(
        producer: super::super::NativeProducer,
        storage: crate::runtime::AccountStorageObservation,
    ) -> Self {
        Self { producer, storage }
    }
    pub(crate) fn preview(
        &self,
        ready: VerifiedPhotoStage,
        deadline: Instant,
    ) -> Result<Input, HostError> {
        if self.storage != ready.owner_binding().observation()
            || self.storage.is_revoked()
            || !self.producer.live()
        {
            return Err(unavailable());
        }
        Ok(Input::Preview {
            ready: Box::new(ready),
            producer: self.producer.clone(),
            deadline,
        })
    }
}

/// Sealed metadata from an actually settled original preview; no FD/lease. Caller
/// JSON, a cached descriptor or a generic Host call cannot construct this object.
pub struct PhotoReview {
    manifest: crate::managed_stage::manifest::Manifest,
    storage: crate::runtime::AccountStorageObservation,
    producer: super::super::NativeProducer,
    native: GroupPreviewPhotoResult,
    deadline: Instant,
    support: Support,
}
impl PhotoReview {
    pub(crate) fn storage(&self)->&crate::runtime::AccountStorageObservation { &self.storage }
    pub fn preview(&self) -> &GroupPreviewPhotoResult {
        &self.native
    }
    pub fn manifest(&self) -> &crate::managed_stage::manifest::Manifest {
        &self.manifest
    }
    pub fn expires_at(&self) -> Instant {
        self.deadline
    }
}

/// Merely keeps the admitting consumer's ORIGINAL actual work (settings4 slot,
/// account/thread guard and storage owner) alive; it grants no source authority.
/// The future App passes its existing Actual owner here, never a new lane.
pub type PhotoWorkOwner = Arc<dyn Send + Sync>;

pub(crate) enum Input {
    Preview {
        ready: Box<VerifiedPhotoStage>,
        producer: super::super::NativeProducer,
        deadline: Instant,
    },
    Final {
        source: Box<RetainedPhotoSource>,
        review: Box<ReviewIdentity>,
    },
}
impl Input {
    pub(crate) fn account(&self)->&str {match self {Self::Preview {producer,..}=>producer.account(),Self::Final {review,..}=>review.producer.account()}}
    pub(crate) fn plugin(&self) -> &str {
        match self {
            Self::Preview { producer, .. } => producer.plugin(),
            Self::Final { review, .. } => review.producer.plugin(),
        }
    }
}
pub(crate) struct ReviewIdentity {
    producer: super::super::NativeProducer,
    native: GroupPreviewPhotoResult,
    deadline: Instant,
    support: Support,
}
pub(crate) enum Output {
    Preview(Box<PhotoReview>),
    Final(Value),
}
pub(crate) struct Call {
    pub input: Input,
    pub cancel: CancellationToken,
    pub actual: PhotoWorkOwner,
    pub reply: oneshot::Sender<Result<Output, HostError>>,
}

#[derive(Clone, PartialEq)]
struct Support {
    manifest: ch_protocol::manifest::Manifest,
    api: String,
    plugin: Option<String>,
    capabilities: ch_protocol::Capabilities,
    methods: [ch_protocol::MethodInfo; 4],
}
impl Support {
    fn capture(supervisor: &Supervisor, conn: &Conn) -> Option<Self> {
        fn version(api: &str) -> bool {
            ch_protocol::ApiVersion::parse(api).is_ok_and(|v| v.major == 1 && v.minor >= 8)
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
        if conn.photo_jobs.is_none()
            || !conn.photo_support_raw.load(Ordering::Acquire)
            || !conn.initialized.load(Ordering::Acquire)
            || !version(ch_protocol::API_VERSION)
            || !version(&manifest.api_version)
            || !version(&api_version)
            || !capabilities.group_photo_upload_supported()
            || !["chat.get", "group.photo"]
                .iter()
                .all(|key| matches!(capabilities.get(key), Some(ch_protocol::Flag::Bool(true))))
        {
            return None;
        }
        let methods = [
            *ch_protocol::method("chats.get")?,
            *ch_protocol::method("group.edit_photo")?,
            *ch_protocol::method("group.preview_photo")?,
            *ch_protocol::method("sources.group_photo")?,
        ];
        let expected = [
            (
                "chats.get",
                ch_protocol::CallDirection::CoreToPlugin,
                Some("chat.get"),
                60,
                false,
            ),
            (
                "group.edit_photo",
                ch_protocol::CallDirection::CoreToPlugin,
                Some("group.photo"),
                600,
                true,
            ),
            (
                "group.preview_photo",
                ch_protocol::CallDirection::CoreToPlugin,
                Some("group.photo.upload"),
                60,
                false,
            ),
            (
                "sources.group_photo",
                ch_protocol::CallDirection::PluginToCore,
                Some("group.photo.upload"),
                30,
                false,
            ),
        ];
        if methods
            .iter()
            .zip(expected)
            .any(|(m, (name, direction, cap, seconds, progress))| {
                m.name != name
                    || m.direction != direction
                    || m.capability != cap
                    || m.timeout_seconds != seconds
                    || m.progress != progress
                    || m.schema
                        != if name == "chats.get" {
                            "chats.json"
                        } else {
                            "groups.json"
                        }
                    || !m.gated_params.is_empty()
            })
        {
            return None;
        }
        Some(Self {
            manifest: manifest.clone(),
            api: api_version,
            plugin: plugin_version,
            capabilities: (*capabilities).clone(),
            methods,
        })
    }
}

enum Owner {
    Ready(Box<VerifiedPhotoStage>),
    Retained(Box<RetainedPhotoSource>),
}
struct PhotoSourcePermit {
    owner: Owner,
    producer: super::super::NativeProducer,
    path: String,
    source: GroupPhotoSource,
    account: String,
    chat: String,
    context: Option<String>,
    deadline: Instant,
    support: Support,
    cancel: CancellationToken,
    _actual: PhotoWorkOwner,
}
impl PhotoSourcePermit {
    fn new(
        input: Input,
        cancel: CancellationToken,
        actual: PhotoWorkOwner,
        support: Support,
    ) -> Result<Self, HostError> {
        let (owner, producer, context, deadline, old_support, expected) = match input {
            Input::Preview {
                ready,
                producer,
                deadline,
            } => (Owner::Ready(ready), producer, None, deadline, None, None),
            Input::Final { source, review } => (
                Owner::Retained(source),
                review.producer,
                Some(review.native.context),
                review.deadline,
                Some(review.support),
                Some(review.native.source),
            ),
        };
        if old_support.is_some_and(|old| old != support) {
            return Err(unavailable());
        }
        let (manifest, binding, path) = match &owner {
            Owner::Ready(ready) => (ready.manifest(), ready.owner_binding(), ready.path()),
            Owner::Retained(source) => (
                source.manifest(),
                source.owner_binding(),
                source.path().to_owned(),
            ),
        };
        let source = manifest.photo_source().map_err(|_| unavailable())?;
        if expected.is_some_and(|expected| expected != source)
            || binding.is_revoked()
            || manifest.scope.plugin != producer.plugin()
            || manifest.scope.account != producer.account()
            || manifest.scope.topic.is_some()
            || binding.owner().account_id != manifest.scope.account
            || binding.owner().plugin_id != manifest.scope.plugin
            || binding.owner().created_at != manifest.scope.account_created
            || cancel.is_cancelled()
            || !producer.live()
            || deadline <= Instant::now()
        {
            return Err(unavailable());
        }
        if !path.is_absolute()
            || path.components().any(|component| {
                matches!(
                    component,
                    std::path::Component::CurDir | std::path::Component::ParentDir
                )
            })
        {
            return Err(unavailable());
        }
        let path = path
            .to_str()
            .filter(|path| !path.is_empty() && path.len() <= 4096 && !path.contains('\0'))
            .ok_or_else(unavailable)?
            .to_owned();
        Ok(Self {
            account: manifest.scope.account.clone(),
            chat: manifest.scope.chat.clone(),
            owner,
            producer,
            path,
            source,
            context,
            deadline,
            support,
            cancel,
            _actual: actual,
        })
    }
    fn method(&self) -> &'static str {
        if self.context.is_some() {
            "group.edit_photo"
        } else {
            "group.preview_photo"
        }
    }
    fn live(&self, conn: &Conn) -> bool {
        !self.cancel.is_cancelled()
            && self.deadline > Instant::now()
            && self.producer.same_connection(&conn.producer)
            && conn.initialized.load(Ordering::Acquire)
            && conn
                .origins
                .as_ref()
                .and_then(|origins| origins.freeze(&self.account))
                .is_some_and(|origin| origin.same(&self.producer.origin()))
            && match &self.owner {
                Owner::Ready(owner) => !owner.owner_binding().is_revoked(),
                Owner::Retained(owner) => !owner.owner_binding().is_revoked(),
            }
    }
}

struct Work {
    permit: Option<Arc<PhotoSourcePermit>>,
    callback_used: bool,
    callback_running: bool,
    callback_ok: bool,
    completed: Option<(Result<Value, ErrorObject>, bool)>,
    reply: Option<oneshot::Sender<Result<Output, HostError>>>,
}
/// Conn owns this bounded work record independently from Pending. The back-edge
/// deliberately keeps missing-completion work draining even if every waiter drops.
/// Only actual original response/process drain plus callback settlement breaks it.
pub(super) struct Record {
    connection: Arc<Conn>,
    id: i64,
    phase: photo_raw::Phase,
    work: Mutex<Work>,
    finished: CancellationToken,
}
impl Record {
    fn lock(&self) -> std::sync::MutexGuard<'_, Work> {
        self.work
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
    pub(super) fn phase(&self) -> photo_raw::Phase {
        self.phase
    }
    pub(super) fn cancel(&self) {
        let mut work = self.lock();
        if let Some(permit) = &work.permit {
            permit.cancel.cancel();
        }
        if let Some(reply) = work.reply.take() {
            let _ = reply.send(Err(unavailable()));
        }
    }
    pub(super) fn complete(self: &Arc<Self>, result: Result<Value, ErrorObject>) {
        self.settle(result, true);
    }
    pub(super) fn closed(self: &Arc<Self>, error: ErrorObject) {
        self.settle(Err(error), false);
    }
    fn settle(self: &Arc<Self>, result: Result<Value, ErrorObject>, native:bool) {
        {
            let mut work = self.lock();
            if work.completed.is_none() {
                work.completed = Some((result,native));
            }
        }
        self.finish();
    }
    fn finish(self: &Arc<Self>) {
        let (permit, result, reply, used, ok) = {
            let mut work = self.lock();
            if work.callback_running || work.completed.is_none() || work.permit.is_none() {
                return;
            }
            (
                work.permit.take().unwrap(),
                work.completed.take().unwrap(),
                work.reply.take(),
                work.callback_used,
                work.callback_ok,
            )
        };
        // No callback task can still hold an Arc after callback_running clears.
        // If that invariant is ever broken, retain/drain instead of closing FDs.
        let permit = match Arc::try_unwrap(permit) {
            Ok(permit) => permit,
            Err(permit) => {
                let mut work = self.lock();
                work.permit = Some(permit);
                work.completed = Some(result);
                work.reply = reply;
                return;
            }
        };
        let output = (|| {
            let (result,native)=result;
            let value = result.map_err(|error| if native {HostError::PhotoSettled(Box::new(error))}else{HostError::rpc(error)})?;
            if !used || !ok || !permit.live(&self.connection) {
                return Err(unavailable());
            }
            match permit.owner {
                Owner::Ready(ready) => {
                    let native: GroupPreviewPhotoResult = serde_json::from_value(value)?;
                    if native.source != permit.source {
                        return Err(unavailable());
                    }
                    Ok(Output::Preview(Box::new(PhotoReview {
                        manifest: ready.manifest().clone(),
                        storage: ready.owner_binding().observation(),
                        producer: permit.producer,
                        native,
                        deadline: permit.deadline,
                        support: permit.support,
                    })))
                }
                Owner::Retained(_) => {
                    if value.as_object().is_some_and(|v| v.is_empty()) {
                        Ok(Output::Final(value))
                    } else {
                        Err(unavailable())
                    }
                }
            }
        })();
        self.connection.photos().remove(&self.id);
        self.finished.cancel();
        if let Some(reply) = reply {
            let _ = reply.send(output);
        }
        // permit.actual drops here, after original native completion AND actual
        // callback finish. Durable source/catalog charges remain retained.
    }
}
fn unavailable() -> HostError {
    HostError::code(ErrorCode::NotSupported, "original photo source unavailable")
}

pub(super) fn publish(supervisor: &Supervisor, conn: &Arc<Conn>, call: Call) {
    let Call {
        input,
        cancel,
        actual,
        reply,
    } = call;
    let admitted = (|| {
        let support = Support::capture(supervisor, conn).ok_or_else(unavailable)?;
        let permit = PhotoSourcePermit::new(input, cancel.clone(), actual, support)?;
        if !permit.live(conn) || conn.photos().len() >= 4 {
            return Err(unavailable());
        }
        let registry = supervisor.registry.lock();
        let accepted = registry
            .get(&conn.plugin_id)
            .and_then(|entry| entry.accounts.get(&permit.account));
        if accepted.is_none_or(|record| {
            !record.info.wanted
                || record.info.phase != AccountPhase::Running
                || record
                    .start
                    .as_ref()
                    .and_then(|s| s.owner.as_ref())
                    .is_none_or(|owner| {
                        owner.observed
                            != match &permit.owner {
                                Owner::Ready(v) => v.owner_binding().observation(),
                                Owner::Retained(v) => v.owner_binding().observation(),
                            }
                    })
        }) {
            return Err(unavailable());
        }
        drop(registry);
        let id = NEXT_REQUEST_ID.fetch_add(1, Ordering::Relaxed);
        if id <= 0 {
            return Err(unavailable());
        }
        let method = permit.method();
        let timeout = supervisor
            .config
            .request_timeout(method)
            .min(permit.deadline.saturating_duration_since(Instant::now()));
        let params = serde_json::json!({"account_id":permit.account,"chat_id":permit.chat,"path":permit.path});
        let frame = encode(&Request::new(id, method, params))?;
        Ok((permit, id, method, timeout, frame))
    })();
    let (permit, id, method, timeout, frame) = match admitted {
        Ok(v) => v,
        Err(error) => {
            let _ = reply.send(Err(error));
            return;
        }
    };
    let record = Arc::new(Record {
        connection: conn.clone(),
        id,
        phase: if method == "group.preview_photo" {
            photo_raw::Phase::Preview
        } else {
            photo_raw::Phase::Final
        },
        finished: CancellationToken::new(),
        work: Mutex::new(Work {
            permit: Some(Arc::new(permit)),
            callback_used: false,
            callback_running: false,
            callback_ok: false,
            completed: None,
            reply: Some(reply),
        }),
    });
    let (tx, _rx) = oneshot::channel();
    let mut pending = conn.pending();
    conn.photos().insert(id, record.clone());
    pending.insert(
        id,
        Pending {
            owner: PendingOwner::default(),
            kind: PendingKind::Photo(record.clone()),
            method,
            deadline: Instant::now() + timeout,
            timeout,
            reply: tx,
            _done: None,
        },
    );
    // Same short reservation attaches authority and publishes the actual frame.
    if !record
        .lock()
        .permit
        .as_ref()
        .is_some_and(|permit| permit.live(conn))
        || !conn.send_frame(frame)
    {
        pending.remove(&id);
        drop(pending);
        record.closed(ErrorObject::new(
            ErrorCode::Cancelled,
            "photo frame not published",
        ));
        return;
    }
    drop(pending);
    tokio::spawn(async move {
        tokio::select! { _=cancel.cancelled()=>{},_=record.finished.cancelled()=>return }
        // Cancellation is a permanent callback veto, but cannot release owners.
        if record.connection.pending().contains_key(&id) {
            record.cancel();
            record.connection.send_cancel(id);
        }
    });
}

pub(super) fn callback(conn: &Arc<Conn>, params: SourcesGroupPhotoParams, id: RequestId) {
    let record = {
        let record = {
            let pending = conn.pending();
            match pending.get(&params.parent_request_id) {
                Some(Pending {
                    kind: PendingKind::Photo(record),
                    ..
                }) => Some(record.clone()),
                _ => None,
            }
        };
        let Some(record) = record else {
            conn.respond(
                Some(id),
                Err(ErrorObject::new(
                    ErrorCode::NotSupported,
                    "no original photo parent",
                )),
            );
            return;
        };
        let mut work = record.lock();
        if work.callback_used
            || work
                .permit
                .as_ref()
                .is_none_or(|p| p.account != params.account_id || !p.live(conn))
        {
            conn.respond(
                Some(id),
                Err(ErrorObject::new(
                    ErrorCode::NotSupported,
                    "original photo callback refused",
                )),
            );
            return;
        }
        let pending = conn.pending();
        if !matches!(pending.get(&params.parent_request_id),Some(Pending {kind:PendingKind::Photo(current),..}) if Arc::ptr_eq(current,&record))
        {
            conn.respond(
                Some(id),
                Err(ErrorObject::new(
                    ErrorCode::NotSupported,
                    "photo parent no longer live",
                )),
            );
            return;
        }
        work.callback_used = true;
        work.callback_running = true;
        drop(work);
        record.clone()
    };
    let Some(jobs) = &conn.photo_jobs else {
        {
            let mut work = record.lock();
            work.callback_running = false;
        }
        record.cancel();
        record.finish();
        return;
    };
    let jobs = jobs.clone();
    let connection = conn.clone();
    let callback_deadline = Instant::now() + conn.photo_callback_timeout;
    tokio::spawn(async move {
        // Child work of the admitted parent. No settings/native slot acquired.
        // The real bounded blocking worker keeps the SAME record through IO.
        let worker = record.clone();
        let result = jobs
            .run(move || {
                // The permit itself is non-Clone. Sharing its original immutable
                // owner with this counted child cannot mint another callback grant.
                let permit = worker.lock().permit.as_ref().cloned();
                (|| {
                    let permit = permit.as_ref().ok_or_else(unavailable)?;
                    if !permit.live(&worker.connection)
                        || Instant::now() >= callback_deadline
                        || !worker.connection.pending().contains_key(&worker.id)
                    {
                        return Err(unavailable());
                    }
                    let (review_context, bytes_base64) = match &permit.owner {
                        Owner::Ready(ready) => {
                            ready.recheck_photo_metadata().map_err(|_| unavailable())?;
                            (None, None)
                        }
                        Owner::Retained(source) => {
                            source.recheck_photo_transfer().map_err(|_| unavailable())?;
                            (
                                permit.context.clone(),
                                Some(base64(source.snapshot().bytes())),
                            )
                        }
                    };
                    if !permit.live(&worker.connection)
                        || Instant::now() >= callback_deadline
                        || !worker.connection.pending().contains_key(&worker.id)
                    {
                        return Err(unavailable());
                    }
                    let remaining = permit
                        .deadline
                        .saturating_duration_since(Instant::now())
                        .as_millis();
                    let response = SourcesGroupPhotoResult {
                        path: permit.path.clone(),
                        source: permit.source.clone(),
                        review_context,
                        bytes_base64,
                        remaining_ms: remaining.min(600000) as i64,
                    };
                    response
                        .validate_parent(
                            permit.method(),
                            &permit.path,
                            &permit.source,
                            permit.context.as_deref(),
                        )
                        .map_err(|_| unavailable())?;
                    let encoded = serde_json::to_vec(&response)?;
                    if encoded.len() > ch_protocol::group_photo::MAX_GROUP_PHOTO_SOURCE_RESULT_BYTES
                    {
                        return Err(unavailable());
                    }
                    Ok::<_, HostError>(serde_json::from_slice::<Value>(&encoded)?)
                })()
            })
            .await;
        let mut result = result.unwrap_or_else(|_| Err(unavailable()));
        if Instant::now() >= callback_deadline
            || !record
                .lock()
                .permit
                .as_ref()
                .is_some_and(|permit| permit.live(&connection))
            || !connection.pending().contains_key(&record.id)
        {
            result = Err(unavailable());
        }
        let ok = result.is_ok();
        let response = match result {
            Ok(value) => Response::ok(id, value),
            Err(_) => Response::err(
                Some(id),
                ErrorObject::new(ErrorCode::NotSupported, "original photo source unavailable"),
            ),
        };
        let published = connection.send_json(&response);
        {
            let mut work = record.lock();
            work.callback_running = false;
            work.callback_ok = ok && published;
        }
        record.finish();
    });
}
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let a = chunk[0];
        let b = chunk.get(1).copied().unwrap_or(0);
        let c = chunk.get(2).copied().unwrap_or(0);
        out.push(ALPHABET[(a >> 2) as usize] as char);
        out.push(ALPHABET[(((a & 3) << 4) | (b >> 4)) as usize] as char);
        out.push(if chunk.len() > 1 {
            ALPHABET[(((b & 15) << 2) | (c >> 6)) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            ALPHABET[(c & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

impl PhotoReview {
    pub(crate) async fn retain(
        self,
        publisher: &StagePublisher,
        sources: Arc<crate::managed_sources::ManagedSources>,
        attempt: String,
    ) -> Result<Input, HostError> {
        if !self.producer.live() || self.deadline <= Instant::now() {
            return Err(unavailable());
        }
        let operation = match self.native.operation.as_str() {
            "set" => PhotoOperation::Set,
            "replace" => PhotoOperation::Replace,
            _ => return Err(unavailable()),
        };
        // Sealed live preview metadata is the only positive authority here. A
        // current matching owner or recovered manifest cannot reconstruct it.
        let binding = publisher.reacquire_photo_review(&self.storage).await.map_err(|_| unavailable())?;
        if !self.producer.live() || self.deadline <= Instant::now() { return Err(unavailable()); }
        let ready = publisher.verify_group_photo_ready(binding, self.manifest.stage_id.clone()).await.map_err(|_| unavailable())?;
        if ready.manifest() != &self.manifest || !self.producer.live() || self.deadline <= Instant::now() { return Err(unavailable()); }
        let claim = publisher
            .claim_group_photo(
                ready,
                PhotoIntent {
                    attempt_id: attempt,
                    operation,
                },
            )
            .await
            .map_err(|_| unavailable())?;
        if !self.producer.live() || self.deadline <= Instant::now() {return Err(unavailable());}
        let source = publisher
            .retain_photo_claim(claim, sources)
            .await
            .map_err(|_| unavailable())?;
        if !self.producer.live() || self.deadline <= Instant::now() {return Err(unavailable());}
        Ok(Input::Final {
            source: Box::new(source),
            review: Box::new(ReviewIdentity {
                producer: self.producer,
                native: self.native,
                deadline: self.deadline,
                support: self.support,
            }),
        })
    }
}

#[cfg(test)]
#[path = "photo_tests.rs"]
mod tests;
