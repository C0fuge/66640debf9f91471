//! Core-owned managed-source metadata and bounded local work.
//! Entries retain observations/metadata, never stage FDs, flocks or account read guards.
//! Recovered records only deny; they cannot select a native dispatch or authorize release.

use std::sync::Arc;

use tokio_util::sync::CancellationToken;

use crate::managed_stage::{StageIdentity, StageMutations, catalog::PrivateByteCatalog};
use crate::host::HostConfig;
use crate::runtime::{AccountStorageObservation, ManagedProofWriter};

mod work;
mod owners;
mod restore;
mod startup;
mod source_negative;
pub(crate) use source_negative::retain_pending_source;
pub(crate) use startup::retain_pending_ready;
pub(crate) use work::{OwnedJobs,BlockingWork};
pub(crate) use owners::{OwnerBarriers,OwnerClose, Reservation,SourceInput,NativeRetirement};

#[derive(Debug)]
pub(crate) enum Error { Closed, Busy, Conflict, Task }

pub(crate) struct ManagedSources {
    core_nonce:Option<String>,
    catalog: Arc<PrivateByteCatalog>,
    proofs: ManagedProofWriter,
    owners: OwnerBarriers,
    admissions: Arc<OwnedJobs>,
    lookups: Arc<OwnedJobs>,
    owner_jobs: Arc<OwnedJobs>,
    directory_jobs: Arc<OwnedJobs>,
    copy_jobs:Arc<OwnedJobs>,
    closed: CancellationToken,
}

impl ManagedSources {
    pub(crate) fn new(proofs: ManagedProofWriter, catalog:Arc<PrivateByteCatalog>) -> Arc<Self> {
        Arc::new(Self { core_nonce:crate::host::managed_nonce(),owners: OwnerBarriers::new(catalog.clone()),catalog, proofs,
            admissions: OwnedJobs::new(), lookups: OwnedJobs::new(), owner_jobs:OwnedJobs::new(),
            directory_jobs:OwnedJobs::new(),copy_jobs:OwnedJobs::new(),closed: CancellationToken::new() })
    }
    pub(crate) async fn initialize_catalog(self:&Arc<Self>) {
        let owned=self.clone();
        // Actual scan worker owns Sources and its slot, not a cancellable waiter.
        // Only descriptive metadata returns; scan failure leaves Unknown and does
        // not change ordinary startup or the durable managed-record startup gate.
        if !matches!(self.lookups.run(move||owned.catalog.refresh()).await,Ok(Ok(_))) {
            tracing::warn!("initial private-byte catalog remains unknown");
        }
    }
    // Before Host construction/discovery/autostart. The actual bounded metadata
    // worker installs only negative namespace barriers, never fresh storage Gates.
    pub(crate) async fn restore_negative(&self,ingest:Arc<std::sync::Mutex<crate::ingest::Ingest>>,
        config:&HostConfig,directory:Option<Arc<crate::runtime::DataDirectoryLock>>) -> Result<(),crate::runtime::RuntimeError> {
        let config=config.clone();let barriers=self.owners.clone();
        self.lookups.run(move|| {
            let _directory=directory;
            let recovered={
                let ingest=ingest.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                restore::load(ingest.db().conn(),&config)?
            };
            barriers.restore(recovered).map_err(|_|crate::runtime::RuntimeError::ManagedLifetimeRecoveryUnavailable)
        }).await.map_err(|_|crate::runtime::RuntimeError::ManagedLifetimeRecoveryUnavailable)?
    }
    pub(crate) fn start_retirement(self:&Arc<Self>,publisher:crate::managed_stage::StagePublisher,
        bus:crate::runtime::ChangeBus)->tokio::task::JoinHandle<()> {
        let weak=Arc::downgrade(self);let stopped=self.closed.clone();let jobs_stopped=self.copy_jobs.stopped();
        tokio::spawn(async move {
            let mut after=0i64;
            loop {
                tokio::select! {biased;_=stopped.cancelled()=>break,_=jobs_stopped.cancelled()=>break,
                    _=tokio::time::sleep(std::time::Duration::from_millis(250))=>{}}
                let original={
                    let Some(sources)=weak.upgrade() else {break;};
                    if sources.catalog.retirement_unavailable() {continue;}
                    let revision=if sources.owners.deferred_retirement() {
                        let readers=match sources.catalog.mutations().read_scope() {Ok(readers)=>readers,Err(_)=>continue};
                        // Return the actual accounting owner with the metadata
                        // until known FULL result delivery; lost waiters cannot
                        // drop it before the real transaction completes.
                        match sources.proofs.with_transaction(move|scope|->std::result::Result<_,ch_db::Error> {
                            let clock=scope.transaction().query_row("SELECT revision FROM managed_ref_clock WHERE singleton=1",[],|r|r.get::<_,i64>(0));
                            // A failed SELECT must keep the actual owner until
                            // transaction completion too, not drop it at `?`.
                            Ok((clock,readers))
                        }).await {
                            Ok(Ok((clock,readers)))=>{drop(readers);match clock {Ok(clock)=>Some(clock),Err(_)=>continue}},
                            _=>continue,
                        }
                    } else {None};
                    match sources.owners.take_retirement(after,revision) {Ok(Some(original))=>original,Ok(None)=>continue,Err(_)=>continue}
                };
                after=original.id();publisher.retire_source(original,bus.clone()).await;
            }
        })
    }
    pub(crate) fn owner_barriers(&self) -> OwnerBarriers { self.owners.clone() }
    pub(crate) fn owner_jobs(&self) -> Arc<OwnedJobs> { self.owner_jobs.clone() }
    pub(crate) fn copy_jobs(&self)->Arc<OwnedJobs> {self.copy_jobs.clone()}
    pub(crate) fn directory_jobs(&self) -> Arc<OwnedJobs> { self.directory_jobs.clone() }
    pub(crate) fn stage_mutations(&self) -> StageMutations { self.catalog.mutations() }
    pub(crate) fn bind_directory(&self,actual:&Arc<crate::runtime::DataDirectoryLock>)->crate::managed_stage::Result<()> {
        self.catalog.bind_directory(actual)
    }
    #[cfg(test)]
    pub(crate) fn catalog(&self) -> Arc<PrivateByteCatalog> { self.catalog.clone() }

