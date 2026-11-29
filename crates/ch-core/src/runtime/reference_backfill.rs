//! Initial bounded metadata extraction. Never filesystem or cleanup authority.
use super::IngestSink;
use std::sync::Arc;
use tokio::{sync::Mutex,task::JoinHandle};
use tokio_util::sync::CancellationToken;

#[cfg(test)]
type Checkpoint=Arc<dyn Fn(&ch_db::Result<ch_db::ManagedBackfill>)+Send+Sync>;

pub(super) struct ReferenceBackfill {
    stopped:CancellationToken,
    task:Mutex<Option<JoinHandle<()>>>,
    #[cfg(test)] checkpoint:Arc<std::sync::Mutex<Option<Checkpoint>>>,
}
impl ReferenceBackfill {
    pub(super) fn start(sink:Arc<IngestSink>)->Self {
        let stopped=CancellationToken::new();
        #[cfg(test)]
        let checkpoint:Arc<std::sync::Mutex<Option<Checkpoint>>>=Default::default();
        let close=stopped.clone();
        #[cfg(test)]
        let observed=checkpoint.clone();
        let task=tokio::spawn(async move {
            loop {
                if close.is_cancelled() {break;}
                let worker_stop=close.clone();
                #[cfg(test)]
                let checkpoint=observed.clone();
                // The actual owned sink job, shared reference queue and ingest
                // mutex are the ordinary metadata path. No generic closed path.
                let result=sink.with_ingest(move|ingest|->ch_db::Result<Option<ch_db::ManagedBackfill>> {
                    if worker_stop.is_cancelled() {return Ok(None);}
                    let step=ch_db::backfill_managed_references(ingest.db().conn());
                    #[cfg(test)]
                    {
                        let callback=checkpoint.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
                        if let Some(callback)=callback {callback(&step);}
                    }
                    step.map(Some)
                }).await;
                if close.is_cancelled() {break;}
                match result {
                    Ok(Ok(Some(step)))=>{
                        // These are actual DB metadata conditions, not a stored
                        // service completion/FS/reader-release certificate.
                        if step.coverage.complete && !step.coverage.dirty {break;}
                        if step.rows==0 {
                            tracing::warn!("initial reference backfill made no progress; coverage remains conservative");
                            break;
                        }
                    }
                    Ok(Ok(None))=>break,
                    _=>{
                        tracing::warn!("initial reference backfill unavailable; coverage remains conservative");
                        break;
                    }
                }
                // One bounded page at a time. Do not monopolize startup/runtime
                // scheduling or install an endless retry/poll loop on bad data.
                tokio::task::yield_now().await;
            }
        });
        Self {stopped,task:Mutex::new(Some(task)),#[cfg(test)] checkpoint}
    }
    pub(super) fn stop(&self) {self.stopped.cancel();}
    pub(super) async fn drain(&self) {
        let mut task=self.task.lock().await;
        if let Some(actual)=task.as_mut()
            && actual.await.is_err() {
                tracing::warn!("initial reference backfill task failed; coverage remains conservative");
            }
        // The real handle stays here while awaited, including loss of a waiter.
        // Taking it before await would detach the very worker shutdown owes.
        *task=None;
    }
    #[cfg(test)]
    pub(super) fn checkpoint(&self,callback:Checkpoint) {
        *self.checkpoint.lock().unwrap_or_else(std::sync::PoisonError::into_inner)=Some(callback);
    }
}
impl Drop for ReferenceBackfill {
    fn drop(&mut self) {self.stop();}
}
