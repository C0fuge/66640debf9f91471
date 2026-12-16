use super::storage::{StageTarget, budget};
use super::*;
use crate::SaveDialogError;
use futures_util::FutureExt;
use std::panic::AssertUnwindSafe;

enum Action {
    Choose(Arc<dyn OpenFileDialog>),
    NativeDrop(PathBuf, Arc<DropAuthority>),
    Send(fs::Intent, Option<Arc<ch_core::outbox::FileSchedule>>),
    Discard,
}
type Work<T> = std::result::Result<T, Problem>;

#[derive(Clone)]
struct Run {
    capabilities: Arc<ch_protocol::Capabilities>,
    token: CancellationToken,
}

/// Exact account birth, original plugin run, storage and mounted view for a native drop.
#[derive(Clone)]
pub(crate) struct DropAuthority {
    owner: AccountRow,
    thread: Thread,
    target: StageTarget,
    generation: CancellationToken,
    connected: CancellationToken,
    run: Run,
    view: CancellationToken,
    clipboard: Option<CancellationToken>,
}
impl DropAuthority {
    pub(crate) fn for_paste(&self, focus: CancellationToken, clipboard: CancellationToken) -> Arc<Self> {
        Arc::new(Self { view: focus, clipboard: Some(clipboard), ..self.clone() })
    }
    pub(crate) fn live(&self) -> bool {
        !self.view.is_cancelled()
            && self.clipboard.as_ref().is_none_or(|clipboard| !clipboard.is_cancelled())
            && !self.generation.is_cancelled()
            && !self.connected.is_cancelled()
            && !self.run.token.is_cancelled()
    }
    fn current_target(&self, service: &Service) -> bool {
        self.live()
            && service.stage_target(&self.thread).is_ok_and(|target| target == self.target)
            && self.live()
    }
}

