//! The desktop accepts only existing stage IDs for the same exact conversation.
use super::*;
use ch_core::{
    album_sends::{self, StageStatus},
    managed_stage::VerifiedStageBinding,
    runtime::AccountStorageBinding,
};
use ch_protocol::common::Timestamp;
use futures_util::FutureExt;
use std::panic::AssertUnwindSafe;

pub(crate) struct AlbumOptions {
    pub(crate) caption: String,
    pub(crate) silent: bool,
    pub(crate) reply_to: Option<crate::replies::Selection>,
    pub(crate) schedule_at: Option<Timestamp>,
}

impl crate::App {
    pub(crate) async fn send_staged_album(
        &self,
        thread: Thread,
        session: String,
        stage_ids: Vec<String>,
        options: AlbumOptions,
    ) -> Result<Value> {
        let AlbumOptions { caption, silent, reply_to, schedule_at } = options;
        if schedule_at.is_some_and(|date| silent || !ch_core::outbox::valid_text_schedule(date, ch_db::now_millis())) {
            return Err(Failure::Invalid);
        }
        let reply = if let Some(selection) = reply_to {
            let owner = self.text_admissions.replies.resolve(&thread.account_id, &selection)?;
            let binding = self.core.accounts().storage_binding_for_observation(&owner).await?;
            let scope = fs::Scope {
                account: thread.account_id.clone(),
                plugin: owner.owner().plugin_id.clone(),
                account_created: owner.owner().created_at,
                chat: thread.chat_id.clone(),
                topic: thread.topic_id.clone(),
            };
            let row = selection.row_key.parse().map_err(|_| Failure::Invalid)?;
            Some(self.read(move |db| {
                if binding.is_revoked() { return Err(Failure::Conflict); }
                let reply = album_sends::Reply::capture(db.conn(), owner, scope, selection.message_id, row)
                    .map_err(|_| Failure::Conflict)?;
                if binding.is_revoked() { return Err(Failure::Conflict); }
                Ok(reply)
            }).await?)
        } else {
            None
        };
        self.ingress.send_album(thread, session, stage_ids, album_sends::Intent { caption, silent, reply, schedule: None }, schedule_at).await
    }
}

