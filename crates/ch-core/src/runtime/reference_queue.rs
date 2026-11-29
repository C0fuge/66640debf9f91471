//! Negative metadata scheduling only. No path, reader-closure or cleanup grant.
use std::sync::Arc;
use tokio::sync::{RwLock,RwLockReadGuard};

#[cfg(target_os="linux")]
pub(crate) struct ExclusiveReferences {
    gate:Arc<RwLock<()>>,
    _guard:tokio::sync::OwnedRwLockWriteGuard<()>,
}
#[cfg(target_os="linux")]
impl ExclusiveReferences {
    pub(crate) fn belongs_to(&self,queue:&ReferenceQueue)->bool {Arc::ptr_eq(&self.gate,&queue.gate)}
}

#[derive(Clone)]
pub(crate) struct ReferenceQueue {
    gate:Arc<RwLock<()>>,
    #[cfg(test)] waiting:Arc<std::sync::atomic::AtomicUsize>,
}
impl ReferenceQueue {
    pub(crate) fn new()->Self {
        Self {gate:Arc::new(RwLock::new(())),#[cfg(test)] waiting:Arc::new(std::sync::atomic::AtomicUsize::new(0))}
    }

    // Actual already-owned blocking workers call this BEFORE the ingest mutex.
    // Caller loss therefore cannot discard a queued native/durable metadata job.
    pub(crate) fn read(&self)->RwLockReadGuard<'_,()> {
        if let Ok(guard)=self.gate.try_read() {return guard;}
        #[cfg(test)]
        let _waiting=Waiting::new(&self.waiting);
        self.gate.blocking_read()
    }

    // Called only by the FULL writer's actual owned blocking reservation, after
    // reserving its DB slot. No SQLite mutex/transaction is held while waiting.
    #[cfg(target_os="linux")]
    pub(super) fn write_blocking(&self,stopped:&tokio_util::sync::CancellationToken)->Option<ExclusiveReferences> {
        let guard=tokio::runtime::Handle::current().block_on(async {
            tokio::select! {
                biased;
                _=stopped.cancelled()=>None,
                guard=self.gate.clone().write_owned()=>Some(guard),
            }
        })?;
        Some(ExclusiveReferences {gate:self.gate.clone(),_guard:guard})
    }

    // Test-only direct scheduling hold; never a filesystem/closure permission.
    #[cfg(all(test,target_os="linux"))]
    pub(crate) async fn exclusive_for_test(&self)->tokio::sync::OwnedRwLockWriteGuard<()> {
        self.gate.clone().write_owned().await
    }
    #[cfg(all(test,target_os="linux"))]
    pub(crate) fn waiting_for_test(&self)->usize {self.waiting.load(std::sync::atomic::Ordering::Relaxed)}
}

#[cfg(test)]
struct Waiting<'a>(&'a std::sync::atomic::AtomicUsize);
#[cfg(test)]
impl<'a> Waiting<'a> {
    fn new(counter:&'a std::sync::atomic::AtomicUsize)->Self {
        counter.fetch_add(1,std::sync::atomic::Ordering::Relaxed);Self(counter)
    }
}
#[cfg(test)]
impl Drop for Waiting<'_> {
    fn drop(&mut self) {self.0.fetch_sub(1,std::sync::atomic::Ordering::Relaxed);}
}