struct Job {
    s: Arc<Service>,
    seq: u64,
    owner: AccountRow,
    thread: Thread,
    stage: String,
    cancel: CancellationToken,
    generation: CancellationToken,
    run: Option<Run>,
    drop_authority: Option<Arc<DropAuthority>>,
}
impl Service {
    async fn gates(
        self: &Arc<Self>,
        owner: AccountRow,
        t: Thread,
        intent: Option<fs::Intent>,
    ) -> Result<Run> {
        let s = self.clone();
        blocking(move || {
            let token = s
                .core
                .host()
                .running_account_token(&owner.plugin_id, &owner.account_id)
                .ok_or(Failure::Unavailable)?;
            let (_, capabilities) = s.eligible(&owner, &t, intent.as_ref())?;
            if token.is_cancelled() {
                return Err(Failure::Unavailable);
            }
            Ok(Run {
                capabilities,
                token,
            })
        })
        .await
    }
    pub(crate) async fn drop_authority(
        self: &Arc<Self>,
        thread: Thread,
        session: &str,
        view: CancellationToken,
    ) -> Result<Arc<DropAuthority>> {
        self.session(session)?;
        let owner = self.owner(&thread).await?;
        let connected = self.core.host().connected_account_token(&owner.plugin_id, &owner.account_id)
            .ok_or(Failure::Unavailable)?;
        let run = self.gates(owner.clone(), thread.clone(), None).await?;
        let (generation, _guard) = self.core.accounts().storage_lease(&owner).await?;
        let service = self.clone();
        let target_thread = thread.clone();
        let target = blocking(move || service.stage_target(&target_thread)).await?;
        let authority = DropAuthority { owner, thread, target, generation, connected, run, view, clipboard: None };
        if self.stop.is_cancelled() || !authority.live() {
            return Err(Failure::Conflict);
        }
        Ok(Arc::new(authority))
    }
    pub(crate) async fn start(
        self: &Arc<Self>,
        thread: Thread,
        session: String,
        key: String,
    ) -> Result<Value> {
        self.start_with(thread, session, key, None).await
    }
    pub(crate) async fn start_with(
        self: &Arc<Self>,
        thread: Thread,
        session: String,
        key: String,
        dropped: Option<(PathBuf, Arc<DropAuthority>)>,
    ) -> Result<Value> {
        self.session(&session)?;
        if !valid_key(&key) {
            return Err(Failure::Invalid);
        }
        let owner = self.owner(&thread).await?;
        let existing = |l: &Ledger| -> Result<Option<Value>> {
            if let Some(seq) = l.keys.get(&key) {
                if dropped.is_some() {
                    return Err(Failure::Conflict);
                }
                let e = l.entries.get(seq).ok_or(Failure::Missing)?;
                if e.key.as_deref() != Some(key.as_str()) || !e.owned(&thread, &owner) {
                    return Err(Failure::Missing);
                }
                Ok(Some(e.render(&self.session)))
            } else {
                Ok(None)
            }
        };
        if let Some(v) = existing(&lock(&self.ledger))? {
            return Ok(v);
        }
        let Ok(_start) = self.starts.try_lock() else {
            return existing(&lock(&self.ledger))?.ok_or(Failure::Conflict);
        };
        if let Some(v) = existing(&lock(&self.ledger))? {
            return Ok(v);
        }
        let handshake = self.gates(owner.clone(), thread.clone(), None).await?;
        if let Some((_, authority)) = &dropped
            && (!authority.live() || authority.thread != thread
                || authority.owner.plugin_id != owner.plugin_id
                || authority.owner.account_id != owner.account_id
                || authority.owner.created_at != owner.created_at
                || !Arc::ptr_eq(&authority.run.capabilities, &handshake.capabilities))
        {
            return Err(Failure::Conflict);
        }
        let (generation, guard) = self.core.accounts().storage_lease(&owner).await?;
        if lock(&self.ledger).unsettled_charge {
            return Err(Failure::Conflict);
        }
        let slot = self
            .scan
            .clone()
            .try_acquire_owned()
            .map_err(|_| Failure::Conflict)?;
        let reader = self
            .readers
            .clone()
            .try_read_owned()
            .map_err(|_| Failure::Unavailable)?;
        if self.stop.is_cancelled() {
            return Err(Failure::Unavailable);
        }
        let service = self.clone();
        let owner_copy = owner.clone();
        let original = dropped.as_ref().map(|(_, original)| original.clone());
        let (_slot, _guard) = blocking(move || {
            let _reader = reader;
            if let Some(original) = &original
                && !original.current_target(&service)
            {
                return Err(Failure::Conflict);
            }
            let inv = service
                .store()
                .map_err(|_| Failure::Unavailable)?
                .inventory();
            budget(&inv, &service.fs_owner(&owner_copy), 1).map_err(|_| Failure::Conflict)?;
            Ok((slot, guard))
        })
        .await?;
        let binding=self.core.accounts().storage_binding_for(&owner.account_id).await?;
        if binding.owner().plugin_id!=owner.plugin_id || binding.owner().created_at!=owner.created_at {
            return Err(Failure::Conflict);
        }
        self.core.stage_publisher().check_capacity(&binding,1).await.map_err(|_|Failure::Conflict)?;
        drop(binding); // No storage binding is retained by the user dialog.
        let chooser = if dropped.is_none() {
            Some(lock(&self.provider).clone().ok_or(Failure::Unsupported)?)
        } else {
            None
        };
        let mut l = lock(&self.ledger);
        if let Some(v) = existing(&l)? {
            return Ok(v);
        }
        l.capacity()?;
        if l.keys.len() + l.photo_keys.len() >= KEYS || l.unsettled_charge {
            return Err(Failure::Conflict);
        }
        if generation.is_cancelled() || handshake.token.is_cancelled()
            || dropped.as_ref().is_some_and(|(_, authority)| !authority.live())
        {
            return Err(Failure::Conflict);
        }
        let (action, state) = if let Some((path, authority)) = dropped {
            (Action::NativeDrop(path, authority), State::Copying)
        } else {
            (Action::Choose(chooser.ok_or(Failure::Unsupported)?), State::Choosing)
        };
        let stage = token().map_err(|_| Failure::Internal)?;
        if l.ids.contains_key(&stage) || l.photos.contains_key(&stage) {
            return Err(Failure::Conflict);
        }
        let seq = l.insert(Entry {
            stage,
            key: Some(key),
            thread,
            plugin: owner.plugin_id.clone(),
            birth: owner.created_at,
            generation,
            retired: false,
            import_origin: None,
            recording: None,
            state,
            name: None,
            bytes: None,
            format: None,
            copied: None,
            bound: None,
            intent: None,
            proven: false,
            outbox_row: None,
            problem: None,
            active: None,
        });
        Ok(self.launch(&mut l, seq, owner, action, Some(handshake)))
    }
    pub(crate) async fn send(
        self: &Arc<Self>,
        thread: Thread,
        session: String,
        id: String,
        intent: fs::Intent,
        reply_owner: Option<ch_core::runtime::AccountStorageObservation>,
    ) -> Result<Value> {
        self.send_intent(thread, session, id, intent, None, reply_owner).await
    }