    pub(crate) fn proofs(&self) -> &ManagedProofWriter { &self.proofs }
    pub(crate) fn core_nonce(&self) -> Option<&str> {self.core_nonce.as_deref()}
    pub(crate) fn stopped(&self) -> CancellationToken { self.closed.clone() }
    pub(crate) fn lookups(&self) -> Arc<OwnedJobs> { Arc::clone(&self.lookups) }

    // The actual blocking closure owns the slot through FS preparation, the FULL
    // transaction await, publication and local bookkeeping, including caller loss.
    pub(crate) async fn run<R, F>(self: &Arc<Self>, work: F) -> Result<R, Error>
    where R: Send + 'static, F: FnOnce() -> R + Send + 'static {
        self.admissions.run(work).await
    }

    pub(crate) fn reserve(self: &Arc<Self>, owner: AccountStorageObservation, stage: String)
        -> Result<Reservation, Error>
    {
        if self.closed.is_cancelled() { return Err(Error::Closed); }
        self.owners.reserve(owner, stage)
    }

    pub(crate) fn close(&self) {
        self.owners.stop();
        self.owner_jobs.close();
        self.directory_jobs.close();
        self.copy_jobs.close();
        self.catalog.close();
        self.closed.cancel();
        self.admissions.close();
    }

    pub(crate) async fn drain(&self) -> Result<(), Error> {
        self.close();
        let copies=self.copy_jobs.drain().await;
        let directories=self.directory_jobs.drain().await;
        let owners=self.owner_jobs.drain().await;
        let admissions = self.admissions.drain().await;
        let lookups = self.lookups.drain().await;
        copies.and(directories).and(owners).and(admissions).and(lookups)
    }

    #[cfg(test)]
    pub(crate) fn census(&self) -> (usize, usize, usize) { self.owners.census() }
    #[cfg(test)]
    pub(crate) fn stop_fresh_admission(&self) { self.admissions.close(); }
}
