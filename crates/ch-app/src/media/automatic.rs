use super::*;
use crate::preferences;
use ch_core::runtime::{AutoDownloadDispatch, AutoDownloadTarget};
use std::future::Future;
use tokio::sync::watch;

const MAX_PENDING: usize = 8;
const SETTLEMENT_GRACE: Duration = Duration::from_secs(6);
#[cfg(test)]
type AdoptionCheckpoint = Arc<dyn Fn(&str) + Send + Sync>;

pub(super) enum Admission {
    Pending,
    Downloading {
        attachment: Option<String>,
        handoff: Handoff,
    },
}

#[derive(Clone)]
pub(super) struct Handoff {
    pub(super) source: Arc<AutoDownloadTarget>,
    result: watch::Receiver<HandoffOutcome>,
}

impl Handoff {
    pub(super) fn matches(&self, plugin: &str, thread: &Thread, message_id: &str) -> bool {
        let original = self.source.thread();
        self.source.storage().owner().plugin_id == plugin
            && original.account_id == thread.account_id
            && original.chat_id == thread.chat_id
            && self.source.message_id() == message_id
    }

    pub(super) async fn wait(&mut self) -> HandoffOutcome {
        loop {
            let outcome = self.result.borrow_and_update().clone();
            if !matches!(outcome, HandoffOutcome::Waiting) {
                return outcome;
            }
            if self.result.changed().await.is_err() {
                return HandoffOutcome::Unknown;
            }
        }
    }
}

#[derive(Clone)]
pub(super) enum HandoffOutcome {
    Waiting,
    Settled(Option<Confirmation>),
    Unknown,
}

struct DownloadResponse {
    result: std::result::Result<Value, HostError>,
    bundled: Option<CancellationToken>,
}

#[derive(Clone)]
pub(super) struct Confirmation {
    pub(super) path: String,
    pub(super) bytes: u64,
}

pub(super) struct Downloads {
    serial: Arc<Semaphore>,
    actual: Arc<Semaphore>,
    transfer: Mutex<Option<Transfer>>,
    #[cfg(test)]
    adoption_checkpoint: Mutex<Option<AdoptionCheckpoint>>,
}

impl Default for Downloads {
    fn default() -> Self {
        Self {
            serial: Arc::new(Semaphore::new(1)),
            actual: Arc::new(Semaphore::new(1)),
            transfer: Mutex::default(),
            #[cfg(test)]
            adoption_checkpoint: Mutex::default(),
        }
    }
}

struct Transfer {
    plugin: String,
    thread: Thread,
    message_id: String,
    wire: Arc<OnceLock<i64>>,
    cancel: CancellationToken,
    limit: u64,
}

impl Downloads {
    #[cfg(test)]
    pub(super) fn set_adoption_checkpoint(&self, checkpoint: AdoptionCheckpoint) {
        *lock(&self.adoption_checkpoint) = Some(checkpoint);
    }

    #[cfg(test)]
    pub(super) fn serial_available(&self) -> bool {
        self.serial.available_permits() == 1
    }

    pub(super) fn progress(&self, plugin: &str, wire: i64, progress: &TransferProgressEvent) {
        if let Some(transfer) = lock(&self.transfer).as_ref()
            && transfer.plugin == plugin
            && transfer.wire.get() == Some(&wire)
            && progress.account_id == transfer.thread.account_id
            && progress
                .chat_id
                .as_ref()
                .is_none_or(|id| id == &transfer.thread.chat_id)
            && progress
                .message_id
                .as_ref()
                .is_none_or(|id| id == &transfer.message_id)
            && (progress.done_bytes > transfer.limit
                || progress
                    .total_bytes
                    .is_some_and(|total| total > transfer.limit))
        {
            transfer.cancel.cancel();
        }
    }
}

struct Reservation {
    manager: Weak<MediaJobs>,
    row: i64,
}

impl Drop for Reservation {
    fn drop(&mut self) {
        if let Some(manager) = self.manager.upgrade() {
            lock(&manager.ledger).automatic.remove(&self.row);
        }
    }
}

