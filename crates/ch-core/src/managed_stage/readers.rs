//! Negative descriptor accounting only. No path/read/closure/cleanup authority.
use super::{Error,Result};
use std::{path::{Path,PathBuf},sync::{Arc,Mutex,Weak,atomic::{AtomicU64,Ordering}}};
use crate::runtime::DataDirectoryLock;
use tokio::sync::{OwnedRwLockReadGuard,RwLock};
use tokio_util::sync::CancellationToken;

/// Bookkeeping for actual already-authorized private filesystem work. The
/// enclosing worker/proof must retain this until all its actual descriptors close.
/// This token cannot designate/open a path or certify any historical reader.
pub struct StageReadScope {
    _guard:ReadGuard,
    // Real bound kernel ownership, not a reusable file/read/cleanup permit.
    _directory:Option<Arc<DataDirectoryLock>>,
}
enum ReadGuard {
    Shared {_guard:CountedRead},
    Excluded {_guard:Arc<StageExclusion>},
}
// A genuine historical quiescence event, not a Source/FD/IO grant. Its sole
// constructor is CountedRead::drop after dropping the actual read guard and
// acquiring the real empty-reader write guard while kernel ownership is alive.
struct QuiescentEpoch {through:u64}
struct Epochs {issued:AtomicU64,latest:Mutex<Option<Arc<QuiescentEpoch>>>,admission:Mutex<()>,
    #[cfg(test)]
    quiescent_observer:Mutex<Option<std::sync::mpsc::Sender<()>>>}
struct CountedRead {guard:Option<OwnedRwLockReadGuard<()>>,gate:Arc<RwLock<()>>,
    epochs:Arc<Epochs>,directory:Option<(Weak<DataDirectoryLock>,PathBuf)>,closed:CancellationToken,issued:u64}
impl Drop for CountedRead {
    fn drop(&mut self) {
        drop(self.guard.take());
        if self.closed.is_cancelled() {return;}
        let Some((directory,root))=&self.directory else {return;};
        let Some(directory)=directory.upgrade() else {return;};
        // Serialize only reader entry with this short bookkeeping exclusion.
        // Its genuine empty-reader check must not look like live retirement to
        // a concurrently starting retained verifier and burn its one dispatch.
        let _admission=self.epochs.admission.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let Ok(_quiescent)=self.gate.clone().try_write_owned() else {return;};
        if directory.check_for(root).is_err() || self.closed.is_cancelled() {return;}
        // Observe the actual Drop's exclusion without probing or occupying its gate.
        #[cfg(test)]
        if let Some(observer)=self.epochs.quiescent_observer.lock().unwrap().take() {observer.send(()).unwrap();}
        let through=self.epochs.issued.load(Ordering::Acquire);
        *self.epochs.latest.lock().unwrap_or_else(std::sync::PoisonError::into_inner)=Some(Arc::new(QuiescentEpoch {through}));
    }
}
// Metadata only, containing neither a descriptor nor a strong directory owner.
// A later actual phase-owned FD-close fact must still be joined with its event.
pub(in crate::managed_stage) struct ReadCohort {epochs:Arc<Epochs>,issued:u64}
pub(in crate::managed_stage) struct ClosedReadCohort {_event:Arc<QuiescentEpoch>}
impl StageReadScope {
    pub(in crate::managed_stage) fn cohort(&self)->Option<ReadCohort> {
        match &self._guard {
            ReadGuard::Shared {_guard:guard} if guard.directory.is_some()=>Some(ReadCohort {epochs:guard.epochs.clone(),issued:guard.issued}),
            _=>None,
        }
    }
}
impl ReadCohort {
    pub(in crate::managed_stage) fn closed(&self)->Option<ClosedReadCohort> {
        self.epochs.latest.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_ref()
            .filter(|event|event.through>=self.issued).map(|event|ClosedReadCohort {_event:event.clone()})
    }
}

