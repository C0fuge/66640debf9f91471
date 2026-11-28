use super::*;
use ch_core::host::MemorySecretStore;
use std::{path::Path, sync::{Mutex, Weak, mpsc}, time::Duration};
use tokio::sync::{Notify, Semaphore};

pub(crate) struct Probe {
    phase: &'static str,
    entered: Notify,
    release: Semaphore,
    pub(super) core: Mutex<Weak<Core>>,
    pub(super) stop: Mutex<Option<tokio_util::sync::CancellationToken>>,
}
impl Probe {
    fn new(phase: &'static str) -> Arc<Self> {
        Arc::new(Self { phase, entered: Notify::new(), release: Semaphore::new(0), core: Mutex::default(), stop: Mutex::default() })
    }
    pub(super) async fn wait(&self, phase: &str) {
        if self.phase == phase {
            self.entered.notify_one();
            self.release.acquire().await.unwrap().forget();
        }
    }
    async fn reached(&self) {
        tokio::time::timeout(Duration::from_secs(15), self.entered.notified()).await.unwrap();
    }
}
fn config(root: &Path) -> CoreConfig {
    CoreConfig::new(root, Arc::new(MemorySecretStore::new()))
}
async fn until(mut check: impl FnMut() -> bool) {
    tokio::time::timeout(Duration::from_secs(15), async {
        while !check() { tokio::time::sleep(Duration::from_millis(10)).await; }
    }).await.unwrap();
}

#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn lost_startup_request_keeps_real_lock_and_root_until_actual_worker_drains() {
    for phase in ["locked", "core", "ready"] {
        let demo = tempfile::tempdir().unwrap();
        let root = demo.path().to_path_buf();
        let probe = Probe::new(phase);
        let request = {
            let p = probe.clone(); let c = config(&root);
            tokio::spawn(async move { open(c, Some(demo), None, Some(p)).await })
        };
        probe.reached().await;
        let core = probe.core.lock().unwrap().upgrade();
        // Hold a real accepted owned worker, not a fabricated closed/FS result.
        let work = if let Some(core) = &core {
            let (entered, reached) = oneshot::channel();
            let (release, wait) = mpsc::channel();
            let c = core.clone();
            let task = tokio::spawn(async move {
                c.ingest().with_ingest(move |ingest| {
                    let _ = entered.send(());
                    wait.recv_timeout(Duration::from_secs(15)).unwrap();
                    ingest.db().conn().query_row("SELECT count(*) FROM account", [], |r| r.get::<_, i64>(0)).unwrap()
                }).await.unwrap()
            });
            tokio::time::timeout(Duration::from_secs(15), reached).await.unwrap().unwrap();
            Some((release, task))
        } else { None };
        request.abort();
        assert!(matches!(request.await, Err(error) if error.is_cancelled()));
        assert!(root.is_dir());
        assert!(DataDirectoryLock::acquire(&root).is_err(), "{phase}");
        probe.release.add_permits(1);
        if let Some(core) = &core {
            if phase == "core" {
                // Abandonment is noticed only after the real Core open settled.
                // Partial startup drains it without building/starting an App.
                tokio::time::timeout(Duration::from_secs(15), async {
                    while core.ingest().with_metadata(|| ()).await.is_ok() { tokio::task::yield_now().await; }
                }).await.unwrap();
                assert!(probe.stop.lock().unwrap().is_none());
            } else {
                // A completed App closes admission before its Outbox/Core drain.
                until(|| probe.stop.lock().unwrap().as_ref().is_some_and(|stop| stop.is_cancelled())).await;
            }
            assert!(root.is_dir(), "shutdown still owes the actual ingest worker");
            assert!(DataDirectoryLock::acquire(&root).is_err(), "{phase}: lock released before drain");
        }
        if let Some((release, task)) = work {
            release.send(()).unwrap();
            assert_eq!(task.await.unwrap(), 0);
        }
        drop(core);
        until(|| !root.exists()).await;
        until(|| probe.core.lock().unwrap().upgrade().is_none()).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_post_core_initialization_failure_drains_before_releasing_the_lock() {
    for failure in ["database", "account"] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().to_path_buf();
        let probe = Probe::new("core");
        let request = {
            let p = probe.clone(); let c = config(&root);
            let account = (failure == "account").then(|| NewAccount::new("missing-startup-fixture"));
            tokio::spawn(async move { open(c, None, account, Some(p)).await })
        };
        probe.reached().await;
        if failure == "database" {
            // Existing Core connections keep the original real DB. The next
            // real open fails because its configured DB name is now a directory.
            std::fs::rename(root.join("hub.db"), root.join("held.db")).unwrap();
            std::fs::create_dir(root.join("hub.db")).unwrap();
        }
        probe.release.add_permits(1);
        assert!(request.await.unwrap().is_err(), "{failure}");
        until(|| probe.core.lock().unwrap().upgrade().is_none()).await;
        let next = DataDirectoryLock::acquire(&root).unwrap();
        assert!(root.is_dir());
        drop(next);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn delivered_app_keeps_existing_explicit_shutdown_and_directory_ownership() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().to_path_buf();
    let app = App::open(config(&root), Some(temp)).await.unwrap();
    assert!(DataDirectoryLock::acquire(&root).is_err());
    assert!(!app.shutdown_signal().is_cancelled());
    app.shutdown().await;
    assert!(app.shutdown_signal().is_cancelled());
    assert!(root.is_dir());
    assert!(DataDirectoryLock::acquire(&root).is_err());
    drop(app);
    assert!(!root.exists());
}

#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn successful_send_without_receive_keeps_owned_shutdown_on_channel_drop() {
    let demo = tempfile::tempdir().unwrap();
    let root = demo.path().to_path_buf();
    let probe = Probe::new("buffered");
    let request = begin(config(&root), Some(demo), None, Some(probe.clone()));
    probe.reached().await; // Actual send succeeded, but receiver was not polled.
    let core = probe.core.lock().unwrap().upgrade().unwrap();
    let (entered, reached) = oneshot::channel();
    let (release, wait) = mpsc::channel();
    let c = core.clone();
    let work = tokio::spawn(async move {
        c.ingest().with_ingest(move |ingest| {
            let _ = entered.send(());
            wait.recv_timeout(Duration::from_secs(15)).unwrap();
            ingest.db().conn().query_row("SELECT count(*) FROM account", [], |r| r.get::<_, i64>(0)).unwrap()
        }).await.unwrap()
    });
    tokio::time::timeout(Duration::from_secs(15), reached).await.unwrap().unwrap();
    assert!(DataDirectoryLock::acquire(&root).is_err());
    drop(request); // The real owner was buffered in the channel.
    let stop = probe.stop.lock().unwrap().clone().unwrap();
    until(|| stop.is_cancelled()).await;
    assert!(root.is_dir());
    assert!(DataDirectoryLock::acquire(&root).is_err(), "the real ingest worker still runs");
    probe.release.add_permits(1);
    release.send(()).unwrap();
    assert_eq!(work.await.unwrap(), 0);
    drop(core);
    until(|| !root.exists()).await;
    until(|| probe.core.lock().unwrap().upgrade().is_none()).await;
}
