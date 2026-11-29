//! Actual negative failure lifecycle. A stopped helper is never a Source closure proof.
use super::{ChangeBus,CoreChange,DataDirectoryLock,IngestSink,ManagedProofWriter};
use crate::{host::HostHandle,managed_sources::ManagedSources};
use std::sync::Arc;
use tokio::{sync::Mutex,task::JoinHandle};
use tokio_util::sync::CancellationToken;

pub(super) struct StorageFailureWatch {stop:CancellationToken,task:Mutex<Option<JoinHandle<()>>>}
impl StorageFailureWatch {
    pub(super) fn start(proofs:ManagedProofWriter,sink:Arc<IngestSink>,sources:Arc<ManagedSources>,
        host:HostHandle,bus:ChangeBus,directory:Option<&Arc<DataDirectoryLock>>)->Self {
        let failure=proofs.failure_signal();let stop=CancellationToken::new();let stopped=stop.clone();
        // Idle monitoring must not keep a normally closed Core's kernel lock.
        // On actual fault, upgrade while the actual App/Core/worker still owns
        // it and retain through this real Host shutdown. No drain is inferred.
        let directory=directory.map(Arc::downgrade);
        let task=tokio::spawn(async move {
            tokio::select! {biased;_=stopped.cancelled()=>return,_=failure.cancelled()=>{}}
            let _directory=directory.and_then(|directory|directory.upgrade());
            sink.close_work();sources.close();proofs.close();
            bus.publish(CoreChange::StorageUnavailable);
            // Actual writer/FD worker never waits for this watcher. Its real
            // queue releases on worker completion before any service drain.
            host.shutdown().await;
        });
        Self {stop,task:Mutex::new(Some(task))}
    }
    pub(super) fn stop(&self) {self.stop.cancel();}
    pub(super) async fn finish(&self) {
        self.stop();let mut task=self.task.lock().await;
        if let Some(actual)=task.as_mut() && actual.await.is_err() {tracing::warn!("storage failure watcher failed");}
        *task=None;
    }
}
impl Drop for StorageFailureWatch {fn drop(&mut self) {self.stop();}}
