//! Explicit original-observation photo reads; never a renderer-selected target/path.
use super::*;
use crate::cached_media::{ProfilePhotoTarget, Service as Viewer};
use ch_core::{
    host::ProfilePhotoOrigin,
    ingest::{Applied, Change},
    runtime::CoreChange,
};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};
use tokio::sync::broadcast::{Receiver, error::TryRecvError};

const CONTEXTS: usize = 128;
const TTL: Duration = Duration::from_secs(300);
const DEADLINE: Duration = Duration::from_secs(60);
fn lock<T>(value: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    value
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}
fn valid_token(value: &str) -> bool {
    value.len() == 32
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn user(value: &str) -> bool {
    value
        .parse::<i64>()
        .is_ok_and(|id| id > 0 && id.to_string() == value)
}
fn token() -> Option<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).ok()?;
    Some(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// Capture precedes the original read, not the later human open. No lease/FD.
#[derive(Clone)]
pub(super) struct Capture {
    host: Arc<ProfilePhotoOrigin>,
    original: contacts_controls::Original,
    events: Arc<Mutex<Receiver<CoreChange>>>,
    run: CancellationToken,
    scope: CancellationToken,
    self_epoch: Arc<CancellationToken>,
}
#[derive(Clone)]
struct SenderSource {
    thread: Thread,
    selection: crate::replies::Selection,
    identity: contacts_controls::Identity,
    generation: ch_db::HistoryGeneration,
    topic: Option<String>,
}
#[derive(Clone)]
enum Source {
    Own,
    Lookup,
    Sender(Box<SenderSource>),
}
impl Source {
    fn check(&self, db: &Db, target: &str) -> Result<()> {
        if let Self::Sender(source) = self {
            ch_db::check_history_generation(db.conn(), &source.generation)?;
            let current =
                profile_cards::MessageTarget::capture_sender(db, &source.thread, &source.selection)?;
            if contacts_controls::Identity::from(&current, db)? != source.identity
                || current.message.sender_id.as_deref() != Some(target)
            {
                return Err(Failure::Conflict);
            }
        }
        Ok(())
    }
    fn changed(&self, applied: &Applied, target: &str) -> bool {
        applied.changes.iter().any(|change| {
            if let Change::ContactsUpserted { user_ids, .. } = change {
                return user_ids.iter().any(|id| id == target);
            }
            let Self::Sender(source) = self else {
                return false;
            };
            match change {
                Change::MessagesDeleted {
                    chat_id,
                    message_ids,
                    ..
                } => {
                    chat_id == &source.thread.chat_id
                        && message_ids.contains(&source.selection.message_id)
                }
                Change::MessagesUpserted {
                    chat_id, updated, ..
                } => {
                    chat_id == &source.thread.chat_id
                        && updated.contains(&source.selection.message_id)
                }
                Change::TopicsUpserted { chat_id, gone, .. } => {
                    chat_id == &source.thread.chat_id
                        && source.topic.as_ref().is_some_and(|id| gone.contains(id))
                }
                Change::ConversationsSynced { gone, .. } => gone.contains(&source.thread.chat_id),
                Change::ConversationUpserted { chat_id, .. } => {
                    applied.event == "local.history_clear" && chat_id == &source.thread.chat_id
                }
                _ => false,
            }
        })
    }
}
struct Epoch {
    events: Arc<Mutex<Receiver<CoreChange>>>,
    revoked: CancellationToken,
}
#[derive(Clone)]
struct Proof {
    capture: Capture,
    user: String,
    source: Source,
    epoch: Arc<Epoch>,
    expires: Instant,
}
impl Proof {
    fn account(&self) -> &str {
        self.capture.host.account_id()
    }
    // Admission expiry is deliberately excluded from installed-session control.
    fn control(&self, core: &Core, stop: &CancellationToken) -> Result<()> {
        self.capture.original.current(core, stop)?;
        if !self.capture.host.is_current() || self.epoch.revoked.is_cancelled() {
            return Err(Failure::Conflict);
        }
        let mut events = lock(&self.epoch.events);
        let mut drained = false;
        for _ in 0..1024 {
            match events.try_recv() {
                Ok(CoreChange::Ingested { applied, .. } | CoreChange::Local { applied, .. }) => {
                    if applied.account_id == self.account()
                        && self.source.changed(&applied, &self.user)
                    {
                        self.epoch.revoked.cancel();
                    }
                }
                Ok(CoreChange::StorageUnavailable) => self.epoch.revoked.cancel(),
                Ok(_) => {}
                Err(TryRecvError::Empty) => {
                    drained = true;
                    break;
                }
                Err(TryRecvError::Lagged(_) | TryRecvError::Closed) => {
                    self.epoch.revoked.cancel();
                    break;
                }
            }
        }
        if !drained {
            self.epoch.revoked.cancel();
        }
        if self.epoch.revoked.is_cancelled()
            || self.user==self.capture.host.self_id()&&self.capture.self_epoch.is_cancelled() {
            return Err(Failure::Conflict);
        }
        Ok(())
    }
    fn check(&self, core: &Core, stop: &CancellationToken, db: &Db) -> Result<()> {
        self.control(core, stop)?;
        let owner = self.capture.host.storage().owner();
        if !ch_db::get_account(db.conn(), &owner.account_id)?.is_some_and(|row| {
            row.enabled && row.plugin_id == owner.plugin_id && row.created_at == owner.created_at
        }) {
            return Err(Failure::Conflict);
        }
        self.source.check(db, &self.user)?;
        self.control(core, stop)
    }
    fn admission(&self, core: &Core, stop: &CancellationToken, deadline: Instant) -> Result<()> {
        self.control(core, stop)?;
        if Instant::now() >= self.expires || Instant::now() >= deadline {
            return Err(Failure::Conflict);
        }
        Ok(())
    }
}
#[derive(Default)]
pub(super) struct Contexts {
    entries: BTreeMap<String, Proof>,
    // Weak metadata only: at most issued photos plus the four actual captures.
    self_epochs:BTreeMap<(String,String),std::sync::Weak<CancellationToken>>,
}
impl Contexts {
    fn prune(&mut self) {
        self.entries.retain(|_, p| {
            p.expires > Instant::now()
                && !p.capture.host.storage().is_revoked()
                && !p.capture.run.is_cancelled()
                && !p.capture.scope.is_cancelled()
                && !p.epoch.revoked.is_cancelled()
        });
    }
    pub(super) fn close(&mut self) {
        for epoch in self.self_epochs.values().filter_map(std::sync::Weak::upgrade) {epoch.cancel();}
        self.self_epochs.clear();
        for proof in self.entries.values() {
            proof.epoch.revoked.cancel();
        }
        self.entries.clear();
    }
    fn self_epoch(&mut self,account:&str,user:&str)->Arc<CancellationToken> {
        self.self_epochs.retain(|_,epoch|epoch.strong_count()>0);
        let key=(account.into(),user.into());
        if let Some(epoch)=self.self_epochs.get(&key).and_then(std::sync::Weak::upgrade) {return epoch;}
        let epoch=Arc::new(CancellationToken::new());
        self.self_epochs.insert(key,Arc::downgrade(&epoch));epoch
    }
    pub(super) fn invalidate_user(&mut self,account:&str,user:&str) {
        if let Some(epoch)=self.self_epochs.remove(&(account.into(),user.into())).and_then(|epoch|epoch.upgrade()) {epoch.cancel();}
        self.entries.retain(|_,proof| {if proof.account()==account&&proof.user==user {proof.epoch.revoked.cancel();false}else{true}});
    }
    pub(super) fn self_targets(&self,account:Option<&str>)->Vec<(String,String)> {
        self.entries.values().filter(|proof|account.is_none_or(|id|proof.account()==id)).map(|proof|(proof.account().to_owned(),proof.capture.host.self_id().to_owned()))
            .chain(self.self_epochs.iter().filter(|((id,_),epoch)|account.is_none_or(|account|account==id)&&epoch.strong_count()>0).map(|(key,_)|key.clone())).collect::<BTreeSet<_>>().into_iter().collect()
    }
    fn issue(&mut self, proof: Proof) -> Option<String> {
        self.prune();
        if self.entries.len() >= CONTEXTS {
            return None;
        }
        let token = token()?;
        if self.entries.contains_key(&token) {
            return None;
        }
        self.entries.insert(token.clone(), proof);
        Some(token)
    }
}
impl Capture {
    pub(super) fn current(&self, service: &Service) -> bool {
        self.host.is_current() && self.original.current(&service.core, &service.stop).is_ok()
    }
    fn issue(&self, service: &Service, db: &Db, user_id: &str, source: Source) -> Option<String> {
        if !user(user_id) || matches!(source, Source::Own) && user_id != self.host.self_id() {
            return None;
        }
        let proof = Proof {
            capture: self.clone(),
            user: user_id.into(),
            source,
            epoch: Arc::new(Epoch {
                events: self.events.clone(),
                revoked: CancellationToken::new(),
            }),
            expires: Instant::now() + TTL,
        };
        proof.check(&service.core, &service.stop, db).ok()?;
        lock(&service.photo_contexts).issue(proof)
    }
    pub(super) fn issue_profile(
        &self,
        service: &Service,
        db: &Db,
        profile: &ch_protocol::dto::Profile,
        sender: Option<(
            &Thread,
            &crate::replies::Selection,
            &profile_cards::MessageTarget,
        )>,
    ) -> Option<String> {
        let source = match sender {
            Some((thread, selection, target)) => {
                if target.message.sender_id.as_deref() != Some(&profile.user_id) {
                    return None;
                }
                Source::Sender(Box::new(SenderSource {
                    thread: thread.clone(),
                    selection: selection.clone(),
                    identity: contacts_controls::Identity::from(target, db).ok()?,
                    generation: target.scope.generation.clone(),
                    topic: target.message.topic_id.clone(),
                }))
            }
            None => Source::Own,
        };
        self.issue(service, db, &profile.user_id, source)
    }
    pub(super) fn issue_lookup(
        &self,
        service: &Service,
        db: &Db,
        contact: &ch_protocol::dto::Contact,
    ) -> Option<String> {
        if contact.is_bot != Some(false) || contact.is_deleted != Some(false) {
            return None;
        }
        self.issue(service, db, &contact.id, Source::Lookup)
    }
}
pub(super) struct PhotoJob {
    proof: Proof,
    viewer: Arc<Viewer>,
    deadline: Instant,
    caller: CancellationToken,
}
impl PhotoJob {
    pub(super) fn viewer(&self) -> Arc<Viewer> {
        self.viewer.clone()
    }
    fn live(&self, service: &Service) -> Result<()> {
        if self.caller.is_cancelled() {
            return Err(Failure::Conflict);
        }
        self.proof
            .admission(&service.core, &service.stop, self.deadline)
    }
}
struct Caller(Option<CancellationToken>);
impl Drop for Caller {
    fn drop(&mut self) {
        if let Some(token) = self.0.take() {
            token.cancel();
        }
    }
}
// Closes an installed descriptor if a final fence or panic prevents adoption.
struct Adoption {
    viewer: Arc<Viewer>,
    id: String,
    adopted: bool,
}
impl Drop for Adoption {
    fn drop(&mut self) {
        if !self.adopted {
            let _ = self.viewer.close_session(&self.id);
        }
    }
}
impl Service {
    pub(super) async fn capture_photo(
        &self,
        owner: &AccountStorageObservation,
        run: &CancellationToken,
        caps: &Arc<Capabilities>,
    ) -> Option<Capture> {
        if !matches!(
            caps.get("profile.photos"),
            Some(ch_protocol::Flag::Bool(true))
        ) {
            return None;
        }
        let events = Arc::new(Mutex::new(self.core.subscribe()));
        let original = self
            .photo_original(owner.clone(), run.clone(), caps.clone())
            .ok()?;
        original.current(&self.core, &self.stop).ok()?;
        let self_epoch=lock(&self.photo_contexts).self_epoch(&owner.owner().account_id,original.known_self()?);
        let host = Arc::new(
            self.core
                .host()
                .capture_profile_photo_origin(owner.clone())
                .await
                .ok()?,
        );
        if !host.is_current() || !user(host.self_id()) || host.storage() != owner {
            return None;
        }
        original.current(&self.core, &self.stop).ok()?;
        Some(Capture {
            host,
            scope: original.revocation(),
            original,
            events,
            run: run.clone(),
            self_epoch,
        })
    }
    pub(crate) async fn open_profile_photo(
        self: &Arc<Self>,
        account: String,
        context: String,
        viewer: Arc<Viewer>,
        caller: CancellationToken,
    ) -> Result<Value> {
        self.admit_sign_out_sibling(&account);
        let deadline = Instant::now() + DEADLINE;
        if !is_valid_id(&account) || !valid_token(&context) {
            return Err(Failure::Invalid);
        }
        // Synchronous lookup binds the exact issued proof before the first await.
        let proof = {
            let mut registry = lock(&self.photo_contexts);
            registry.prune();
            registry
                .entries
                .get(&context)
                .filter(|p| p.account() == account)
                .cloned()
                .ok_or(Failure::Conflict)?
        };
        proof.admission(&self.core, &self.stop, deadline)?;
        let cancel = caller.child_token();
        let mut caller = Caller(Some(cancel.clone()));
        let answer = self
            .admit(Job::ProfilePhoto(Box::new(PhotoJob {
                proof,
                viewer,
                deadline,
                caller: cancel,
            })))
            .await;
        if answer.is_ok() {
            caller.0 = None;
        }
        answer
    }
    async fn photo_check(&self, job: &PhotoJob, life: Arc<Life>) -> Result<()> {
        job.live(self)?;
        let binding = self
            .core
            .accounts()
            .storage_binding_for_observation(job.proof.capture.host.storage())
            .await?;
        job.live(self)?;
        let proof = job.proof.clone();
        let core = self.core.clone();
        let stop = self.stop.clone();
        let deadline = job.deadline;
        let caller = job.caller.clone();
        self.read("profile_photo_check", life, binding, move |db| {
            if caller.is_cancelled() {
                return Err(Failure::Conflict);
            }
            proof.admission(&core, &stop, deadline)?;
            proof.check(&core, &stop, db)?;
            proof.admission(&core, &stop, deadline)
        })
        .await?;
        job.live(self)
    }
    pub(super) async fn profile_photo_work(
        self: &Arc<Self>,
        job: PhotoJob,
        life: Arc<Life>,
    ) -> Result<Value> {
        let _actual = life.clone();
        self.photo_check(&job, life.clone()).await?;
        let proof = &job.proof;
        let cancel = job.caller.child_token();
        let read = self.core.host().read_original_profile_photo(
            &proof.capture.host,
            proof.user.clone(),
            cancel.clone(),
            life.clone(),
            job.deadline,
        );
        tokio::pin!(read);
        let result = tokio::select! {biased;
            _=job.caller.cancelled()=>{cancel.cancel();read.as_mut().await},
            _=self.stop.cancelled()=>{cancel.cancel();read.as_mut().await},
            _=tokio::time::sleep_until(tokio::time::Instant::from_std(job.deadline))=>{cancel.cancel();read.as_mut().await},
            result=read.as_mut()=>result,
        };
        #[cfg(test)]
        self.at("profile_photo_reply");
        job.live(self)?;
        let read = Arc::new(result.map_err(|error| Failure::from(&error))?);
        if !read.is_current() || read.user_id() != proof.user {
            return Err(Failure::Conflict);
        }
        self.photo_check(&job, life.clone()).await?;
        let Some(path) = read.path().map(std::path::Path::to_path_buf) else {
            if !read.is_current() {
                return Err(Failure::Conflict);
            }
            return Ok(json!({"accountId":proof.account(),"userId":proof.user,"descriptor":null}));
        };
        let held = proof.clone();
        let core = self.core.clone();
        let stop = self.stop.clone();
        let authority = read.authority();
        let check = Arc::new(move || {
            if !authority.is_current() {
                return Err(Failure::Conflict);
            }
            held.control(&core, &stop)
        });
        let held = proof.clone();
        let core = self.core.clone();
        let stop = self.stop.clone();
        let db_check = Arc::new(move |db: &Db| held.check(&core, &stop, db));
        let held = proof.clone();
        let core = self.core.clone();
        let stop = self.stop.clone();
        let deadline = job.deadline;
        let caller = job.caller.clone();
        let target = ProfilePhotoTarget {
            user_id:proof.user.clone(),
            owner: proof.capture.host.storage().clone(),
            run: proof.capture.run.clone(),
            scope: proof.epoch.revoked.clone(),
            check,
            db_check,
            admission: Arc::new(move || {
                if caller.is_cancelled() {
                    return Err(Failure::Conflict);
                }
                held.admission(&core, &stop, deadline)
            }),
        };
        let descriptor = job
            .viewer
            .open_profile_photo(target, path, read.clone())
            .await?;
        let mut adoption = Adoption {
            viewer: job.viewer.clone(),
            id: descriptor["sessionId"]
                .as_str()
                .ok_or(Failure::Internal)?
                .into(),
            adopted: false,
        };
        self.photo_check(&job, life).await?;
        job.live(self)?;
        if !read.is_current() {
            return Err(Failure::Conflict);
        }
        #[cfg(test)]
        self.at("profile_photo_adoption");
        job.live(self)?;
        let answer =
            json!({"accountId":proof.account(),"userId":proof.user,"descriptor":descriptor});
        adoption.adopted = true;
        Ok(answer)
    }
}
#[cfg(all(test, target_os = "linux"))]
#[path = "profile_photos_tests.rs"]
mod tests;