impl MediaJobs {
    pub(crate) fn offer_automatic(self: &Arc<Self>, source: AutoDownloadTarget) {
        let mut tasks = lock(&self.tasks);
        if self.closed.load(Ordering::Acquire)
            || !source.pending()
            || self
                .preferences
                .automatic_rules(source.accepted_at())
                .is_none()
        {
            return;
        }
        let row = source.row_key();
        {
            let mut ledger = lock(&self.ledger);
            if ledger.automatic.len() >= MAX_PENDING || ledger.automatic.contains_key(&row) {
                return;
            }
            ledger.automatic.insert(row, Admission::Pending);
        }
        let reservation = Reservation {
            manager: Arc::downgrade(self),
            row,
        };
        let manager = self.clone();
        tasks.retain(|task| !task.is_finished());
        tasks.push(tokio::spawn(async move {
            manager
                .automatic_download(Arc::new(source), reservation)
                .await;
        }));
    }

    async fn automatic_download(&self, source: Arc<AutoDownloadTarget>, reservation: Reservation) {
        let cancel = self.stop.child_token();
        let queue = self.automatic.serial.clone();
        let Some(Ok(_serial)) = while_pending(&source, &cancel, queue.acquire_owned()).await else {
            return;
        };
        let key = source.thread();
        let thread = Thread {
            account_id: key.account_id.clone(),
            chat_id: key.chat_id.clone(),
            topic_id: key.topic_id.clone(),
        };
        let row = source.row_key();
        let attachments = while_pending(
            &source,
            &cancel,
            self.core.ingest().with_ingest(move |ingest| -> Result<_> {
                let row =
                    ch_db::get_message_by_id(ingest.db().conn(), row)?.ok_or(Failure::Missing)?;
                Ok(if row.media.is_some() {
                    vec![None]
                } else {
                    album::members(&row)
                        .unwrap_or_default()
                        .into_iter()
                        .map(|member| Some(member.id))
                        .collect()
                })
            }),
        )
        .await;
        let Some(Ok(Ok(attachments))) = attachments else {
            return;
        };
        let mut reservation = Some(reservation);
        for attachment in attachments {
            if !source.pending() || cancel.is_cancelled() {
                break;
            }
            self.automatic_attachment(
                source.clone(),
                &thread,
                attachment,
                cancel.child_token(),
                &mut reservation,
            )
            .await;
            if reservation.is_none() {
                break;
            }
        }
    }