impl Service {
    pub(crate) async fn send_album(
        self: &Arc<Self>,
        thread: Thread,
        session: String,
        stage_ids: Vec<String>,
        mut intent: album_sends::Intent,
        schedule_at: Option<Timestamp>,
    ) -> Result<Value> {
        self.session(&session)?;
        let count = stage_ids.len();
        if !(2..=album_sends::MAX_ITEMS).contains(&count)
            || stage_ids.iter().collect::<BTreeSet<_>>().len() != count
            || intent.caption.len() > 4096
            || intent.caption.chars().count() > 1024
        {
            return Err(Failure::Invalid);
        }
        if !self.available() {
            return Err(Failure::Unsupported);
        }
        let owner = self.owner(&thread).await?;
        if owner.plugin_id == "max" && thread.topic_id.is_some() {
            return Err(Failure::Unsupported);
        }
        let host = self.core.host();
        let run = host
            .running_account_token(&owner.plugin_id, &owner.account_id)
            .ok_or(Failure::Unavailable)?;
        let state = host.plugin_state(&owner.plugin_id);
        if !state.as_ref().and_then(|state| album_sends::album_limit(&owner.plugin_id, state))
            .is_some_and(|max| count <= max)
            || intent.silent && !state.as_ref().and_then(|state| state.capabilities())
                .is_some_and(|caps| matches!(caps.get("send.silent"), Some(ch_protocol::Flag::Bool(true))))
        {
            return Err(Failure::Unsupported);
        }
        let binding = self
            .core
            .accounts()
            .storage_binding_for(&owner.account_id)
            .await?;
        if binding.owner().created_at != owner.created_at
            || binding.owner().plugin_id != owner.plugin_id
        {
            return Err(Failure::Conflict);
        }
        let observed = binding.observation();
        if let Some(date) = schedule_at {
            if !host.supports_album_schedule(&owner.plugin_id, &owner.account_id) {
                return Err(Failure::Unsupported);
            }
            let scope = fs::Scope { account: owner.account_id.clone(), plugin: owner.plugin_id.clone(),
                account_created: owner.created_at, chat: thread.chat_id.clone(), topic: thread.topic_id.clone() };
            intent.schedule = Some(album_sends::Schedule::capture(&self.core, observed.clone(), scope, date,
                intent.reply.as_ref()).await.map_err(album_failure)?);
        }
        let (reply, result) = tokio::sync::oneshot::channel();
        {
            let mut ledger = lock(&self.ledger);
            ledger.capacity()?;
            let entries = stage_ids
                .iter()
                .map(|id| {
                    let seq = Self::sequence(&ledger, id, &thread, &owner)?;
                    let entry = &ledger.entries[&seq];
                    if entry.state != State::Ready
                        || entry.active.is_some()
                        || entry.intent.is_some()
                        || !matches!(
                            entry.format,
                            Some(fs::Format::Jpeg | fs::Format::Png | fs::Format::Mp4)
                        )
                    {
                        return Err(Failure::Conflict);
                    }
                    let staged = entry.bound.clone().ok_or(Failure::Conflict)?;
                    if album_sends::item_kind(
                        &owner.plugin_id,
                        staged.manifest.format,
                        staged.manifest.size,
                    )
                    .is_none()
                    {
                        return Err(Failure::Unsupported);
                    }
                    Ok((seq, staged))
                })
                .collect::<Result<Vec<_>>>()?;
            let active = self.stop.child_token();
            for (seq, _) in &entries {
                let entry = ledger.entries.get_mut(seq).ok_or(Failure::Conflict)?;
                entry.active = Some(active.clone());
                entry.state = State::AlbumSending;
                entry.problem = None;
            }
            events::notify(&self.changes, &owner.account_id);
            let service = self.clone();
            ledger.tasks.push(tokio::spawn(async move {
                let work = service.run_album(&thread, binding, &entries, intent, run, active);
                let resolved = AssertUnwindSafe(work)
                    .catch_unwind()
                    .await
                    .unwrap_or(Err(Failure::OutcomeUnknown));
                let collect = matches!(&resolved, Ok(album_sends::Receipt::Scheduled { .. }));
                let state = match resolved {
                    Ok(_) => State::AlbumSent,
                    Err(Failure::OutcomeUnknown) => State::AlbumUnknown,
                    Err(_) => State::Ready,
                };
                {
                    let mut ledger = lock(&service.ledger);
                    for (seq, _) in &entries {
                        if let Some(entry) = ledger.entries.get_mut(seq) {
                            entry.state = state;
                            if !collect { entry.active = None; }
                        }
                    }
                }
                events::notify(&service.changes, &owner.account_id);
                let _ = reply.send(resolved.map(|receipt| match receipt {
                    album_sends::Receipt::Sent { message_id } => json!({"status":"sent","messageId":message_id}),
                    album_sends::Receipt::Scheduled { schedule_at, scheduled_message_ids } => json!({"status":"scheduled",
                        "scheduleAt":schedule_at.unix_millis().to_string(),"scheduledMessageIds":scheduled_message_ids}),
                }));
                if collect { service.collect_scheduled_album(observed, &entries).await; }

            }));
        }
        result.await.map_err(|_| Failure::OutcomeUnknown)?
    }