pub(crate) struct StageExclusion {
    _guard:tokio::sync::OwnedRwLockWriteGuard<()>,
    issuer:Arc<()>,directory:Arc<DataDirectoryLock>,root:PathBuf,closed:CancellationToken,
}
impl StageExclusion {
    pub(super) fn read_scope(self:&Arc<Self>,issuer:&Arc<()>)->Result<StageReadScope> {
        if self.closed.is_cancelled() {return Err(Error::Cancelled);}
        if !Arc::ptr_eq(&self.issuer,issuer) {return Err(Error::TargetChanged);}
        self.directory.check_for(&self.root).map_err(|_|Error::TargetChanged)?;
        Ok(StageReadScope {_guard:ReadGuard::Excluded {_guard:self.clone()},_directory:Some(self.directory.clone())})
    }
}
struct Directory { lock:Weak<DataDirectoryLock>,root:PathBuf }
pub(super) struct ReaderSet {
    gate:Arc<RwLock<()>>,closed:CancellationToken,directory:Mutex<Option<Directory>>,epochs:Arc<Epochs>,
}
impl ReaderSet {
    pub(super) fn new()->Self {Self {gate:Arc::new(RwLock::new(())),closed:CancellationToken::new(),directory:Mutex::new(None),epochs:Arc::new(Epochs {issued:AtomicU64::new(0),latest:Mutex::new(None),admission:Mutex::new(()),
        #[cfg(test)]
        quiescent_observer:Mutex::new(None)})}}
    pub(super) fn enter(&self)->Result<StageReadScope> {
        if self.closed.is_cancelled() {return Err(Error::Cancelled);}
        let guard={
            let _admission=self.epochs.admission.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            // Actual StageExclusion still refuses immediately. No permission or
            // retry escapes: only the real read guard survives this section.
            self.gate.clone().try_read_owned().map_err(|_|Error::Busy)?
        };
        if self.closed.is_cancelled() {return Err(Error::Cancelled);}
        let (directory,root)={
            let bound=self.directory.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            match bound.as_ref() {
                None=>(None,None), // Existing unbound embedding; no retirement authority.
                Some(bound)=>{
                    let actual=bound.lock.upgrade().ok_or(Error::TargetChanged)?;
                    actual.check_for(&bound.root).map_err(|_|Error::TargetChanged)?;
                    (Some(actual),Some(bound.root.clone()))
                }
            }
        };
        if self.closed.is_cancelled() {return Err(Error::Cancelled);}
        let mut previous=self.epochs.issued.load(Ordering::Acquire);
        let issued=loop {
            let Some(next)=previous.checked_add(1) else {self.closed.cancel();return Err(Error::Integrity);};
            match self.epochs.issued.compare_exchange_weak(previous,next,Ordering::AcqRel,Ordering::Acquire) {
                Ok(_)=>break next,Err(current)=>previous=current,
            }
        };
        let bound=directory.as_ref().zip(root).map(|(actual,root)|(Arc::downgrade(actual),root));
        Ok(StageReadScope {_guard:ReadGuard::Shared {_guard:CountedRead {guard:Some(guard),gate:self.gate.clone(),
            epochs:self.epochs.clone(),directory:bound,closed:self.closed.clone(),issued}},_directory:directory})
    }
    pub(super) fn bind_directory(&self,actual:&Arc<DataDirectoryLock>,root:&Path,issuer:&Arc<()>)->Result<()> {
        if self.closed.is_cancelled() {return Err(Error::Cancelled);}
        // Association requires actual reader quiescence. This guard never
        // escapes as a production physical-exclusion/closure certificate.
        let _exclusive=self.gate.clone().try_write_owned().map_err(|_|Error::Busy)?;
        let mut bound=self.directory.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(previous)=bound.as_ref() {
            let original=previous.lock.upgrade().ok_or(Error::TargetChanged)?;
            if !Arc::ptr_eq(&original,actual) || previous.root!=root {return Err(Error::TargetChanged);}
        }
        actual.bind_for(root,issuer).map_err(|_|Error::TargetChanged)?;
        if self.closed.is_cancelled() {return Err(Error::Cancelled);}
        if bound.is_none() {*bound=Some(Directory {lock:Arc::downgrade(actual),root:root.to_owned()});}
        Ok(())
    }
    // Scheduling veto only. A false result cannot authorize IO; the actual
    // counted worker must independently acquire/retain exclude_bound.
    pub(super) fn retirement_unavailable(&self)->bool {
        if self.closed.is_cancelled() {return true;}
        let bound=self.directory.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        bound.as_ref().is_none_or(|b|b.lock.upgrade().is_none_or(|actual|actual.check_for(&b.root).is_err()))
    }
    pub(super) fn close(&self) {self.closed.cancel();}

    pub(super) fn exclude_bound(&self,issuer:&Arc<()>)->Result<Arc<StageExclusion>> {
        if self.closed.is_cancelled() {return Err(Error::Cancelled);}
        let guard=self.gate.clone().try_write_owned().map_err(|_|Error::Busy)?;
        let bound=self.directory.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let bound=bound.as_ref().ok_or(Error::TargetChanged)?;
        let directory=bound.lock.upgrade().ok_or(Error::TargetChanged)?;
        directory.check_for(&bound.root).map_err(|_|Error::TargetChanged)?;
        if self.closed.is_cancelled() {return Err(Error::Cancelled);}
        Ok(Arc::new(StageExclusion {_guard:guard,issuer:issuer.clone(),directory,root:bound.root.clone(),closed:self.closed.clone()}))
    }

    // Test-only exclusion from the same actual gate as production descriptors.
    // No runtime retirement factory is enabled by this accounting foundation.
    #[cfg(test)]
    pub(super) fn exclude(&self)->Result<tokio::sync::OwnedRwLockWriteGuard<()>> {
        self.gate.clone().try_write_owned().map_err(|_|Error::Busy)
    }
}

#[cfg(test)]
mod tests;
