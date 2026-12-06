//! Original selection -> pure sealed preview -> one nonreplayable attempt.
use super::group_metadata::{Original, bounded, scope};
use super::*;
use ch_core::host::{HostError, PhotoReview, PluginState};
use futures_util::FutureExt;
use std::panic::AssertUnwindSafe;
const UPLOAD_TTL: Duration = Duration::from_secs(600);
#[derive(Clone, PartialEq)]
struct Support {
    manifest: ch_protocol::manifest::Manifest,
    api: String,
    version: Option<String>,
    methods: [ch_protocol::MethodInfo; 4],
}
impl Support {
    fn capture(core: &Core, original: &Original) -> Option<Self> {
        fn version(v: &str) -> bool {
            ch_protocol::ApiVersion::parse(v).is_ok_and(|v| v.major == 1 && v.minor >= 8)
        }
        let t = &original.target;
        if t.row.kind != "group"
            || !version(ch_protocol::API_VERSION)
            || !t.caps.group_photo_upload_supported()
            || !["chat.get", "group.photo"]
                .iter()
                .all(|k| matches!(t.caps.get(k), Some(ch_protocol::Flag::Bool(true))))
        {
            return None;
        }
        let plugin = core.host().plugin(&t.owner.plugin_id)?;
        let manifest = plugin.info.manifest?;
        let PluginState::Running {
            api_version,
            plugin_version,
            capabilities,
        } = plugin.state
        else {
            return None;
        };
        if !version(&manifest.api_version)
            || !version(&api_version)
            || !Arc::ptr_eq(&capabilities, &t.caps)
        {
            return None;
        }
        let methods = [
            *ch_protocol::method("chats.get")?,
            *ch_protocol::method("group.edit_photo")?,
            *ch_protocol::method("group.preview_photo")?,
            *ch_protocol::method("sources.group_photo")?,
        ];
        for (m, (name, direction, cap, timeout, progress)) in methods.iter().zip([
            (
                "chats.get",
                ch_protocol::CallDirection::CoreToPlugin,
                "chat.get",
                60,
                false,
            ),
            (
                "group.edit_photo",
                ch_protocol::CallDirection::CoreToPlugin,
                "group.photo",
                600,
                true,
            ),
            (
                "group.preview_photo",
                ch_protocol::CallDirection::CoreToPlugin,
                "group.photo.upload",
                60,
                false,
            ),
            (
                "sources.group_photo",
                ch_protocol::CallDirection::PluginToCore,
                "group.photo.upload",
                30,
                false,
            ),
        ]) {
            if m.name != name
                || m.direction != direction
                || m.capability != Some(cap)
                || m.timeout_seconds != timeout
                || m.progress != progress
                || !m.gated_params.is_empty()
                || m.schema
                    != if name == "chats.get" {
                        "chats.json"
                    } else {
                        "groups.json"
                    }
            {
                return None;
            }
        }
        Some(Self {
            manifest,
            api: api_version,
            version: plugin_version,
            methods,
        })
    }
}
fn id(v: &str) -> bool {
    v.len() == 32
        && v.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
pub(super) struct Proof {
    original: Original,
    support: Support,
    selection: String,
    review: PhotoReview,
    expires: Instant,
}
impl Proof {
    pub(super) fn account(&self) -> &str {
        &self.original.target.thread.account_id
    }
    #[cfg(target_os="linux")]
    pub(super) fn thread(&self)->&Thread {&self.original.target.thread}
    pub(super) fn retained(&self) -> bool {
        self.expires > Instant::now()
            && !self.original.target.original.is_revoked()
            && !self.original.target.run.is_cancelled()
    }
}
pub(super) struct Receipt {
    pub(super) status: &'static str,
}
struct Job {
    original: Original,
    support: Support,
    expires: Instant,
}
impl Job {
    fn check(&self, core: &Core, cancel: &CancellationToken) -> Result<()> {
        self.original.live(core)?;
        if cancel.is_cancelled() || self.expires <= Instant::now() {
            return Err(Failure::Unavailable);
        }
        if Some(self.support.clone()) != Support::capture(core, &self.original) {
            return Err(Failure::Conflict);
        }
        Ok(())
    }
}
struct Caller(CancellationToken);
impl Drop for Caller {
    fn drop(&mut self) {
        self.0.cancel();
    }
}
async fn check_db(
    core: &Arc<Core>,
    job: &Job,
    cancel: &CancellationToken,
    actual: Arc<Actual>,
) -> Result<()> {
    job.check(core, cancel)?;
    let original = job.original.clone();
    let current = core.clone();
    let token = cancel.clone();
    let expires = job.expires;
    core.ingest()
        .with_ingest(move |ingest| {
            let _actual = actual;
            original.live(&current)?;
            if token.is_cancelled() || expires <= Instant::now() {
                return Err(Failure::Unavailable);
            }
            original.target.exists(ingest.db())?;
            let owner = ch_db::get_account(ingest.db().conn(), &original.target.owner.account_id)?
                .ok_or(Failure::Missing)?;
            if owner.label != original.target.owner.label {
                return Err(Failure::Conflict);
            }
            original.live(&current)
        })
        .await??;
    job.check(core, cancel)
}
impl App {
    pub(crate) async fn start_group_photo_selection(
        &self,
        thread: Thread,
        key: String,
    ) -> Result<Value> {
        self.admit_sign_out_sibling(&thread.account_id);
        let existing = self.ingress.get_photo(thread.clone(), key.clone()).await?;
        if !existing.is_null() {
            return Ok(existing);
        }
        if !scope(&thread) {
            return Err(Failure::Invalid);
        }
        let original =
            Original::capture_group_photo(&self.core, self.chat_settings_target(thread).await?)?;
        if Support::capture(&self.core, &original).is_none() {
            return Err(Failure::Unsupported);
        }
        // Opaque initialized producer + lease-free storage generation captured
        // before any chooser/review await. This is never recaptured for the receipt.
        let origin = self
            .core
            .host()
            .capture_group_photo_origin(original.target.original.clone())
            .await
            .map_err(|e| Failure::from(&e))?;
        original.live(&self.core)?;
        if self
            .chat_flags
            .state()
            .accounts
            .contains(&original.target.thread.account_id)
        {
            return Err(Failure::Conflict);
        }
        self.chat_flags
            .invalidate_group_account(&original.target.thread.account_id);
        self.ingress.start_photo(original, origin, key).await
    }
    pub(crate) async fn group_photo_upload(
        &self,
        thread: Thread,
        selection: String,
        context: Option<String>,
    ) -> Result<Value> {
        self.admit_sign_out_sibling(&thread.account_id);
        // Pure admission anchor precedes lock wait, local IO and network.
        let admitted = Instant::now();
        if !scope(&thread)
            || !id(&selection)
            || context.as_deref().is_some_and(|c| !id(c) || c == selection)
        {
            return Err(Failure::Invalid);
        }
        let svc = self.chat_flags.clone();
        let permit = svc
            .slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| Failure::Conflict)?;
        let guard = self.action_lock(&thread).await?;
        let (account, proof) = svc.admit_account(&thread.account_id, |state| {
            if let Some(context) = &context {
                let proof = state
                    .photo_upload
                    .get(context)
                    .filter(|p| {
                        p.original.target.thread == thread
                            && p.selection == selection
                            && p.retained()
                    })
                    .ok_or(Failure::Conflict)?;
                proof.original.live(&self.core)?;
                if Some(proof.support.clone()) != Support::capture(&self.core, &proof.original) {
                    return Err(Failure::Conflict);
                }
                self.ingress.claim_photo_selection(&thread, &selection)?;
                // Consume EXACT selected proof before invalidating siblings.
                let proof = state
                    .photo_upload
                    .remove(context)
                    .ok_or(Failure::Conflict)?;
                state
                    .photo_receipts
                    .insert(context.clone(), Receipt { status: "pending" });
                Ok(Some(proof))
            } else {
                state.prune_group_proofs();
                if state.group_proof_count() >= LIMIT {
                    return Err(Failure::Conflict);
                }
                Ok(None)
            }
        })?;
        let is_write = proof.is_some();
        let (original, support, expires) = if let Some(p) = &proof {
            (p.original.clone(), p.support.clone(), p.expires)
        } else {
            let original = self.ingress.photo_original(&thread, &selection)?;
            let support = Support::capture(&self.core, &original).ok_or(Failure::Unsupported)?;
            (original, support, admitted + UPLOAD_TTL)
        };
        let job = Job {
            original,
            support,
            expires,
        };
        let cancel = job.original.target.run.child_token();
        let _caller = Caller(cancel.clone());
        if let Err(error) = job.check(&self.core, &cancel) {
            if let Some(key) = &context
                && let Some(r) = svc.state().photo_receipts.get_mut(key)
            {
                r.status = "refused";
            }
            return Err(error);
        }
        let core = self.core.clone();
        let service = svc.clone();
        let ingress = self.ingress.clone();
        let selected = selection.clone();
        let receipt = context.clone();
        let worker_cancel = cancel.clone();
        let (send, receive) = oneshot::channel();
        {
            let mut state = svc.state();
            if state.closed {
                return Err(Failure::Unavailable);
            }
            state.tasks.retain(|t| !t.handle.is_finished());
            let handle = tokio::spawn(async move {
                let result = async {
                    job.check(&core, &worker_cancel)?;
                    let binding = core
                        .accounts()
                        .storage_binding_for_observation(&job.original.target.original)
                        .await?;
                    let actual = Arc::new(Actual {
                        _account: account,
                        _guard: Some(guard),
                        _permit: permit,
                        _binding: binding,
                    });
                    check_db(&core, &job, &worker_cancel, actual.clone()).await?;
                    let result = AssertUnwindSafe(async {
                        if let Some(proof) = proof {
                            upload(
                                &core,
                                &ingress,
                                &job,
                                &selected,
                                proof.review,
                                worker_cancel,
                                actual,
                            )
                            .await
                        } else {
                            preview(
                                &core,
                                &service,
                                &ingress,
                                &job,
                                &selected,
                                worker_cancel,
                                actual,
                            )
                            .await
                        }
                    })
                    .catch_unwind()
                    .await;
                    match result {
                        Ok(v) => v,
                        Err(_) if is_write => Err(Failure::OutcomeUnknown),
                        Err(_) => Err(Failure::Internal),
                    }
                }
                .await;
                if let Some(receipt) = receipt
                    && let Some(r) = service.state().photo_receipts.get_mut(&receipt)
                {
                    r.status = match &result {
                        Ok(_) => "acknowledged",
                        Err(Failure::OutcomeUnknown) => "unknown",
                        Err(_) => "refused",
                    };
                }
                if !is_write {
                    ingress.photo_state(&selected, "ready");
                }
                let _ = send.send(result);
            });
            state.tasks.push(Task { cancel, handle });
        }
        receive.await.map_err(|_| {
            if is_write {
                Failure::OutcomeUnknown
            } else {
                Failure::Unavailable
            }
        })?
    }
}
async fn preview(
    core: &Arc<Core>,
    svc: &Service,
    ingress: &Arc<crate::ingress::Service>,
    job: &Job,
    selection: &str,
    cancel: CancellationToken,
    actual: Arc<Actual>,
) -> Result<Value> {
    let (_original, origin, manifest) =
        ingress.take_photo(&job.original.target.thread, selection)?;
    check_db(core, job, &cancel, actual.clone()).await?;
    let ready = ingress
        .verify_photo(&job.original, selection, job.expires, &cancel)
        .await?;
    if ready.manifest() != &manifest {
        return Err(Failure::Conflict);
    }
    check_db(core, job, &cancel, actual.clone()).await?;
    let review = core
        .host()
        .preview_group_photo_until(&origin, ready, cancel.clone(), actual.clone(), job.expires)
        .await
        .map_err(|e| Failure::from(&e))?;
    check_db(core, job, &cancel, actual).await?;
    if review.expires_at() > job.expires || review.manifest() != &manifest {
        return Err(Failure::Conflict);
    }
    let native = review.preview();
    let image = manifest.image.as_ref().ok_or(Failure::Internal)?;
    let mut state = svc.state();
    if state.closed {
        return Err(Failure::Unavailable);
    }
    job.check(core, &cancel)?;
    state.prune_group_proofs();
    if state.group_proof_count() >= LIMIT {
        return Err(Failure::Conflict);
    }
    let context = token().map_err(|_| Failure::Internal)?;
    if context == selection || context == native.context || state.group_token_exists(&context) {
        return Err(Failure::Internal);
    }
    let value = json!({"thread":job.original.target.thread,"selection":selection,"context":context,"title":native.title,"kind":"supergroup","current":native.current,"operation":native.operation,"name":manifest.name,"size":manifest.size,"width":image.width,"height":image.height});
    bounded(&value, 128 * 1024)?;
    state.photo_upload.insert(
        context,
        Proof {
            original: job.original.clone(),
            support: job.support.clone(),
            selection: selection.into(),
            expires: review.expires_at(),
            review,
        },
    );
    Ok(value)
}
fn native_failure(error: &HostError) -> Failure {
    if let HostError::PhotoSettled(error) = error {
        if error.data.as_ref().is_some_and(|d| {
            d.reason.as_deref() == Some("outcome_unknown")
                || d.extra.get("outcome").and_then(Value::as_str) == Some("unknown")
                || ["outcome_unknown", "outcomeUnknown"]
                    .iter()
                    .any(|k| d.extra.get(*k).and_then(Value::as_bool) == Some(true))
        }) {
            return Failure::OutcomeUnknown;
        }
        if let Some(detail) = error
            .data
            .as_ref()
            .filter(|d| d.reason.as_deref() != Some("outcome_unknown"))
            .and_then(|d| d.group_photo_upload_detail())
        {
            return if detail.phase == "upload_only" {
                Failure::PhotoUploadOnly
            } else {
                Failure::PhotoBeforeRemote
            };
        }
        if super::group_metadata::definite(&HostError::Rpc(error.clone())) {
            return Failure::from(&HostError::Rpc(error.clone()));
        }
    }
    Failure::OutcomeUnknown
}
async fn upload(
    core: &Arc<Core>,
    ingress: &Arc<crate::ingress::Service>,
    job: &Job,
    selection: &str,
    review: PhotoReview,
    cancel: CancellationToken,
    actual: Arc<Actual>,
) -> Result<Value> {
    check_db(core, job, &cancel, actual.clone()).await?;
    let attempt = token().map_err(|_| Failure::Internal)?;
    if attempt == selection || attempt == review.manifest().client_id {
        return Err(Failure::Internal);
    }
    // From here no caller retry or restored Ready; actual Core owns claim, FULL
    // registration and final Native/callback drain with SAME original Actual.
    ingress.photo_state(selection, "claimed");
    let result = core
        .upload_group_photo(review, attempt, cancel.clone(), actual.clone())
        .await;
    ingress.photo_state(selection, "consumed");
    let raw = result.map_err(|e| native_failure(&e))?;
    if raw.as_object().is_none_or(|o| !o.is_empty()) {
        return Err(Failure::OutcomeUnknown);
    }
    check_db(core, job, &cancel, actual)
        .await
        .map_err(|_| Failure::OutcomeUnknown)?;
    Ok(Value::Null)
}
#[cfg(test)]
#[path = "group_photo_upload_tests.rs"]
mod tests;