    async fn run_album(
        self: &Arc<Self>,
        thread: &Thread,
        binding: AccountStorageBinding,
        entries: &[(u64, Binding)],
        intent: album_sends::Intent,
        run: CancellationToken,
        active: CancellationToken,
    ) -> Result<album_sends::Receipt> {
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
        let service = self.clone();
        let captures: Vec<_> = entries.iter().map(|(_, binding)| binding.clone()).collect();
        let owner = binding.owner().clone();
        let thread = thread.clone();
        let scan_run = run.clone();
        let scan_active = active.clone();
        let schedule = intent.schedule.clone();
        let proofs = blocking(move || {
            let (_slot, _reader) = (slot, reader);
            let (limit, caps) = service.eligible(&owner, &thread, None)?;
            let check = || {
                if binding.is_revoked() || scan_run.is_cancelled() || scan_active.is_cancelled()
                    || schedule.as_ref().is_some_and(|original| !original.live())
                {
                    Err(fs::Error::Cancelled)
                } else {
                    Ok(())
                }
            };
            let store = service.store().map_err(|_| Failure::Unavailable)?;
            let fs_owner = service.fs_owner(&owner);
            captures
                .iter()
                .map(|capture| {
                    if capture.manifest.format == fs::Format::Mp4 && !caps.file_picker_mp4_video() {
                        return Err(Failure::Unsupported);
                    }
                    let stage = store
                        .recover(&fs_owner, &capture.manifest.stage_id)
                        .map_err(|_| Failure::Conflict)?;
                    if stage.manifest() != &capture.manifest || stage.managed_path() != capture.path
                    {
                        return Err(Failure::Conflict);
                    }
                    stage
                        .verify_bound(&binding, limit, |_| check())
                        .and_then(fs::Verified::into_core)
                        .map_err(|_| Failure::Conflict)
                })
                .collect::<Result<Vec<VerifiedStageBinding>>>()
        })
        .await?;
        album_sends::execute(self.core.clone(), proofs, intent, run, active)
            .await
            .map_err(album_failure)
    }

    async fn collect_scheduled_album(
        &self, observed: ch_core::runtime::AccountStorageObservation, entries: &[(u64, Binding)],
    ) {
        let binding = self.core.accounts().storage_binding_for_observation(&observed).await.ok();
        for (seq, original) in entries {
            let (closed, uncertain) = match binding.as_ref() {
                Some(binding) if !self.stop.is_cancelled() => self.collect_album_stage(binding, original).await,
                _ => (false, false),
            };
            let mut ledger = lock(&self.ledger);
            ledger.unsettled_charge |= uncertain;
            if let Some(entry) = ledger.entries.get_mut(seq) {
                entry.active = None;
                if closed {
                    entry.state = State::Cancelled;
                    entry.bound = None;
                    entry.intent = None;
                }
            }
        }
        self.inventory_changed();
        events::notify(&self.changes, &observed.owner().account_id);
    }

    async fn collect_album_stage(&self, binding: &AccountStorageBinding, original: &Binding) -> (bool, bool) {
        let publisher = self.core.stage_publisher();
        let mut disposal = publisher.discard_ready(binding, original.manifest.clone()).await;
        // A valid receipt may arrive just before the original Host flush or an
        // unrelated catalog observer closes its last handle.
        for _ in 0..3 {
            if !matches!(disposal, Err(fs::Error::Busy)) || self.stop.is_cancelled() { break; }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            disposal = publisher.discard_ready(binding, original.manifest.clone()).await;
        }
        match disposal {
            Ok(ch_core::managed_stage::ReadyDiscard::Fresh(closed)) => {
                let exact = closed.validate_original(binding, &original.manifest, &original.path).is_ok();
                (exact, !exact)
            }
            Ok(ch_core::managed_stage::ReadyDiscard::Historical | ch_core::managed_stage::ReadyDiscard::Retained)
                | Err(fs::Error::Unknown) => (false, true),
            Err(_) => (false, false),
        }
    }

    pub(super) fn album_stage_status(
        &self,
        owner: &AccountRow,
        stage: &str,
    ) -> ch_db::Result<StageStatus> {
        album_sends::stage_status(lock(&self.db).conn(), &owner.account_id, stage)
    }
}

fn album_failure(error: album_sends::Error) -> Failure {
    match error {
        album_sends::Error::Unknown => Failure::OutcomeUnknown,
        album_sends::Error::InvalidVideo => Failure::Invalid,
        album_sends::Error::Unavailable | album_sends::Error::Storage(_) => Failure::Unavailable,
        _ => Failure::Conflict,
    }
}
