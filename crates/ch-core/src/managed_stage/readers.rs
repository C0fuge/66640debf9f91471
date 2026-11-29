//! Negative descriptor accounting only. No path/read/closure/cleanup authority.
use super::{Error,Result};
use std::{path::{Path,PathBuf},sync::{Arc,Mutex,Weak}};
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
    Shared {_guard:OwnedRwLockReadGuard<()>},
    Excluded {_guard:Arc<StageExclusion>},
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
    gate:Arc<RwLock<()>>,closed:CancellationToken,directory:Mutex<Option<Directory>>,
}
impl ReaderSet {
    pub(super) fn new()->Self {Self {gate:Arc::new(RwLock::new(())),closed:CancellationToken::new(),directory:Mutex::new(None)}}
    pub(super) fn enter(&self)->Result<StageReadScope> {
        if self.closed.is_cancelled() {return Err(Error::Cancelled);}
        let guard=self.gate.clone().try_read_owned().map_err(|_|Error::Busy)?;
        if self.closed.is_cancelled() {return Err(Error::Cancelled);}
        let directory={
            let bound=self.directory.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            match bound.as_ref() {
                None=>None, // Existing unbound embedding; no retirement authority.
                Some(bound)=>{
                    let actual=bound.lock.upgrade().ok_or(Error::TargetChanged)?;
                    actual.check_for(&bound.root).map_err(|_|Error::TargetChanged)?;
                    Some(actual)
                }
            }
        };
        if self.closed.is_cancelled() {return Err(Error::Cancelled);}
        Ok(StageReadScope {_guard:ReadGuard::Shared {_guard:guard},_directory:directory})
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