    pub(super) async fn send_intent(self: &Arc<Self>, thread: Thread, session: String, id: String,
        intent: fs::Intent, recording: Option<RecordingKind>,
        reply_owner: Option<ch_core::runtime::AccountStorageObservation>) -> Result<Value> {
        self.session(&session)?;
        intent.check().map_err(|_| Failure::Invalid)?;
        let owner = self.owner(&thread).await?;
        if recording.is_none() && (intent.reply.is_some() != reply_owner.is_some()
            || intent.reply.is_some() && intent.schedule_at.is_none())
        {
            return Err(Failure::Unsupported);
        }
        if reply_owner.as_ref().is_some_and(|reply| reply.is_revoked()
            || reply.owner().account_id != owner.account_id || reply.owner().plugin_id != owner.plugin_id
            || reply.owner().created_at != owner.created_at)
        {
            return Err(Failure::Conflict);
        }
        let existing = |l: &Ledger| -> Result<Option<Value>> {
            let n = Self::sequence(l, &id, &thread, &owner)?;
            let e = &l.entries[&n];
            if e.recording != recording {
                return Err(Failure::Unsupported);
            }
            if let Some(frozen) = &e.intent {
                if frozen != &intent {
                    return Err(Failure::Conflict);
                }
                return Ok(Some(e.render(&self.session)));
            }
            if e.state != State::Ready || e.active.is_some() {
                // Capture the refusal at its boundary: Ready can be visible
                // before the copy task's finish clears its active marker.
                #[cfg(test)]
                eprintln!(
                    "ingress send refused: boundary=stage_idle; ready={}; active={}",
                    e.state == State::Ready,
                    e.active.is_some()
                );
                return Err(Failure::Conflict);
            }
            Ok(None)
        };
        let recovery = {
            let l = lock(&self.ledger);
            if existing(&l)?.is_some() {
                let n = Self::sequence(&l, &id, &thread, &owner)?;
                Some((n, l.entries[&n].clone()))
            } else {
                None
            }
        };
        if let Some((n, old)) = recovery {
            let service = self.clone();
            return blocking(move || {
                service.reconcile(n, &old, &owner);
                let l = lock(&service.ledger);
                let actual = l
                    .entries
                    .get(&n)
                    .filter(|e| e.owned(&thread, &owner))
                    .ok_or(Failure::Missing)?;
                if actual.intent.as_ref() != Some(&intent) {
                    return Err(Failure::Conflict);
                }
                Ok(actual.render(&service.session))
            })
            .await;
        }
        let handshake = self
            .gates(owner.clone(), thread.clone(), Some(intent.clone()))
            .await?;
        if recording.is_some_and(|kind| !kind.supported(&handshake.capabilities)) {
            return Err(Failure::Unsupported);
        }
        let schedule = if let Some(date) = intent.schedule_at {
            if !ch_core::outbox::valid_text_schedule(date, ch_db::now_millis()) {
                return Err(Failure::Invalid);
            }
            if !self.core.host().supports_file_schedule(&owner.plugin_id, &owner.account_id) {
                return Err(Failure::Unsupported);
            }
            let binding = match &reply_owner {
                Some(original) => self.core.accounts().storage_binding_for_observation(original).await
                    .map_err(|_| Failure::Conflict)?,
                None => self.core.accounts().storage_binding_for(&owner.account_id).await?,
            };
            if binding.owner().plugin_id != owner.plugin_id || binding.owner().created_at != owner.created_at {
                return Err(Failure::Conflict);
            }
            Some(self.outbox.capture_file_schedule(binding.observation(), thread.chat_id.clone(),
                thread.topic_id.clone(), date, intent.reply.clone()).await.map_err(|error| Failure::from(&error))?)
        } else {
            None
        };
        let mut l = lock(&self.ledger);
        if let Some(v) = existing(&l)? {
            return Ok(v);
        }
        l.capacity()?;
        let n = Self::sequence(&l, &id, &thread, &owner)?;
        let e = l.entries.get_mut(&n).ok_or(Failure::Missing)?;
        if e.format == Some(fs::Format::Mp4) && !intent.as_file && !handshake.capabilities.file_picker_mp4_video() {
            return Err(Failure::Unsupported);
        }
        e.state = State::Verifying;
        e.intent = Some(intent.clone());
        e.problem = None;
        Ok(self.launch(&mut l, n, owner, Action::Send(intent, schedule), Some(handshake)))
    }
    pub(crate) async fn cancel(
        self: &Arc<Self>,
        t: Thread,
        session: String,
        id: String,
    ) -> Result<Value> {
        self.cancel_with_origin(t, session, id, None).await
    }