    async fn automatic_attachment(
        &self,
        source: Arc<AutoDownloadTarget>,
        thread: &Thread,
        attachment: Option<String>,
        cancel: CancellationToken,
        reservation: &mut Option<Reservation>,
    ) {
        let candidate = {
            let checked = source.clone();
            let thread = thread.clone();
            let attachment = attachment.clone();
            let preferences = self.preferences.clone();
            while_pending(
                &source,
                &cancel,
                self.core.ingest().with_ingest(move |ingest| {
                    eligible(
                        ingest.db(),
                        &preferences,
                        &checked,
                        &thread,
                        attachment.as_deref(),
                    )
                }),
            )
            .await
        };
        let Some(Ok(Ok((target, limit)))) = candidate else {
            return;
        };
        let Some(max_bytes) = source.download_bound(attachment.as_deref(), limit) else {
            return;
        };
        if self.live(&target).is_err() {
            return;
        }

        // Automation can retain only one actual transfer. The other shared
        // permit stays available for explicit work during a quarantine.
        let Some(Ok(automatic)) = while_pending(
            &source,
            &cancel,
            self.automatic.actual.clone().acquire_owned(),
        )
        .await
        else {
            return;
        };
        let Some(Ok(download)) =
            while_pending(&source, &cancel, self.downloads.clone().acquire_owned()).await
        else {
            return;
        };
        if cancel.is_cancelled() || !source.pending() {
            return;
        }
        let permits = Arc::new((automatic, download));
        let (confirmed, result) = watch::channel(HandoffOutcome::Waiting);
        {
            let mut ledger = lock(&self.ledger);
            if ledger
                .active
                .iter()
                .filter_map(|id| ledger.entries.get(id))
                .any(|job| {
                    let snapshot = job.snapshot();
                    job.plugin == target.owner.plugin_id
                        && snapshot.kind == Kind::Download
                        && snapshot.thread.account_id == thread.account_id
                        && snapshot.thread.chat_id == thread.chat_id
                        && snapshot.message_id == source.message_id()
                        && snapshot.attachment_id == attachment
                })
            {
                return;
            }
            ledger.automatic.insert(
                source.row_key(),
                Admission::Downloading {
                    attachment: attachment.clone(),
                    handoff: Handoff {
                        source: source.clone(),
                        result,
                    },
                },
            );
        }
        let bundled = self.core.host().bundled_cache_run(&target.owner.plugin_id, &thread.account_id);
        let wire = Arc::new(OnceLock::new());
        *lock(&self.automatic.transfer) = Some(Transfer {
            plugin: target.owner.plugin_id,
            thread: thread.clone(),
            message_id: source.message_id().into(),
            wire: wire.clone(),
            cancel: cancel.clone(),
            limit: max_bytes,
        });
        let check_source = source.clone();
        let check_thread = thread.clone();
        let check_attachment = attachment.clone();
        let preferences = Arc::downgrade(&self.preferences);
        let (settlement, mut settled) = oneshot::channel();
        let response = {
            let call = self.core.download_observed_media(
                source.clone(),
                attachment.clone(),
                AutoDownloadDispatch {
                    cancel: cancel.clone(),
                    request_id: wire,
                    settlement,
                    transfer_permits: permits.clone(),
                    max_bytes,
                },
                move |db| {
                    preferences.upgrade().is_some_and(|preferences| {
                        eligible(
                            db,
                            &preferences,
                            &check_source,
                            &check_thread,
                            check_attachment.as_deref(),
                        )
                        .is_ok_and(|(_, current)| current >= limit)
                    })
                },
            );
            tokio::pin!(call);
            tokio::select! {
                response = &mut call => response,
                _ = source.revoked() => { cancel.cancel(); Err(HostError::ShuttingDown) },
                _ = tokio::time::sleep(CANCEL_AFTER) => { cancel.cancel(); Err(HostError::ShuttingDown) },
            }
        };
        lock(&self.automatic.transfer).take();
        if tokio::time::timeout(SETTLEMENT_GRACE, &mut settled)
            .await
            .is_err()
        {
            cancel.cancel();
            confirmed.send_replace(HandoffOutcome::Unknown);
            if let Some(reservation) = reservation.take() {
                self.quarantine(reservation, settled);
            }
            return;
        }
        let confirmation = self
            .cache_automatic(
                source.clone(),
                thread.clone(),
                attachment,
                cancel,
                limit,
                DownloadResponse { result: response, bundled },
            )
            .await;
        if confirmation.is_some() { self.cache_changed(); }
        let mut ledger = lock(&self.ledger);
        confirmed.send_replace(HandoffOutcome::Settled(confirmation));
        ledger
            .automatic
            .insert(source.row_key(), Admission::Pending);
        drop(permits);
    }

    fn quarantine(&self, reservation: Reservation, settled: oneshot::Receiver<()>) {
        let mut tasks = lock(&self.tasks);
        if self.closed.load(Ordering::Acquire) {
            return;
        }
        tasks.retain(|task| !task.is_finished());
        tasks.push(tokio::spawn(async move {
            let _reservation = reservation;
            // Host owns the actual transfer permits until the same drain.
            let _ = settled.await;
        }));
    }

