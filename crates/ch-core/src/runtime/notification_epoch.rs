use std::sync::{Arc, Mutex, MutexGuard};
use tokio_util::sync::CancellationToken;

/// A revocable epoch for native notification actions. Revocation serializes
/// with the first nonblocking native write and the final local read commit.
#[derive(Clone, Default)]
pub struct NotificationActionEpoch {
    state: Arc<State>,
    storage: Option<Arc<State>>,
}

#[derive(Default)]
struct State {
    publication: Mutex<()>,
    revoked: CancellationToken,
}

pub(crate) struct NotificationActionGuard<'a> {
    _application: MutexGuard<'a, ()>,
    _storage: Option<MutexGuard<'a, ()>>,
}

impl NotificationActionEpoch {
    /// Retire this epoch before publishing the locked or ghost-mode state.
    pub fn revoke(&self) {
        let _publication = self.state.publication.lock().unwrap_or_else(|error| error.into_inner());
        self.state.revoked.cancel();
    }

    pub(crate) fn signal(&self) -> CancellationToken {
        self.state.revoked.child_token()
    }

    pub(crate) fn bind_storage(mut self, failed: &Self) -> Self {
        self.storage = Some(failed.state.clone());
        self
    }

    pub(crate) fn current(&self) -> bool {
        !self.state.revoked.is_cancelled()
            && self.storage.as_ref().is_none_or(|storage| !storage.revoked.is_cancelled())
    }

    pub(crate) fn enter(&self) -> Option<NotificationActionGuard<'_>> {
        let application = self.state.publication.lock().ok()?;
        let storage = self.storage.as_ref().map(|storage| storage.publication.lock()).transpose().ok()?;
        self.current().then_some(NotificationActionGuard { _application: application, _storage: storage })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn revocation_serializes_with_publication_and_rejects_all_later_writes() {
        let epoch = NotificationActionEpoch::default();
        let admitted = epoch.enter().unwrap();
        std::thread::scope(|scope| {
            let (started, ready) = std::sync::mpsc::channel();
            let (settled, done) = std::sync::mpsc::channel();
            let revocation = epoch.clone();
            scope.spawn(move || {
                started.send(()).unwrap();
                revocation.revoke();
                settled.send(()).unwrap();
            });
            ready.recv().unwrap();
            assert!(done.try_recv().is_err());
            assert!(epoch.current());
            drop(admitted);
            done.recv().unwrap();
        });
        assert!(epoch.enter().is_none());
    }

    #[test]
    fn storage_failure_revokes_every_epoch_bound_to_that_core() {
        let failure = NotificationActionEpoch::default();
        let first = NotificationActionEpoch::default().bind_storage(&failure);
        let second = NotificationActionEpoch::default().bind_storage(&failure);
        assert!(first.enter().is_some());
        assert!(second.enter().is_some());
        failure.revoke();
        assert!(first.enter().is_none() && second.enter().is_none());
    }
}