    pub(super) async fn cancel_with_origin(
        self: &Arc<Self>, t: Thread, session: String, id: String,
        origin: Option<&crate::FileImportOrigin>,
    ) -> Result<Value> {
        self.session(&session)?;
        let owner = self.owner(&t).await?;
        let mut l = lock(&self.ledger);
        let n = Self::sequence(&l, &id, &t, &owner)?;
        if l.import.as_ref().is_some_and(|transfer| transfer.sequence() == n) {
            return Err(Failure::Conflict);
        }
        let e = l.entries.get_mut(&n).ok_or(Failure::Missing)?;
        if let Some(origin) = origin {
            if !e.import_origin.as_ref().is_some_and(|original| original.same(origin)) {
                return Err(Failure::Missing);
            }
            if origin.is_closed() {
                return Err(Failure::Conflict);
            }
        }
        match e.state {
            State::Choosing | State::Copying | State::Verifying => {
                if let Some(c) = &e.active {
                    c.cancel();
                }
                e.state = State::Cancelling;
                events::notify(&self.changes, &t.account_id);
                Ok(e.render(&self.session))
            }
            State::Ready | State::AlbumSent if e.active.is_none() => {
                l.capacity()?;
                l.entries.get_mut(&n).ok_or(Failure::Missing)?.state = State::Cancelling;
                Ok(self.launch(&mut l, n, owner, Action::Discard, None))
            }
            State::Enqueuing | State::Enqueued | State::AdmissionUnknown | State::AlbumSending | State::AlbumUnknown => Err(Failure::Conflict),
            _ => Ok(e.render(&self.session)),
        }
    }
    fn launch(
        self: &Arc<Self>,
        l: &mut Ledger,
        n: u64,
        owner: AccountRow,
        action: Action,
        run: Option<Run>,
    ) -> Value {
        // Called while admission/close and the four-job limit are locked together.
        let e = l.entries.get_mut(&n).expect("registered ingress receipt");
        let cancel = self.stop.child_token();
        e.active = Some(cancel.clone());
        let j = Arc::new(Job {
            s: self.clone(),
            seq: n,
            owner,
            thread: e.thread.clone(),
            stage: e.stage.clone(),
            cancel,
            generation: e.generation.clone(),
            run,
            drop_authority: match &action {
                Action::NativeDrop(_, authority) => Some(authority.clone()),
                _ => None,
            },
        });
        let value = e.render(&self.session);
        events::notify(&self.changes, &e.thread.account_id);
        l.tasks.push(tokio::spawn(async move {
            let result = AssertUnwindSafe(j.run(action))
                .catch_unwind()
                .await
                .unwrap_or_else(|_| Err(Problem::new("internal", "storage")));
            j.finish(result);
        }));
        value
    }
}
impl Job {
    fn entry(&self) -> Entry {
        lock(&self.s.ledger).entries[&self.seq].clone()
    }
    fn update(&self, f: impl FnOnce(&mut Entry)) {
        if let Some(e) = lock(&self.s.ledger).entries.get_mut(&self.seq) {
            f(e);
        }
        self.s.notify(self.seq);
    }
    fn check(&self, life: &CancellationToken) -> std::result::Result<(), fs::Error> {
        if self.cancel.is_cancelled()
            || self.generation.is_cancelled()
            || self.run.as_ref().is_some_and(|r| r.token.is_cancelled())
            || self.drop_authority.as_ref().is_some_and(|authority| !authority.live())
            || life.is_cancelled()
        {
            Err(fs::Error::Cancelled)
        } else {
            Ok(())
        }
    }
    fn effective(&self, intent: Option<&fs::Intent>) -> std::result::Result<u64, fs::Error> {
        let (limit, live) = self
            .s
            .eligible(&self.owner, &self.thread, intent)
            .map_err(|_| fs::Error::TargetChanged)?;
        if !self
            .run
            .as_ref()
            .is_some_and(|r| !r.token.is_cancelled() && Arc::ptr_eq(&r.capabilities, &live))
        {
            return Err(fs::Error::TargetChanged);
        }
        if self.drop_authority.as_ref().is_some_and(|authority| !authority.current_target(&self.s)) {
            return Err(fs::Error::TargetChanged);
        }
        Ok(limit)
    }
    fn mp4_video(&self) -> bool {
        self.run.as_ref().is_some_and(|run| run.capabilities.file_picker_mp4_video())
    }
    async fn run_revoked(&self) {
        match &self.run {
            Some(run) => run.token.cancelled().await,
            None => std::future::pending::<()>().await,
        }
    }
    async fn run(self: &Arc<Self>, action: Action) -> Work<Option<Binding>> {
        let lease = self
            .s
            .core
            .accounts()
            .storage_lease(&self.owner)
            .await
            .map_err(|_| fs::Error::TargetChanged)?;
        let (life, guard) = lease;
        self.check(&life)?;
        let source = if let Action::Choose(provider) = &action {
            let slot = tokio::select! {
                _=self.cancel.cancelled()=>return Err(fs::Error::Cancelled.into()),
                _=life.cancelled()=>return Err(fs::Error::TargetChanged.into()),
                _=self.run_revoked()=>return Err(fs::Error::TargetChanged.into()),
                slot=self.s.scan.clone().acquire_owned()=>slot.map_err(|_|fs::Error::Cancelled)?,
            };
            let j = self.clone();
            let life_before = life.clone();
            tokio::task::spawn_blocking(move || -> Work<()> {
                let (_guard, _slot) = (guard, slot);
                j.check(&life_before)?;
                j.effective(None)?;
                budget(&j.s.store()?.inventory(), &j.s.fs_owner(&j.owner), 1)
            })
            .await
            .map_err(|_| fs::Error::Storage)??;
            let binding=self.s.core.accounts().storage_binding_for(&self.owner.account_id).await
                .map_err(|_|fs::Error::TargetChanged)?;
            if binding.owner().plugin_id!=self.owner.plugin_id || binding.owner().created_at!=self.owner.created_at {
                return Err(fs::Error::TargetChanged.into());
            }
            self.s.core.stage_publisher().check_capacity(&binding,1).await?;
            drop(binding); // The actual bounded capacity job has closed all its FDs.
            let (tx, rx) = tokio::sync::oneshot::channel();
            // The callback holds only the channel, never an app, task, fd, or directory lease.
            self.check(&life)?;
            provider.choose_open(Box::new(move |r| {
                let _ = tx.send(r);
            }));
            let answer = tokio::select! {
                biased;
                _=self.cancel.cancelled()=>return Err(fs::Error::Cancelled.into()),
                _=life.cancelled()=>return Err(fs::Error::TargetChanged.into()),
                _=self.run_revoked()=>return Err(fs::Error::TargetChanged.into()),
                answer=rx=>answer,
            };
            match answer {
                Ok(Ok(Some(path))) => Some(path),
                Ok(Ok(None)) => {
                    self.update(|e| e.state = State::Cancelled);
                    return Ok(None);
                }
                Ok(Err(SaveDialogError::Uncertain)) | Err(_) => {
                    return Err(Problem::new("unavailable", "chooserUncertain"));
                }
                Ok(Err(_)) => return Err(Problem::new("unavailable", "unavailable")),
            }
        } else {
            drop(guard);
            None
        };
        // Capture one exact Accounts-issued owner+Gate for actual verification/admission.
        // The original chooser generation remains an independent permanent veto.
        let binding = self.s.core.accounts().storage_binding_for(&self.owner.account_id)
            .await.map_err(|_| fs::Error::TargetChanged)?;
        if binding.owner().plugin_id != self.owner.plugin_id
            || binding.owner().created_at != self.owner.created_at {
            return Err(fs::Error::TargetChanged.into());
        }
        let current = binding.revocation();
        self.check(&life)?;
        self.check(&current)?;
        let slot = tokio::select! {
            biased;
            _=self.cancel.cancelled()=>return Err(fs::Error::Cancelled.into()),
            _=life.cancelled()=>return Err(fs::Error::TargetChanged.into()),
            _=self.run_revoked()=>return Err(fs::Error::TargetChanged.into()),
            s=self.s.scan.clone().acquire_owned()=>s.map_err(|_|fs::Error::Cancelled)?,
        };
        let j = self.clone();
        tokio::task::spawn_blocking(move || {
            // Detached request futures cannot drop these guards while blocking filesystem work still runs.
            let _slot = slot;
            j.check(&life)?;
            j.check(&current)?;
            match action {
                Action::Choose(_) => {
                    let store=j.s.store()?;let a=j.s.fs_owner(&j.owner);
                    let copied = j.copy(&store, &a, source.ok_or(fs::Error::UnsafeSource)?, &life, binding)?;
                    j.update(|e| {
                        e.problem = None;
                        e.bind(copied);
                    });
                    Ok(None)
                }
                Action::NativeDrop(path, _) => {
                    let store=j.s.store()?;let a=j.s.fs_owner(&j.owner);
                    let copied = j.copy(&store, &a, path, &life, binding)?;
                    #[cfg(test)]
                    j.s.at("native-copy-scan-held").expect("native copy scanner checkpoint");
                    // The next member may start on Ready. Only the async settlement
                    // may report Ready, after this actual worker drops the scan slot.
                    Ok(Some(copied))
                }
                Action::Send(i, schedule) => {
                    let store=j.s.store()?;let a=j.s.fs_owner(&j.owner);
                    j.admit(&store, &a, &i, schedule, &life, &binding).map(|()| None)
                },
                Action::Discard => j.discard(&life, &binding).map(|()| None),
            }
        })
        .await
        .map_err(|_| fs::Error::Storage)?
    }
    fn copy(
        self: &Arc<Self>,
        store: &fs::Store,
        owner: &fs::Owner,
        path: PathBuf,
        life: &CancellationToken,
        binding: ch_core::runtime::AccountStorageBinding,
    ) -> Work<Binding> {
        let limit = self.effective(None)?;
        let readers=self.s.core.stage_mutations().read_scope()?;
        let source = fs::Source::open_counted(&path,&self.s.private_roots(),limit,readers)?;
        drop(path);
        let size = source.len();
        // The one scan permit covers inventory, reservation, temporary allocation, and settlement.
        // No other ingress allocation can start before the next complete inventory.
        if lock(&self.s.ledger).unsettled_charge {
            return Err(Problem::capacity());
        }
        budget(&store.inventory(), owner, size)?;
        self.check(life)?;
        self.update(|e| {
            if e.state != State::Cancelling {
                e.state = State::Copying;
            }
            e.bytes = Some(size);
            e.copied = Some(0);
        });
        let scope = fs::Scope {
            account: owner.account.clone(),
            plugin: owner.plugin.clone(),
            account_created: owner.account_created,
            chat: self.thread.chat_id.clone(),
            topic: self.thread.topic_id.clone(),
        };
        let job=self.clone();let copy_life=life.clone();
        let staged = store.stage_bound(
            owner,
            binding,
            self.s.core.stage_publisher(),
            ch_core::managed_stage::CopyDescription {
                stage_id:self.stage.clone(),scope,created:ch_db::now_millis(),
                name:source.display_name().to_owned(),size,limit,
                mp4_video: self.mp4_video(),
            },
            source,
            move |n| {
                job.check(&copy_life)?;
                #[cfg(test)]
                if n == size {
                    job.s.at("copy-publication")?;
                }
                let limit = (n == size).then(|| job.effective(None));
                // A disarm may invalidate eligibility during its DB read.
                // Preserve the original cancellation rather than reporting a changed target.
                job.check(&copy_life)?;
                if let Some(limit) = limit && size > limit? {
                    return Err(fs::Error::TooLarge);
                }
                let mut l = lock(&job.s.ledger);
                if let Some(e) = l.entries.get_mut(&job.seq) {
                    e.copied = Some(n);
                }
                l.dirty.insert(job.thread.account_id.clone());
                Ok(())
            },
        );
        if matches!(staged, Err(fs::Error::Unknown)) {
            lock(&self.s.ledger).unsettled_charge = true;
        }
        let manifest = staged?;
        self.s.inventory_changed();
        Ok(Binding {
            path:owner.uploads.join(&manifest.stage_id).join("bytes"),
            manifest,
        })
    }
    fn stage(&self, store: &fs::Store, owner: &fs::Owner) -> Work<fs::Stage> {
        let entry = self.entry();
        let b = entry.bound.ok_or(fs::Error::Integrity)?;
        let stage = store.recover(owner, &self.stage)?;
        if stage.manifest() != &b.manifest || stage.managed_path() != b.path {
            return Err(fs::Error::StageChanged.into());
        }
        Ok(stage)
    }
    fn admit(
        &self,
        store: &fs::Store,
        owner: &fs::Owner,
        i: &fs::Intent,
        schedule: Option<Arc<ch_core::outbox::FileSchedule>>,
        life: &CancellationToken,
        binding: &ch_core::runtime::AccountStorageBinding,
    ) -> Work<()> {
        let stage = self.stage(store, owner)?;
        let limit = self.effective(Some(i))?;
        let m = stage.manifest();
        if let Some(kind) = m.recording_kind()
            && !self.run.as_ref().is_some_and(|run| kind.supported(&run.capabilities))
        {
            let reason = match kind {
                RecordingKind::Voice => "voiceUnavailable",
                RecordingKind::VideoNote => "videoNoteUnavailable",
            };
            return Err(Problem::new("unsupported", reason));
        }
        if !matches!(m.phase, fs::Phase::Ready)
            || self
                .s
                .outbox
                .get_by_client_id(&m.client_id)
                .map_err(|_| fs::Error::Storage)?
                .is_some()
        {
            return Err(fs::Error::Integrity.into());
        }
        let check = || {
            self.check(life)?;
            if schedule.as_ref().is_some_and(|original| !original.live()) {
                return Err(fs::Error::TargetChanged);
            }
            Ok(())
        };
        let verified: fs::Verified = stage.verify_bound(binding, limit, |_| check())?;
        if self.owner.plugin_id == "telegram" && m.format == fs::Format::Mp4
            && !i.as_file && !verified.valid_telegram_video()? {
            return Err(Problem::new("invalid_request", "invalidVideo"));
        }
        if self.s.album_stage_status(&self.owner, &m.stage_id).map_err(|_| fs::Error::Storage)?
            != ch_core::album_sends::StageStatus::Unused
        {
            return Err(fs::Error::Integrity.into());
        }
        if m.size > self.effective(Some(i))? {
            return Err(fs::Error::TooLarge.into());
        }
        if self
            .s
            .outbox
            .get_by_client_id(&m.client_id)
            .map_err(|_| fs::Error::Storage)?
            .is_some()
        {
            return Err(fs::Error::Integrity.into());
        }
        if schedule.as_ref().is_some_and(|original| !self.s.outbox.file_schedule_current(original)) {
            return Err(fs::Error::TargetChanged.into());
        }
        // The same lock as cancel decides which side wins the hand-off.
        {
            let mut l = lock(&self.s.ledger);
            check()?;
            let e = l.entries.get_mut(&self.seq).ok_or(fs::Error::Integrity)?;
            if e.state != State::Verifying {
                return Err(fs::Error::Cancelled.into());
            }
            e.state = State::Enqueuing;
        }
        self.s.notify(self.seq);
        let claim: fs::LiveClaim = verified.claim(i.clone())?;
        self.s.inventory_changed();
        self.update(|e| {
            e.bound = Some(Binding {
                manifest: claim.manifest().clone(),
                path: stage.managed_path(),
            });
            e.outbox_row = Some("unchecked");
        });
        // The live claim is consumed exactly once, even if the reply/receipt update fails.
        if life.is_cancelled() || m.size > self.effective(Some(i))? {
            return Err(fs::Error::TargetChanged.into());
        }
        #[cfg(test)]
        self.s.at("claimed")?;
        self.check(life)?;
        let original_run = if i.silent {
            Some(self.run.as_ref().ok_or(fs::Error::TargetChanged)?.token.clone())
        } else {
            None
        };
        let claim=claim.into_core()?;
        tokio::runtime::Handle::current().block_on(async {
            match schedule {
                Some(original) => self.s.outbox.enqueue_managed_file_scheduled(claim, original).await,
                None => self.s.outbox.enqueue_managed_file_checked_for_run(claim, original_run).await,
            }
        }).map_err(|_| Problem::unknown())?;
        self.update(|e| {
            e.proven = true;
            e.state = State::Enqueued;
            e.outbox_row = Some("present");
            e.problem = None;
        });
        #[cfg(test)]
        self.s.at("committed")?;
        // Core already consumed the live claim after the known durable receipt.
        let consumed=store.recover(owner,&self.stage)?;
        self.s.inventory_changed();
        self.update(|e| {
            e.bind(Binding {
                manifest: consumed.manifest().clone(),
                path: consumed.managed_path(),
            })
        });
        // A local phase update cannot erase the known exact durable receipt.
        self.update(|e| {
            e.state=State::Enqueued;e.proven=true;e.problem=None;e.outbox_row=Some("present");
        });
        Ok(())
    }
    fn discard(&self, life: &CancellationToken,
        binding:&ch_core::runtime::AccountStorageBinding) -> Work<()> {
        self.check(life)?;
        let original=self.entry().bound.ok_or(fs::Error::Integrity)?;
        let result=tokio::runtime::Handle::current().block_on(self.s.core.stage_publisher()
            .discard_ready(binding,original.manifest.clone()));
        self.s.inventory_changed();
        let closed=match result {
            Ok(ch_core::managed_stage::ReadyDiscard::Fresh(closed))=>closed,
            Ok(ch_core::managed_stage::ReadyDiscard::Historical|ch_core::managed_stage::ReadyDiscard::Retained)
                | Err(fs::Error::Unknown)=>{
                lock(&self.s.ledger).unsettled_charge=true;
                return Err(fs::Error::Unknown.into());
            }
            Err(error)=>return Err(error.into()),
        };
        // Even successful logical history cannot free this selection. Only the
        // freshly earned actual close result consumes its exact original binding.
        if closed.validate_original(binding,&original.manifest,&original.path).is_err() {
            lock(&self.s.ledger).unsettled_charge=true;
            return Err(fs::Error::Unknown.into());
        }
        #[cfg(test)]
        if let Err(error)=self.s.at("discard-settlement") {
            lock(&self.s.ledger).unsettled_charge=true;
            return Err(error.into());
        }
        self.update(|e| {
            e.state = State::Cancelled;e.problem = None;e.bound = None;e.intent = None;
        });
        Ok(())
    }
    fn finish(&self, res: Work<Option<Binding>>) {
        let album_sent = res.as_ref().is_err_and(|problem| !problem.outcome_unknown)
            && self.entry().state == State::Cancelling
            && self.s.album_stage_status(&self.owner, &self.stage)
                .is_ok_and(|status| status == ch_core::album_sends::StageStatus::Sent);
        self.update(|e| {
            match res {
                Ok(Some(copied)) => {
                    e.problem = None;
                    e.bind(copied);
                }
                Ok(None) => {}
                Err(mut problem) => {
                    if matches!(e.state, State::Enqueuing | State::AdmissionUnknown) {
                        e.state = State::AdmissionUnknown;
                        e.outbox_row = Some("unchecked");
                        problem.outcome_unknown = true;
                    } else if e.proven {
                        e.state = State::Enqueued;
                    } else if e.bound.is_some() {
                        if album_sent {
                            e.state = State::AlbumSent;
                        } else if matches!(
                            problem.reason,
                            "sourceChanged" | "stageChanged" | "integrity" | "storage"
                        ) {
                            e.state = State::Failed;
                        } else {
                            e.state = State::Ready;
                        }
                        e.intent = None;
                    } else if problem.outcome_unknown {
                        // A protected birth/Ready write may survive cancellation.
                        // Its unknown charged copy cannot be shown as a free cancel.
                        e.state = State::Failed;
                    } else if e.state == State::Cancelling || problem.reason == "interrupted" {
                        e.state = State::Cancelled;
                    } else {
                        e.state = State::Failed;
                    }
                    e.problem = Some(problem);
                }
            }
            e.active = None;
        });
    }
}
