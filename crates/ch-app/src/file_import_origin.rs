use std::sync::{Arc, Mutex, PoisonError};
use tokio_util::sync::CancellationToken;

/// One trusted authenticated transport or native renderer lifetime.
/// This type never appears in request or event JSON.
#[doc(hidden)]
#[derive(Clone, Default)]
pub struct FileImportOrigin(Arc<Origin>);

#[derive(Default)]
struct Origin {
    settlement: Mutex<()>,
    disconnected: CancellationToken,
}

impl FileImportOrigin {
    pub(crate) fn liveness(&self) -> CancellationToken {
        self.0.disconnected.child_token()
    }

    pub fn close(&self) {
        let _settlement = self
            .0
            .settlement
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        self.0.disconnected.cancel();
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn same(&self, original: &Self) -> bool {
        Arc::ptr_eq(&self.0, &original.0)
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn is_closed(&self) -> bool {
        self.0.disconnected.is_cancelled()
    }

    #[cfg(target_os = "linux")]
    pub(crate) async fn closed(&self) {
        self.0.disconnected.cancelled().await;
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn settle<T>(&self, publish: impl FnOnce() -> T) -> Option<T> {
        let _settlement = self
            .0
            .settlement
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        (!self.is_closed()).then(publish)
    }
}
