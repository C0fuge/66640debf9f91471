//! Setup-only native file selection; no paths or dialog options enter the renderer.
use crate::{SaveDialogCallback, events::Invalidation, wire::Failure};
use tokio::sync::broadcast;

/// Shares one native provider reservation with the existing SaveDialog.
pub trait OpenFileDialog: Send + Sync {
    fn choose_open(&self, callback: SaveDialogCallback);
}

/// Select one native directory without accepting renderer paths or options.
pub trait FolderDialog: Send + Sync {
    fn choose_folder(&self, callback: SaveDialogCallback);
}

/// Let lock and storage invalidation veto an in-flight local chooser result.
pub(crate) async fn chooser_veto(changes: &mut broadcast::Receiver<Invalidation>) -> Failure {
    loop {
        match changes.recv().await {
            Ok(Invalidation::AppLockChanged) => return Failure::Locked,
            Ok(Invalidation::StorageUnavailable) => return Failure::StorageUnavailable,
            Err(_) => return Failure::Unavailable,
            Ok(_) => {}
        }
    }
}
