//! One original clipboard/drop byte stream. No renderer path ever enters this service.
use super::{storage::{StageTarget, budget}, *};
use crate::{FileImportOrigin, wire::FileImportPurpose};
use base64::{Engine, engine::general_purpose::STANDARD};
use ch_core::{
    managed_stage::{CopyDescription, ImportSpool, manifest::sanitize},
    runtime::AccountStorageObservation,
};
use futures_util::FutureExt;
use std::{
    panic::AssertUnwindSafe,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use tokio::{
    sync::{OwnedSemaphorePermit, oneshot, watch},
    time::{Instant, sleep_until},
};

type FsResult<T> = std::result::Result<T, fs::Error>;

const CHUNK: usize = 48 * 1024;
const IDLE: Duration = Duration::from_secs(30);
const LIFETIME: Duration = Duration::from_secs(30 * 60);

#[cfg(test)]
#[derive(Default)]
pub(super) struct ImportTestPauses {
    pub(super) settlement: Option<ImportTestPause>,
    pub(super) retirement: Option<ImportTestPause>,
}

#[cfg(test)]
pub(super) struct ImportTestPause {
    pub(super) reached: oneshot::Sender<()>,
    pub(super) released: oneshot::Receiver<()>,
}

#[cfg(test)]
impl ImportTestPause {
    async fn wait(self) {
        let _ = self.reached.send(());
        let _ = self.released.await;
    }
}

pub(super) struct Transfer {
    seq: u64,
    id: String,
    thread: Thread,
    owner: AccountStorageObservation,
    target: StageTarget,
    caps: Arc<ch_protocol::Capabilities>,
    run: CancellationToken,
    origin: FileImportOrigin,
    cancel: CancellationToken,
    settled: CancellationToken,
    expires: Instant,
    deadline: watch::Sender<Instant>,
    name: String,
    size: u64,
    recording: Option<RecordingKind>,
    finishing: AtomicBool,
    spool: Mutex<Option<ImportSpool>>,
    _scan: OwnedSemaphorePermit,
}
impl Transfer {
    pub(super) fn sequence(&self) -> u64 {
        self.seq
    }

    pub(super) fn finishing(&self) -> bool {
        self.finishing.load(Ordering::Acquire)
    }
    #[cfg(test)]
    pub(super) fn expire_for_test(&self) {
        self.deadline.send_replace(Instant::now());
    }
    fn check(&self) -> FsResult<()> {
        if self.cancel.is_cancelled()
            || self.origin.is_closed()
            || self.run.is_cancelled()
            || self.owner.is_revoked()
            || Instant::now() >= *self.deadline.borrow()
        {
            return Err(fs::Error::Cancelled);
        }
        Ok(())
    }
    fn touch(&self) {
        self.deadline
            .send_replace((Instant::now() + IDLE).min(self.expires));
    }
}

fn decimal(value: &str) -> Result<u64> {
    if value.len() > 10 {
        return Err(Failure::Invalid);
    }
    let n: u64 = value.parse().map_err(|_| Failure::Invalid)?;
    if n.to_string() != value {
        return Err(Failure::Invalid);
    }
    Ok(n)
}

fn canonical_chunk(value: &str) -> Result<Vec<u8>> {
    if value.is_empty() || value.len() > CHUNK.div_ceil(3) * 4 {
        return Err(Failure::Invalid);
    }
    let bytes = STANDARD.decode(value).map_err(|_| Failure::Invalid)?;
    if bytes.is_empty() || bytes.len() > CHUNK || STANDARD.encode(&bytes) != value {
        return Err(Failure::Invalid);
    }
    Ok(bytes)
}

fn failure(error: fs::Error) -> Failure {
    use fs::Error::*;
    match error {
        UnsafeSource | Integrity | InvalidVoice | InvalidVideoNote => Failure::Invalid,
        TooLarge => Failure::Unsupported,
        Storage => Failure::Unavailable,
        Unknown => Failure::OutcomeUnknown,
        SourceChanged | StageChanged | Cancelled | TargetChanged | Busy => Failure::Conflict,
    }
}

impl Service {
    pub(crate) fn import_available(&self) -> bool {
        !self.stop.is_cancelled()
    }

    pub(crate) async fn begin_import(
        self: &Arc<Self>,
        thread: Thread,
        session: String,
        key: String,
        description: (String, String),
        purpose: Option<FileImportPurpose>,
        origin: FileImportOrigin,
    ) -> Result<Value> {
        let (name, size) = description;
        let recording = purpose.map(|kind| match kind {
            FileImportPurpose::Voice => RecordingKind::Voice,
            FileImportPurpose::VideoNote => RecordingKind::VideoNote,
        });
        self.session(&session)?;
        if origin.is_closed() {
            return Err(Failure::Conflict);
        }
        if !valid_thread(&thread) || !valid_key(&key) || name.is_empty() || name.len() > 255 {
            return Err(Failure::Invalid);
        }
        let name = sanitize(Some(&name));
        let size = decimal(&size)?;
        if size == 0 {
            return Err(Failure::Invalid);
        }
        let byte_limit = recording.map_or(fs::MAX_BYTES, RecordingKind::max_bytes);
        if size > byte_limit {
            return Err(Failure::Unsupported);
        }
        let _start = self.starts.try_lock().map_err(|_| Failure::Conflict)?;
        {
            let l = lock(&self.ledger);
            if let Some(seq) = l.keys.get(&key) {
                let t = l
                    .import
                    .as_ref()
                    .filter(|t| {
                        *seq == t.seq
                            && t.thread == thread
                            && t.origin.same(&origin)
                            && t.name == name
                            && t.size == size
                            && t.recording == recording
                            && t.check().is_ok()
                    })
                    .ok_or(Failure::Conflict)?;
                let payload = t.spool.try_lock().map_err(|_| Failure::Conflict)?;
                if payload.as_ref().is_some_and(|spool| spool.offset() == 0) {
                    return Ok(json!({"importId":t.id,"nextOffset":"0"}));
                }
                return Err(Failure::Conflict);
            }
            if l.import.is_some() || l.unsettled_charge {
                return Err(Failure::Conflict);
            }
        }
        let owner = self.owner(&thread).await?;
        let binding = self
            .core
            .accounts()
            .storage_binding_for(&owner.account_id)
            .await?;
        if binding.owner().plugin_id != owner.plugin_id
            || binding.owner().created_at != owner.created_at
        {
            return Err(Failure::Conflict);
        }
        let original = binding.observation();
        let run = self
            .core
            .host()
            .connected_account_token(&owner.plugin_id, &owner.account_id)
            .ok_or(Failure::Unavailable)?;
        let scan = self
            .scan
            .clone()
            .try_acquire_owned()
            .map_err(|_| Failure::Conflict)?;
        let setup = self.clone();
        let selected = thread.clone();
        let (target, caps, scan) = blocking(move || {
            let target = setup.stage_target(&selected)?;
            let (limit, caps) = setup.eligible(&owner, &selected, None)?;
            if recording.is_some_and(|kind| !kind.supported(&caps)) {
                return Err(Failure::Unsupported);
            }
            if size > limit {
                return Err(Failure::Unsupported);
            }
            budget(
                &setup.store().map_err(failure)?.inventory(),
                &setup.fs_owner(&owner),
                size,
            )
            .map_err(|_| Failure::Conflict)?;
            Ok((target, caps, scan))
        })
        .await?;
        let spool = self
            .core
            .stage_publisher()
            .open_import(binding, size)
            .await
            .map_err(failure)?;
        let mut l = lock(&self.ledger);
        l.capacity()?;
        if origin.is_closed() || run.is_cancelled() || original.is_revoked() {
            return Err(Failure::Conflict);
        }
        // Reserve both the idle watcher and the eventual final worker now.
        if l.tasks.len() + 2 > JOBS
            || l.keys.len() + l.photo_keys.len() >= KEYS
            || l.unsettled_charge
            || l.import.is_some()
            || l.keys.contains_key(&key)
        {
            return Err(Failure::Conflict);
        }
        let id = token().map_err(|_| Failure::Internal)?;
        if l.ids.contains_key(&id) || l.photos.contains_key(&id) {
            return Err(Failure::Conflict);
        }
        let cancel = self.stop.child_token();
        let seq = l.insert(Entry {
            stage: id.clone(),
            key: Some(key),
            thread: thread.clone(),
            plugin: original.owner().plugin_id.clone(),
            birth: original.owner().created_at,
            generation: original.revocation(),
            retired: false,
            import_origin: Some(origin.clone()),
            recording,
            state: State::Copying,
            name: Some(name.clone()),
            bytes: Some(size),
            format: None,
            copied: Some(0),
            bound: None,
            intent: None,
            proven: false,
            outbox_row: None,
            problem: None,
            active: Some(cancel.clone()),
        });
        let (deadline, wait) = watch::channel(Instant::now() + IDLE);
        let transfer = Arc::new(Transfer {
            seq,
            id: id.clone(),
            thread,
            owner: original,
            target,
            caps,
            run,
            origin,
            cancel,
            settled: CancellationToken::new(),
            expires: Instant::now() + LIFETIME,
            deadline,
            name,
            size,
            recording,
            finishing: AtomicBool::new(false),
            spool: Mutex::new(Some(spool)),
            _scan: scan,
        });
        l.import = Some(transfer.clone());
        let service = self.clone();
        l.tasks.push(tokio::spawn(async move {
            service.watch_import(transfer, wait).await;
        }));
        Ok(json!({"importId":id,"nextOffset":"0"}))
    }

    async fn watch_import(&self, transfer: Arc<Transfer>, mut deadline: watch::Receiver<Instant>) {
        let revoked = transfer.owner.revocation();
        loop {
            let until = *deadline.borrow_and_update();
            tokio::select! {
                biased;
                _ = transfer.settled.cancelled() => return,
                _ = transfer.cancel.cancelled() => break,
                _ = transfer.origin.closed() => break,
                _ = transfer.run.cancelled() => break,
                _ = revoked.cancelled() => break,
                changed = deadline.changed() => if changed.is_ok() { continue; } else { break; },
                _ = sleep_until(until) => break,
            }
        }
        transfer.cancel.cancel();
        self.release_receiving(&transfer);
    }

    fn release_receiving(&self, transfer: &Transfer) {
        let mut l = lock(&self.ledger);
        if !transfer.finishing()
            && l.import
                .as_ref()
                .is_some_and(|t| std::ptr::eq(t.as_ref(), transfer))
        {
            l.import.take();
            if let Some(e) = l.entries.get_mut(&transfer.seq) {
                e.state = State::Cancelled;
                e.active = None;
            }
        }
    }

    fn find_import(
        &self,
        thread: &Thread,
        session: &str,
        id: &str,
        origin: &FileImportOrigin,
    ) -> Result<Arc<Transfer>> {
        self.session(session)?;
        if !valid_thread(thread) || !valid_id(id) {
            return Err(Failure::Invalid);
        }
        lock(&self.ledger)
            .import
            .as_ref()
            .filter(|t| t.id == id && &t.thread == thread && t.origin.same(origin))
            .cloned()
            .ok_or(Failure::Missing)
    }

    pub(crate) async fn append_import(
        self: &Arc<Self>,
        thread: Thread,
        session: String,
        id: String,
        offset: String,
        chunk: String,
        origin: &FileImportOrigin,
    ) -> Result<Value> {
        let transfer = self.find_import(&thread, &session, &id, origin)?;
        let offset = decimal(&offset)?;
        let bytes = canonical_chunk(&chunk)?;
        let reader = self
            .readers
            .clone()
            .try_read_owned()
            .map_err(|_| Failure::Unavailable)?;
        let service = self.clone();
        blocking(move || {
            let _reader = reader;
            transfer.check().map_err(failure)?;
            let next = {
                let mut payload = transfer.spool.try_lock().map_err(|_| Failure::Conflict)?;
                let spool = payload.as_mut().ok_or(Failure::Conflict)?;
                if spool.offset() != offset {
                    return Err(Failure::Conflict);
                }
                if bytes.len() as u64 > transfer.size - offset {
                    return Err(Failure::Invalid);
                }
                transfer.check().map_err(failure)?;
                let next = spool
                    .append(offset, &bytes)
                    .inspect_err(|_| transfer.cancel.cancel())
                    .map_err(failure)?;
                transfer.check().map_err(failure)?;
                transfer.touch();
                next
            };
            let mut l = lock(&service.ledger);
            if let Some(e) = l.entries.get_mut(&transfer.seq) {
                e.copied = Some(next);
            }
            Ok(json!({"nextOffset":next.to_string()}))
        })
        .await
    }

    pub(crate) async fn finish_import(
        self: &Arc<Self>,
        thread: Thread,
        session: String,
        id: String,
        origin: &FileImportOrigin,
    ) -> Result<Value> {
        let transfer = self.find_import(&thread, &session, &id, origin)?;
        let (tx, rx) = oneshot::channel();
        {
            let mut l = lock(&self.ledger);
            if l.closed || !l.import.as_ref().is_some_and(|t| Arc::ptr_eq(t, &transfer)) {
                return Err(Failure::Conflict);
            }
            transfer.check().map_err(failure)?;
            let spool = {
                let mut payload = transfer.spool.try_lock().map_err(|_| Failure::Conflict)?;
                if !payload
                    .as_ref()
                    .is_some_and(|spool| spool.offset() == transfer.size)
                {
                    return Err(Failure::Conflict);
                }
                payload.take().ok_or(Failure::Conflict)?
            };
            transfer.finishing.store(true, Ordering::Release);
            transfer.deadline.send_replace(transfer.expires);
            let service = self.clone();
            l.tasks.push(tokio::spawn(async move {
                let result = AssertUnwindSafe(service.publish_import(transfer.clone(), spool))
                    .catch_unwind()
                    .await
                    .unwrap_or(Err(fs::Error::Unknown));
                #[cfg(test)]
                if result.is_ok() {
                    let pause = lock(&service.import_test_pauses).settlement.take();
                    if let Some(pause) = pause {
                        pause.wait().await;
                    }
                }
                let reply = service.settle_import(&transfer, result).await;
                let _ = tx.send(reply);
            }));
        }
        rx.await.map_err(|_| Failure::OutcomeUnknown)?
    }

    async fn publish_import(
        self: &Arc<Self>,
        t: Arc<Transfer>,
        mut spool: ImportSpool,
    ) -> FsResult<fs::Manifest> {
        t.check()?;
        let binding = self
            .core
            .accounts()
            .storage_binding_for_observation(&t.owner)
            .await
            .map_err(|_| fs::Error::TargetChanged)?;
        let source = self.clone();
        let original = t.clone();
        let (spool, limit) = tokio::task::spawn_blocking(move || {
            let limit = source.check_import_target(&original)?;
            spool.seal()?;
            Ok::<_, fs::Error>((spool, limit))
        })
        .await
        .map_err(|_| fs::Error::Storage)??;
        let scope = fs::Scope {
            account: t.thread.account_id.clone(),
            plugin: t.owner.owner().plugin_id.clone(),
            account_created: t.owner.owner().created_at,
            chat: t.thread.chat_id.clone(),
            topic: t.thread.topic_id.clone(),
        };
        let description = CopyDescription {
            stage_id: t.id.clone(),
            scope,
            created: ch_db::now_millis(),
            name: t.name.clone(),
            size: t.size,
            limit,
            mp4_video: t.caps.file_picker_mp4_video(),
        };
        let service = self.clone();
        let recording = t.recording.map(|kind| (kind, t.clone()));
        let checkpoint = move |n| {
            t.check()?;
            if n == 0 || n == t.size {
                #[cfg(test)]
                if n == t.size {
                    service.at("import-publication")?;
                }
                service.check_import_target(&t)?;
            }
            Ok(())
        };
        let publisher = self.core.stage_publisher();
        if let Some((kind, original)) = recording {
            #[cfg(test)]
            let service = self.clone();
            let live = move || {
                original.check()?;
                #[cfg(test)]
                {
                    service.at(match kind {
                        RecordingKind::Voice => "voice-validation",
                        RecordingKind::VideoNote => "video-note-validation",
                    })?;
                    original.check()?;
                }
                Ok(())
            };
            publisher.copy_recording_import(binding, description, spool, kind, checkpoint, live).await
        } else {
            publisher.copy(binding, description, spool, checkpoint).await
        }
    }

    fn check_import_target(&self, t: &Transfer) -> FsResult<u64> {
        t.check()?;
        let (limit, caps) = self
            .eligible(t.owner.owner(), &t.thread, None)
            .map_err(|_| fs::Error::TargetChanged)?;
        if !Arc::ptr_eq(&t.caps, &caps) || t.recording.is_some_and(|kind| !kind.supported(&caps))
            || self.stage_target(&t.thread).ok().as_ref() != Some(&t.target)
        {
            return Err(fs::Error::TargetChanged);
        }
        if t.size > limit {
            return Err(fs::Error::TooLarge);
        }
        Ok(limit)
    }

    async fn settle_import(
        self: &Arc<Self>,
        t: &Transfer,
        result: FsResult<fs::Manifest>,
    ) -> Result<Value> {
        let (response, retire) = {
            let mut l = lock(&self.ledger);
            if !l
                .import
                .as_ref()
                .is_some_and(|current| std::ptr::eq(current.as_ref(), t))
            {
                return Err(Failure::OutcomeUnknown);
            }
            if matches!(result, Err(fs::Error::Unknown)) {
                l.unsettled_charge = true;
            }
            l.inventory_epoch = l.inventory_epoch.wrapping_add(1);
            l.next_refresh = None;
            let closed = l.closed;
            let e = l.entries.get_mut(&t.seq).ok_or(Failure::OutcomeUnknown)?;
            let settlement = match result {
                Ok(manifest) => {
                    let path = self
                        .fs_owner(t.owner.owner())
                        .uploads
                        .join(&t.id)
                        .join("bytes");
                    let bound = Binding { path, manifest };
                    // Explicit cancel shares this ledger guard. Socket/window
                    // close shares the origin guard. Ready first becomes visible
                    // only on the winner of this original settlement.
                    let ready = t
                        .origin
                        .settle(|| {
                            if closed || t.check().is_err() {
                                return None;
                            }
                            e.bind(bound.clone());
                            e.active = None;
                            Some(e.render(&self.session))
                        })
                        .flatten();
                    if let Some(view) = ready {
                        (Ok(view), None)
                    } else {
                        e.bound = Some(bound.clone());
                        e.state = State::Cancelling;
                        (Err(Failure::Conflict), Some(bound))
                    }
                }
                Err(error) => {
                    e.active = None;
                    e.state = if error == fs::Error::Cancelled {
                        State::Cancelled
                    } else {
                        State::Failed
                    };
                    e.problem = Some(error.into());
                    (Err(failure(error)), None)
                }
            };
            if settlement.1.is_none() {
                l.import.take();
                t.settled.cancel();
            }
            settlement
        };
        if let Some(bound) = retire {
            #[cfg(test)]
            {
                let pause = lock(&self.import_test_pauses).retirement.take();
                if let Some(pause) = pause {
                    pause.wait().await;
                }
            }
            let discarded = self.discard_unadopted_import(t, &bound).await;
            let mut l = lock(&self.ledger);
            let e = l.entries.get_mut(&t.seq).ok_or(Failure::OutcomeUnknown)?;
            e.active = None;
            match discarded {
                Ok(()) => {
                    e.state = State::Cancelled;
                    e.bound = None;
                    e.problem = None;
                }
                Err(_) => {
                    e.state = State::Failed;
                    e.problem = Some(Problem::unknown());
                    l.unsettled_charge = true;
                }
            }
            l.import.take();
            l.inventory_epoch = l.inventory_epoch.wrapping_add(1);
            l.next_refresh = None;
            t.settled.cancel();
            if discarded.is_err() {
                events::notify(&self.changes, &t.thread.account_id);
                return Err(Failure::OutcomeUnknown);
            }
        }
        events::notify(&self.changes, &t.thread.account_id);
        response
    }

    async fn discard_unadopted_import(&self, t: &Transfer, bound: &Binding) -> FsResult<()> {
        use ch_core::managed_stage::ReadyDiscard;
        let binding = self
            .core
            .accounts()
            .storage_binding_for_observation(&t.owner)
            .await
            .map_err(|_| fs::Error::TargetChanged)?;
        match self
            .core
            .stage_publisher()
            .discard_ready(&binding, bound.manifest.clone())
            .await?
        {
            ReadyDiscard::Fresh(closed) => {
                closed.validate_original(&binding, &bound.manifest, &bound.path)
            }
            ReadyDiscard::Historical | ReadyDiscard::Retained => Err(fs::Error::Unknown),
        }
    }

    pub(crate) async fn cancel_import(
        self: &Arc<Self>,
        thread: Thread,
        session: String,
        id: String,
        origin: &FileImportOrigin,
    ) -> Result<Value> {
        self.session(&session)?;
        if !valid_id(&id) {
            return Err(Failure::Invalid);
        }
        let transfer = {
            let l = lock(&self.ledger);
            let active = l
                .import
                .as_ref()
                .filter(|t| t.id == id && t.thread == thread);
            if let Some(t) = active {
                if !t.origin.same(origin) {
                    return Err(Failure::Missing);
                }
                origin
                    .settle(|| t.cancel.cancel())
                    .ok_or(Failure::Conflict)?;
            }
            active.cloned()
        };
        if let Some(transfer) = transfer {
            self.release_receiving(&transfer);
        } else {
            self.cancel_with_origin(thread, session, id, Some(origin))
                .await?;
        }
        Ok(Value::Null)
    }
}