    async fn cache_automatic(
        &self,
        source: Arc<AutoDownloadTarget>,
        thread: Thread,
        attachment: Option<String>,
        cancel: CancellationToken,
        limit: u64,
        response: DownloadResponse,
    ) -> Option<Confirmation> {
        let DownloadResponse { result, bundled } = response;
        let Ok(result) = result.and_then(|value| {
            serde_json::from_value::<MediaDownloadResult>(value).map_err(HostError::from)
        }) else {
            return None;
        };
        if cancel.is_cancelled()
            || result.attachment_id != attachment
            || (source.requires_http_size(attachment.as_deref()) && result.bytes.is_none())
            || result
                .bytes
                .is_some_and(|bytes| bytes == 0 || bytes > limit)
        {
            return None;
        }
        let Ok(binding) = self
            .core
            .accounts()
            .storage_binding_for_observation(source.storage())
            .await
        else {
            return None;
        };
        let root = self.core.host().config().cache_dir(&thread.account_id);
        let bundled_root = root.clone();
        let core = self.core.clone();
        let directory = self.directory.clone();
        let path = PathBuf::from(&result.path);
        #[cfg(test)]
        let checkpoint = lock(&self.automatic.adoption_checkpoint).clone();
        #[cfg(test)]
        let before_writer = checkpoint.clone();
        let opened = tokio::task::spawn_blocking(move || {
            let file = CacheRead::open(&core, directory, &root, &path)?;
            file.file.check_unchanged()?;
            #[cfg(test)]
            if let Some(checkpoint) = before_writer {
                checkpoint("validated");
            }
            Ok::<_, CacheFileError>((file, binding))
        })
        .await;
        let Ok(Ok((file, binding))) = opened else {
            return None;
        };
        let bytes = file.file.metadata().byte_len;
        if bytes == 0 || bytes > limit || result.bytes.is_some_and(|expected| bytes != expected) {
            return None;
        }
        let confirmation = Confirmation {
            path: result.path.clone(),
            bytes,
        };
        let account_id = thread.account_id.clone();
        let preferences = self.preferences.clone();
        let checked_source = source.clone();
        let applied = self
            .core
            .commit_observed_media(source, cancel, move |ingest, tx, current_bundled| {
                let (target, current_limit) = eligible(
                    ingest.db(),
                    &preferences,
                    &checked_source,
                    &thread,
                    attachment.as_deref(),
                )
                .ok()?;
                if binding.is_revoked()
                    || bytes > current_limit
                    || target.media.bytes.is_some_and(|expected| bytes != expected)
                    || file.file.check_unchanged().is_err()
                {
                    return None;
                }
                #[cfg(test)]
                if let Some(checkpoint) = &checkpoint {
                    checkpoint("before_index");
                }
                let provenance = bundled.as_ref().filter(|_| current_bundled)
                    .map(|run| (run, bundled_root.as_path()));
                adopt_download(ingest, tx, target, &thread, result.path.clone(), &file, provenance).ok()
            })
            .await;
        match applied {
            Ok(Some(Some(applied))) => {
                let adopted = applied.changes.iter().any(|change| matches!(
                    change, Change::MediaReady { path: Some(path), .. } if path == &confirmation.path
                ));
                if adopted {
                    self.core.bus().publish_local("media-jobs", applied);
                    Some(confirmation)
                } else {
                    None
                }
            }
            Ok(Some(None)) => {
                events::notify(&self.changes, &account_id);
                Some(confirmation)
            }
            _ => None,
        }
    }
}

async fn while_pending<T>(
    source: &AutoDownloadTarget,
    cancel: &CancellationToken,
    wait: impl Future<Output = T>,
) -> Option<T> {
    tokio::select! {
        biased;
        _ = cancel.cancelled() => None,
        _ = source.revoked() => None,
        _ = tokio::time::sleep_until(source.admission_deadline().into()) => None,
        result = wait => Some(result),
    }
}

fn eligible(
    db: &Db,
    preferences: &preferences::Service,
    source: &AutoDownloadTarget,
    thread: &Thread,
    attachment: Option<&str>,
) -> Result<(Target, u64)> {
    if !source.current_in(db.conn()) {
        return Err(Failure::Conflict);
    }
    let active = preferences
        .automatic_rules(source.accepted_at())
        .ok_or(Failure::Conflict)?;
    if active != preferences::auto_download(db.conn())? {
        return Err(Failure::Conflict);
    }
    let target = MediaJobs::target(db, thread, source.message_id(), attachment)?;
    let limit = active.limit_bytes(source.chat_kind(), &target.media.kind);
    if target.media.path.is_some() || source.download_bound(attachment, limit).is_none() {
        return Err(Failure::Conflict);
    }
    Ok((target, limit))
}
