//! Actual isolated Core/Host/framed-peer sources. The synthetic peer does not
//! certify Telegram logout, SQLite closure or protected unlink; Native owns those tests.
use super::*;
use crate::{
    host::{MemorySecretStore, SecretStore},
    runtime::{Core, CoreConfig, NewAccount, RuntimeError},
};
use serde_json::json;
use std::{fs, sync::atomic::AtomicUsize};
struct Fixture {
    dir: tempfile::TempDir,
    core: Arc<Core>,
    secrets: Arc<MemorySecretStore>,
}
impl Fixture {
    async fn new(mode: &str) -> Self {
        Self::keys(mode, &["api_hash", "proxy_username", "proxy_password"]).await
    }
    async fn keys(mode: &str, keys: &[&str]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let plugin = dir.path().join("plugins/fixture");
        fs::create_dir_all(&plugin).unwrap();
        fs::write(plugin.join("peer.py"), include_bytes!("sign_out_peer.py")).unwrap();
        fs::write(plugin.join("plugin.json"),json!({"id":"fixture","name":"Synthetic","version":"0.0.1","api_version":"1.16.0","entry":["python3","-I","./peer.py"],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
        let secrets = Arc::new(MemorySecretStore::new());
        for key in keys {
            secrets
                .set("fixture", "owner", key, "synthetic runtime")
                .await
                .unwrap();
        }
        secrets
            .set(
                "fixture/settings",
                "owner",
                "api_hash",
                "preserved Core credential",
            )
            .await
            .unwrap();
        let mut config = CoreConfig::new(dir.path(), secrets.clone());
        config.autostart = false;
        config.host.plugin_log_dir = None;
        config.host.shutdown_grace = Duration::from_millis(100);
        config.host.exit_grace = Duration::from_millis(100);
        config
            .host
            .env
            .insert("CH_TEST_SIGN_OUT_MODE".into(), mode.into());
        config.host.env.insert(
            "CH_TEST_SIGN_OUT_LOG".into(),
            dir.path()
                .join("events.jsonl")
                .to_string_lossy()
                .into_owned(),
        );
        let core = Arc::new(Core::open(config).await.unwrap());
        core.accounts()
            .add(NewAccount::new("fixture").id("owner").no_start())
            .await
            .unwrap();
        core.accounts().start("owner").await.unwrap();
        tokio::time::timeout(Duration::from_secs(8), async {
            loop {
                let row = core.accounts().get("owner").await.unwrap().unwrap();
                if row.me_user_id.as_deref() == Some("1") {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        let f = Self { dir, core, secrets };
        let producer = f
            .core
            .host()
            .source_producer("fixture", "owner")
            .await
            .unwrap();
        until(|| producer.origin().snapshot_work_idle()).await;
        f
    }
    async fn origin(&self) -> SignOutOrigin {
        self.core
            .host()
            .capture_account_sign_out_origin(
                self.core
                    .accounts()
                    .storage_observation_for("owner")
                    .await
                    .unwrap(),
            )
            .await
            .unwrap()
    }
    async fn idle(&self, origin: &SignOutOrigin) {
        until(|| {
            !origin.storage().original_work_in_use()
                && origin.producer.origin().snapshot_work_idle()
                && origin
                    .connection
                    .upgrade()
                    .and_then(|conn| conn.registry.upgrade())
                    .is_some_and(|registry| {
                        registry.sign_out_lanes.idle_for_test("fixture", "owner")
                    })
        })
        .await;
    }
    async fn read(&self, origin: &SignOutOrigin, actual: SignOutWorkOwner) -> SignOutRead {
        self.core
            .host()
            .read_original_account_sign_out(origin, CancellationToken::new(), actual, deadline())
            .await
            .unwrap()
    }
    async fn update(&self) -> SignOutUpdate {
        let origin = self.origin().await;
        let read = self.read(&origin, Arc::new(())).await;
        let review = read.into_review();
        self.idle(&origin).await;
        self.core
            .host()
            .review_original_account_sign_out(review)
            .unwrap()
    }
    fn trace(&self) -> Vec<Value> {
        fs::read_to_string(self.dir.path().join("events.jsonl"))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }
    fn count(&self, method: &str) -> usize {
        self.trace()
            .iter()
            .filter(|v| v["method"] == method)
            .count()
    }
    fn last_id(&self, method: &str) -> i64 {
        self.trace()
            .iter()
            .rev()
            .find(|v| v["method"] == method)
            .unwrap()["id"]
            .as_i64()
            .unwrap()
    }
    async fn control(&self, action: &str, id: i64) {
        self.core.host().call_raw("fixture","chats.get",json!({"account_id":"fixture-control","chat_id":"-42","fixture_sign_out_control":true,"action":action,"request_id":id}),None).await.unwrap();
    }
    async fn begin_final(
        &self,
        update: SignOutUpdate,
        actual: SignOutWorkOwner,
        cancel: CancellationToken,
    ) -> tokio::task::JoinHandle<Result<SignOutAck, HostError>> {
        let continuation = self
            .core
            .accounts()
            .suspend_original_sign_out(&update, actual.clone())
            .await
            .unwrap();
        let core = self.core.clone();
        tokio::spawn(async move {
            core.host()
                .sign_out_original_account(update, continuation, cancel, actual)
                .await
        })
    }
}
fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(60)
}
async fn until(mut check: impl FnMut() -> bool) {
    tokio::time::timeout(Duration::from_secs(8), async {
        while !check() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
}
struct Actual(Arc<AtomicUsize>);
impl Drop for Actual {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}
fn job() -> (SignOutWorkOwner, Arc<AtomicUsize>) {
    let drops = Arc::new(AtomicUsize::new(0));
    (Arc::new(Actual(drops.clone())), drops)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn original_durable_suspend_runtime_subset_source_auth_and_stop_are_all_required_for_ack() {
    for keys in [
        vec![],
        vec!["api_hash"],
        vec!["api_hash", "proxy_username", "proxy_password"],
    ] {
        let f = Fixture::keys("hold_stop", &keys).await;
        let update = f.update().await;
        let expected_expiry = update.expires_at();
        let (actual, drops) = job();
        let caller = f
            .begin_final(update, actual, CancellationToken::new())
            .await;
        until(|| f.count(METHODS[1]) == 1).await;
        let id = f.last_id(METHODS[1]);
        let row = f.core.accounts().get("owner").await.unwrap().unwrap();
        assert!(!row.enabled);
        assert_eq!(row.state, "connected");
        assert!(!f.core.host().account("fixture", "owner").unwrap().wanted);
        assert!(f.core.accounts().start_wanted().await.unwrap().is_empty());
        assert_eq!(f.count("account.start"), 1);
        let request = f
            .trace()
            .into_iter()
            .find(|v| v["method"] == METHODS[1])
            .unwrap();
        assert_eq!(request["params"].as_object().unwrap().len(), 2);
        assert_eq!(
            request["params"]["review"]["read_id"],
            f.last_id(METHODS[0])
        );
        f.control("complete", id).await;
        until(|| f.count("account.stop") == 1).await;
        assert!(!caller.is_finished());
        assert_eq!(drops.load(Ordering::SeqCst), 0);
        assert!(f.secrets.snapshot("fixture", "owner").is_empty());
        assert_eq!(
            f.secrets
                .snapshot("fixture/settings", "owner")
                .get("api_hash")
                .map(String::as_str),
            Some("preserved Core credential")
        );
        assert_eq!(
            f.core.accounts().get("owner").await.unwrap().unwrap().state,
            "auth_required"
        );
        assert!(matches!(
            f.core.accounts().remove("owner").await,
            Err(RuntimeError::SourceInUse)
        ));
        // A genuine external remove vetoes the original retirement. It cannot
        // delete the row/root or turn this receipt into success on later stop.
        f.control("valid", f.last_id("account.stop")).await;
        assert!(caller.await.unwrap().is_err());
        assert!(f.core.accounts().get("owner").await.unwrap().is_some());
        assert_eq!(f.count(METHODS[1]), 1);
        assert!(expected_expiry <= deadline());
        f.core.shutdown().await;
        until(|| drops.load(Ordering::SeqCst) == 1).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn successful_original_ack_retains_actual_allocation_and_stale_retain_cannot_revoke_it() {
    let f = Fixture::new("valid").await;
    let update = f.update().await;
    let conn = update.origin().connection.upgrade().unwrap();
    let (actual, drops) = job();
    let caller = f
        .begin_final(update, actual, CancellationToken::new())
        .await;
    until(|| f.count(METHODS[1]) == 1).await;
    let id = f.last_id(METHODS[1]);
    let record = conn.sign_out_jobs()[&id].clone();
    f.control("complete", id).await;
    let ack = caller.await.unwrap().unwrap();
    assert!(ack.is_current());
    assert_eq!(ack.origin().account_id(), "owner");
    assert_eq!(drops.load(Ordering::SeqCst), 0);
    record.retain();
    assert!(!record.cancel.is_cancelled());
    assert!(ack.is_current());
    assert!(conn.sign_out_jobs().is_empty());
    let row = f.core.accounts().get("owner").await.unwrap().unwrap();
    assert!(!row.enabled);
    assert_eq!(row.state, "auth_required");
    assert_eq!(
        f.core.host().account("fixture", "owner").unwrap().phase,
        AccountPhase::Stopped
    );
    drop(ack);
    drop(record);
    until(|| drops.load(Ordering::SeqCst) == 1).await;
    f.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn actual_existing_storage_binding_refuses_suspend_without_disabling_or_publishing() {
    let f = Fixture::new("valid").await;
    let update = f.update().await;
    let binding = f
        .core
        .accounts()
        .storage_binding_for("owner")
        .await
        .unwrap();
    assert!(matches!(
        f.core
            .accounts()
            .suspend_original_sign_out(&update, Arc::new(()))
            .await,
        Err(RuntimeError::SourceInUse)
    ));
    assert!(
        f.core
            .accounts()
            .get("owner")
            .await
            .unwrap()
            .unwrap()
            .enabled
    );
    assert_eq!(f.count(METHODS[1]), 0);
    drop(binding);
    drop(update);
    f.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn original_runtime_replacement_is_permanent_and_never_touches_core_namespace() {
    for namespace in ["fixture", "fixture/settings"] {
        let f = Fixture::new("valid").await;
        let update = f.update().await;
        f.secrets
            .set(namespace, "owner", "api_hash", "replacement")
            .await
            .unwrap();
        assert!(!update.is_current());
        assert!(
            f.core
                .accounts()
                .suspend_original_sign_out(&update, Arc::new(()))
                .await
                .is_err()
        );
        assert_eq!(f.count(METHODS[1]), 0);
        assert!(!f.secrets.snapshot("fixture/settings", "owner").is_empty());
        f.core.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn failed_actual_cleanup_and_fake_or_foreign_callbacks_do_not_acknowledge_or_publish_auth_required()
 {
    for action in [
        "wrong_tuple",
        "unknown_key",
        "core_key",
        "callback_duplicate",
        "callback_escaped",
        "fake_status",
        "empty",
        "wrong_ack",
        "nested_duplicate",
        "duplicate",
        "alias",
    ] {
        let f = Fixture::new("valid").await;
        let update = f.update().await;
        let (actual, drops) = job();
        let caller = f
            .begin_final(update, actual, CancellationToken::new())
            .await;
        until(|| f.count(METHODS[1]) == 1).await;
        let id = f.last_id(METHODS[1]);
        f.control(action, id).await;
        // Public uncertainty is fixed by the malformed original response. Foreign
        // callback tuples grant no work; explicitly cancel only the public wait.
        if !caller.is_finished() {
            caller.abort();
        }
        let _ = caller.await;
        assert!(
            !f.secrets.snapshot("fixture", "owner").is_empty(),
            "{action}"
        );
        assert_eq!(f.count("account.stop"), 0, "{action}");
        assert_ne!(
            f.core.accounts().get("owner").await.unwrap().unwrap().state,
            "auth_required",
            "{action}"
        );
        assert_eq!(drops.load(Ordering::SeqCst), 0, "{action}");
        f.core.shutdown().await;
        until(|| drops.load(Ordering::SeqCst) == 1).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn caller_loss_does_not_cancel_owned_cleanup_or_heal_the_unknown_public_receipt() {
    let f = Fixture::new("valid").await;
    let update = f.update().await;
    let (actual, drops) = job();
    let cancel = CancellationToken::new();
    let caller = f.begin_final(update, actual, cancel.clone()).await;
    until(|| f.count(METHODS[1]) == 1).await;
    let id = f.last_id(METHODS[1]);
    cancel.cancel();
    assert!(caller.await.unwrap().is_err());
    assert_eq!(drops.load(Ordering::SeqCst), 0);
    f.control("complete", id).await;
    until(|| f.count("account.stop") == 1).await;
    until(|| drops.load(Ordering::SeqCst) == 1).await;
    assert!(f.secrets.snapshot("fixture", "owner").is_empty());
    assert!(
        !f.core
            .accounts()
            .get("owner")
            .await
            .unwrap()
            .unwrap()
            .enabled
    );
    assert_eq!(
        f.core.accounts().get("owner").await.unwrap().unwrap().state,
        "auth_required"
    );
    assert_eq!(f.count(METHODS[1]), 1);
    f.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn frozen_broad_legacy_empty_or_null_ack_still_crosses_original_host() {
    let f = Fixture::new("legacy").await;
    for fixture_ack in ["absent", "null"] {
        let result = f
            .core
            .host()
            .call_raw(
                "fixture",
                METHODS[1],
                json!({"account_id":"owner","fixture_ack":fixture_ack}),
                None,
            )
            .await
            .unwrap();
        assert!(result.as_object().unwrap().is_empty() || result["sign_out"].is_null());
    }
    assert_eq!(f.count(METHODS[1]), 2);
    f.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn generic_preview_or_reviewed_final_and_unreviewed_declared_profile_never_dispatch() {
    let f = Fixture::new("valid").await;
    for (method, params) in [
        (METHODS[0], json!({"account_id":"owner"})),
        (METHODS[1], json!({"account_id":"owner"})),
        (
            METHODS[1],
            json!({"account_id":"owner","review":{"proof_id":"a".repeat(64),"read_id":1}}),
        ),
    ] {
        assert!(
            f.core
                .host()
                .call_raw("fixture", method, params, None)
                .await
                .is_err()
        );
    }
    assert_eq!(f.count(METHODS[0]), 0);
    assert_eq!(f.count(METHODS[1]), 0);
    f.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn original_read_strict_id_nullable_self_and_duplicate_guards_hold_actual_work_until_drain() {
    for action in [
        "duplicate",
        "alias",
        "nested_duplicate",
        "wrong_read",
        "wrong_self",
        "missing_nullable",
    ] {
        let f = Fixture::new("hold_reads").await;
        let origin = f.origin().await;
        let (actual, drops) = job();
        let core = f.core.clone();
        let caller = tokio::spawn(async move {
            core.host()
                .read_original_account_sign_out(
                    &origin,
                    CancellationToken::new(),
                    actual,
                    deadline(),
                )
                .await
        });
        until(|| f.count(METHODS[0]) == 1).await;
        let id = f.last_id(METHODS[0]);
        f.control(action, id).await;
        assert!(caller.await.unwrap().is_err(), "{action}");
        assert_eq!(drops.load(Ordering::SeqCst), 0, "{action}");
        assert_eq!(f.count(METHODS[1]), 0);
        f.control("valid", id).await;
        until(|| drops.load(Ordering::SeqCst) == 1).await;
        f.core.shutdown().await;
    }
}

fn read_frame(id: i64) -> Value {
    json!({"jsonrpc":"2.0","id":id,"result":{"version":1,"can_sign_out":true,"self":{"user_id":"1","display_name":"Synthetic self"},"proof_id":format!("{id:064x}"),"read_id":id}})
}
struct OriginalWrite {
    record: Arc<Record>,
    reply: oneshot::Receiver<Result<Output, HostError>>,
    actual: SignOutWorkOwner,
    drops: Arc<AtomicUsize>,
    frame: Vec<u8>,
}
fn original_write(origin: &SignOutOrigin) -> OriginalWrite {
    let conn = origin.connection.upgrade().unwrap();
    let id = NEXT_REQUEST_ID.fetch_add(1, Ordering::Relaxed);
    let expires = deadline().min(origin.admitted_deadline());
    let (actual, drops) = job();
    let actual = origin.storage().retain_original_work(actual).unwrap();
    let (reply, receive) = oneshot::channel();
    let record = Arc::new(Record {
        connection: conn.clone(),
        id,
        method: METHODS[0],
        cancel: CancellationToken::new(),
        deadline: expires,
        finished: CancellationToken::new(),
        published: AtomicBool::new(false),
        publication: Mutex::new(()),
        retained: AtomicBool::new(false),
        account: "owner".into(),
        stop_id: AtomicI64::new(0),
        stop_published: AtomicBool::new(false),
        callback: Mutex::default(),
        final_raw: Mutex::default(),
        work: Mutex::new(Work {
            input: Some(Input::read(
                origin,
                expires,
                conn.registry
                    .upgrade()
                    .unwrap()
                    .sign_out_admissions
                    .revoke(origin.plugin(), Some(origin.account_id())),
            )),
            actual: Some(actual.clone()),
            reply: Some(reply),
        }),
    });
    let (pending_tx, _) = oneshot::channel();
    conn.sign_out_jobs().insert(id, record.clone());
    conn.pending().insert(
        id,
        Pending {
            owner: PendingOwner::default(),
            kind: PendingKind::SignOut(record.clone()),
            method: METHODS[0],
            deadline: expires,
            timeout: Duration::from_secs(60),
            reply: pending_tx,
            _done: None,
        },
    );
    let frame = encode(&Request::new(id, METHODS[0], json!({"account_id":"owner"}))).unwrap();
    OriginalWrite {
        record,
        reply: receive,
        actual,
        drops,
        frame,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn actual_framed_reply_between_positive_bytes_and_publication_waits_for_original_writer() {
    use std::{
        pin::Pin,
        sync::Condvar,
        task::{Context, Poll},
    };
    use tokio::io::{AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader};
    // Dropping the test's release token also unblocks the synchronous writer on
    // assertion failure, so this intentionally forced schedule cannot leak it.
    struct Release(Arc<(Mutex<bool>, Condvar)>);
    impl Drop for Release {
        fn drop(&mut self) {
            let (lock, wake) = &*self.0;
            *lock.lock().unwrap() = true;
            wake.notify_all();
        }
    }
    struct AfterBytes<W> {
        inner: W,
        entered: Option<oneshot::Sender<()>>,
        release: Arc<(Mutex<bool>, Condvar)>,
    }
    impl<W: AsyncWrite + Unpin> AsyncWrite for AfterBytes<W> {
        fn poll_write(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            bytes: &[u8],
        ) -> Poll<std::io::Result<usize>> {
            let result = Pin::new(&mut self.inner).poll_write(cx, bytes);
            if matches!(result, Poll::Ready(Ok(n)) if n > 0)
                && let Some(entered) = self.entered.take()
            {
                let _ = entered.send(());
                let (lock, wake) = &*self.release;
                let mut released = lock.lock().unwrap();
                while !*released {
                    released = wake.wait(released).unwrap();
                }
            }
            result
        }
        fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            Pin::new(&mut self.inner).poll_flush(cx)
        }
        fn poll_shutdown(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
        ) -> Poll<std::io::Result<()>> {
            Pin::new(&mut self.inner).poll_shutdown(cx)
        }
    }
    let f = Fixture::new("valid").await;
    let origin = f.origin().await;
    let OriginalWrite {
        record,
        reply,
        actual,
        drops,
        frame,
    } = original_write(&origin);
    let (host, peer) = tokio::io::duplex(8192);
    let (host_read, host_write) = tokio::io::split(host);
    let (peer_read, mut peer_write) = tokio::io::split(peer);
    let id = record.id;
    let peer = tokio::spawn(async move {
        let mut line = String::new();
        assert!(
            BufReader::new(peer_read)
                .read_line(&mut line)
                .await
                .unwrap()
                > 0
        );
        let request: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(request["id"], id);
        assert_eq!(request["method"], METHODS[0]);
        let response = format!("{}\n", read_frame(id));
        peer_write.write_all(response.as_bytes()).await.unwrap();
    });
    let conn = record.connection.clone();
    let (reader_entered, reader_arrived) = oneshot::channel();
    let reader = tokio::spawn(async move {
        let entered = Mutex::new(Some(reader_entered));
        let mut frames = super::super::FrameReader::new(host_read);
        frames
            .next_checked(|raw| {
                if let Some(entered) = entered.lock().unwrap().take() {
                    let _ = entered.send(());
                }
                assert!(observe_response(&conn, raw));
                Some(super::super::Frame::Invalid {
                    id: None,
                    reason: "original profile response handled".into(),
                })
            })
            .await
            .unwrap()
    });
    let (entered, reached) = oneshot::channel();
    let release = Release(Arc::new((Mutex::new(false), Condvar::new())));
    let (send, receive) = mpsc::channel(1);
    assert!(
        send.try_send(Out::OwnedFrame(frame, actual, record.clone()))
            .is_ok()
    );
    drop(send);
    let writer_runtime = tokio::runtime::Handle::current();
    let writer_release = release.0.clone();
    // This wrapper deliberately blocks inside poll_write after waking the real
    // duplex peer. Do not trap that peer in a blocked runtime worker's local
    // scheduling slot: keep the actual writer on a blocking thread instead.
    let writer = tokio::task::spawn_blocking(move || {
        writer_runtime.block_on(super::super::writer_loop(
            AfterBytes {
                inner: host_write,
                entered: Some(entered),
                release: writer_release,
            },
            receive,
        ))
    });
    tokio::time::timeout(Duration::from_secs(4), reached)
        .await
        .unwrap()
        .unwrap();
    assert!(!record.published.load(Ordering::Acquire));
    // This fails deterministically if writer_loop loses the gate: actual bytes
    // have been accepted but published() cannot have run before release.
    assert!(matches!(
        record.publication.try_lock(),
        Err(std::sync::TryLockError::WouldBlock)
    ));
    tokio::time::timeout(Duration::from_secs(4), reader_arrived)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(drops.load(Ordering::SeqCst), 0);
    drop(release);
    assert!(writer.await.unwrap().is_none());
    peer.await.unwrap();
    assert!(matches!(
        reader.await.unwrap(),
        Some(super::super::Frame::Invalid { .. })
    ));
    let Output::Read(read) = reply.await.unwrap().unwrap() else {
        panic!("original read result")
    };
    assert!(read.is_current());
    assert!(read.can_sign_out());
    assert_eq!(drops.load(Ordering::SeqCst), 0);
    drop(read);
    until(|| drops.load(Ordering::SeqCst) == 1).await;
    f.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pending_zero_byte_poll_releases_publication_gate_and_cannot_accept_early_reply() {
    use std::{
        future::Future,
        pin::Pin,
        task::{Context, Poll},
    };
    struct PendingWrite {
        entered: Option<oneshot::Sender<()>>,
        release: oneshot::Receiver<()>,
        bytes: Arc<AtomicUsize>,
    }
    impl tokio::io::AsyncWrite for PendingWrite {
        fn poll_write(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            bytes: &[u8],
        ) -> Poll<std::io::Result<usize>> {
            match Pin::new(&mut self.release).poll(cx) {
                Poll::Pending => {
                    if let Some(entered) = self.entered.take() {
                        let _ = entered.send(());
                    }
                    Poll::Pending
                }
                Poll::Ready(_) => {
                    self.bytes.fetch_add(bytes.len(), Ordering::SeqCst);
                    Poll::Ready(Ok(bytes.len()))
                }
            }
        }
        fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            Poll::Ready(Ok(()))
        }
        fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            Poll::Ready(Ok(()))
        }
    }
    for (malformed, caller_lost) in [(false, false), (true, false), (false, true)] {
        let f = Fixture::new("valid").await;
        let origin = f.origin().await;
        let OriginalWrite {
            record,
            reply,
            actual,
            drops,
            frame,
        } = original_write(&origin);
        let mut reply = Some(reply);
        let (entered, reached) = oneshot::channel();
        let (release, release_rx) = oneshot::channel();
        let bytes = Arc::new(AtomicUsize::new(0));
        let (send, receive) = mpsc::channel(1);
        assert!(
            send.try_send(Out::OwnedFrame(frame, actual, record.clone()))
                .is_ok()
        );
        drop(send);
        let writer = tokio::spawn(super::super::writer_loop(
            PendingWrite {
                entered: Some(entered),
                release: release_rx,
                bytes: bytes.clone(),
            },
            receive,
        ));
        tokio::time::timeout(Duration::from_secs(4), reached)
            .await
            .unwrap()
            .unwrap();
        // Observe after the poll_fn has returned Pending and dropped its guard.
        until(|| record.publication.try_lock().is_ok()).await;
        assert!(!record.published.load(Ordering::Acquire));
        assert_eq!(bytes.load(Ordering::SeqCst), 0);
        if caller_lost {
            drop(reply.take());
            record.cancel.cancel();
        }
        let raw = if malformed {
            json!({"jsonrpc":"2.0","id":record.id,"result":{"profile":{},"extra":true}})
        } else {
            read_frame(record.id)
        };
        assert!(observe_response(
            &record.connection,
            raw.to_string().as_bytes()
        ));
        if let Some(reply) = reply.take() {
            assert!(reply.await.unwrap().is_err());
        }
        assert!(record.retained.load(Ordering::Acquire));
        assert_eq!(drops.load(Ordering::SeqCst), 0);
        release.send(()).unwrap();
        assert!(writer.await.unwrap().is_none());
        assert_eq!(
            bytes.load(Ordering::SeqCst),
            0,
            "canceled zero-byte poll must not write on wake"
        );
        until(|| drops.load(Ordering::SeqCst) == 1).await;
        f.core.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn same_actual_writer_owner_survives_response_settlement_until_real_flush_finishes() {
    use std::{
        future::Future,
        pin::Pin,
        task::{Context, Poll},
    };
    struct HeldFlush {
        entered: Option<oneshot::Sender<()>>,
        release: oneshot::Receiver<()>,
        writes: Arc<AtomicUsize>,
    }
    impl tokio::io::AsyncWrite for HeldFlush {
        fn poll_write(
            self: Pin<&mut Self>,
            _: &mut Context<'_>,
            bytes: &[u8],
        ) -> Poll<std::io::Result<usize>> {
            self.writes.fetch_add(1, Ordering::SeqCst);
            Poll::Ready(Ok(bytes.len().min(7)))
        }
        fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            if let Some(entered) = self.entered.take() {
                let _ = entered.send(());
            }
            match Pin::new(&mut self.release).poll(cx) {
                Poll::Pending => Poll::Pending,
                Poll::Ready(_) => Poll::Ready(Ok(())),
            }
        }
        fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            Poll::Ready(Ok(()))
        }
    }
    let f = Fixture::new("valid").await;
    let origin = f.origin().await;
    let conn = origin.connection.upgrade().unwrap();
    let id = NEXT_REQUEST_ID.fetch_add(1, Ordering::Relaxed);
    let expires = deadline().min(origin.admitted_deadline());
    let (actual, drops) = job();
    let actual = origin.storage().retain_original_work(actual).unwrap();
    let (reply, receive_reply) = oneshot::channel();
    let record = Arc::new(Record {
        connection: conn.clone(),
        id,
        method: METHODS[0],
        cancel: CancellationToken::new(),
        deadline: expires,
        finished: CancellationToken::new(),
        published: AtomicBool::new(false),
        publication: Mutex::new(()),
        retained: AtomicBool::new(false),
        account: "owner".into(),
        stop_id: AtomicI64::new(0),
        stop_published: AtomicBool::new(false),
        callback: Mutex::default(),
        final_raw: Mutex::default(),
        work: Mutex::new(Work {
            input: Some(Input::read(
                &origin,
                expires,
                conn.registry
                    .upgrade()
                    .unwrap()
                    .sign_out_admissions
                    .revoke(origin.plugin(), Some(origin.account_id())),
            )),
            actual: Some(actual.clone()),
            reply: Some(reply),
        }),
    });
    let (pending_tx, _) = oneshot::channel();
    conn.sign_out_jobs().insert(id, record.clone());
    conn.pending().insert(
        id,
        Pending {
            owner: PendingOwner::default(),
            kind: PendingKind::SignOut(record.clone()),
            method: METHODS[0],
            deadline: expires,
            timeout: Duration::from_secs(60),
            reply: pending_tx,
            _done: None,
        },
    );
    let (send, receive) = mpsc::channel(1);
    let (entered_tx, entered_rx) = oneshot::channel();
    let (release, release_rx) = oneshot::channel();
    let writes = Arc::new(AtomicUsize::new(0));
    let frame = encode(&Request::new(id, METHODS[0], json!({"account_id":"owner"}))).unwrap();
    assert!(
        send.try_send(Out::OwnedFrame(frame, actual, record.clone()))
            .is_ok()
    );
    drop(send);
    let writer = tokio::spawn(super::super::writer_loop(
        HeldFlush {
            entered: Some(entered_tx),
            release: release_rx,
            writes: writes.clone(),
        },
        receive,
    ));
    entered_rx.await.unwrap();
    assert!(
        writes.load(Ordering::SeqCst) > 1,
        "actual writer must complete partial writes before flush"
    );
    assert!(record.published.load(Ordering::Acquire));
    let raw = read_frame(id).to_string();
    assert!(observe_response(&conn, raw.as_bytes()));
    let Output::Read(read) = receive_reply.await.unwrap().unwrap() else {
        panic!("original read result")
    };
    assert!(read.can_sign_out());
    // Force the stale watchdog branch after settlement has claimed input. A
    // selected tick must not revoke the read's original cancellation token.
    // The real partial writer still holds exactly the original owner at flush.
    record.retain();
    assert!(!record.cancel.is_cancelled());
    assert!(read.is_current());
    assert!(read.can_sign_out());
    drop(read);
    assert!(conn.sign_out_jobs().is_empty());
    assert_eq!(drops.load(Ordering::SeqCst), 0);
    // The response record is gone, but the ACTUAL original writer still owns
    // the same allocation through flush. Logical stop cannot authorize deletion.
    assert!(matches!(
        f.core.accounts().remove("owner").await,
        Err(crate::runtime::RuntimeError::SourceInUse)
    ));
    assert!(f.core.accounts().get("owner").await.unwrap().is_some());
    release.send(()).unwrap();
    assert!(writer.await.unwrap().is_none());
    until(|| drops.load(Ordering::SeqCst) == 1).await;
    f.core.accounts().remove("owner").await.unwrap();
    assert!(f.core.accounts().get("owner").await.unwrap().is_none());
    f.core.shutdown().await;
}

// Uses the same controlled-stop frame constructor as Conn::request, not the
// read writer's separate allocation clone. The synthetic sink below transports
// the exact already-admitted stop frame locally; the genuine framed peer supplies
// original cleanup/authentication/final/stop responses and receives only one stop.
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn controlled_stop_writer_retains_original_retirement_after_ack_or_result_consumer_drop() {
    use std::{
        future::Future,
        pin::Pin,
        task::{Context, Poll},
    };
    struct HeldStopFlush {
        entered: Option<oneshot::Sender<()>>,
        release: oneshot::Receiver<()>,
        bytes: Arc<Mutex<Vec<u8>>>,
    }
    impl tokio::io::AsyncWrite for HeldStopFlush {
        fn poll_write(
            self: Pin<&mut Self>,
            _: &mut Context<'_>,
            bytes: &[u8],
        ) -> Poll<std::io::Result<usize>> {
            let count = bytes.len().min(7);
            self.bytes
                .lock()
                .unwrap()
                .extend_from_slice(&bytes[..count]);
            Poll::Ready(Ok(count))
        }
        fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            if let Some(entered) = self.entered.take() {
                let _ = entered.send(());
            }
            match Pin::new(&mut self.release).poll(cx) {
                Poll::Pending => Poll::Pending,
                Poll::Ready(_) => Poll::Ready(Ok(())),
            }
        }
        fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            Poll::Ready(Ok(()))
        }
    }
    for (lost_consumer, drop_writer) in [(false, false), (true, false), (false, true), (true, true)]
    {
        let f = Fixture::new("hold_stop").await;
        let update = f.update().await;
        let conn = update.origin().connection.upgrade().unwrap();
        let (actual, drops) = job();
        let original_actual = Arc::downgrade(&actual);
        let mut caller = Some(
            f.begin_final(update, actual, CancellationToken::new())
                .await,
        );
        until(|| f.count(METHODS[1]) == 1).await;
        let id = f.last_id(METHODS[1]);
        let record = conn.sign_out_jobs()[&id].clone();
        let original_continuation = Arc::downgrade(&record.continuation().unwrap());
        f.control("complete", id).await;
        until(|| f.count("account.stop") == 1).await;
        let stop_id = f.last_id("account.stop");
        assert_eq!(record.stop_id.load(Ordering::Acquire), stop_id);
        assert!(record.stop_published.load(Ordering::Acquire));
        assert!(f.secrets.snapshot("fixture", "owner").is_empty());
        let row = f.core.accounts().get("owner").await.unwrap().unwrap();
        assert!(!row.enabled);
        assert_eq!(row.state, "auth_required");
        assert_eq!(
            f.trace()
                .iter()
                .filter(|v| v["callback"] == "auth" && v["ok"] == true)
                .count(),
            1
        );
        assert_eq!(
            f.trace()
                .iter()
                .filter(|v| v["callback"].as_str().is_some_and(|k| k != "auth") && v["ok"] == true)
                .count(),
            3
        );

        let frame = encode(&Request::new(
            stop_id,
            "account.stop",
            json!({"account_id":"owner"}),
        ))
        .unwrap();
        let (send, receive) = mpsc::channel(1);
        assert!(
            send.try_send(record.stop_frame(frame.clone()).unwrap())
                .is_ok()
        );
        drop(send);
        // Record owns one reference until finish, the queued frame owns another.
        // Wait out the genuine peer writer's earlier flush, never a timer.
        // Do not require the repaired extra reference here: losing it must be
        // detected after the genuine response transfers/drops the ACK below.
        until(|| original_continuation.strong_count() <= 2).await;
        assert_eq!(drops.load(Ordering::SeqCst), 0);
        let bytes = Arc::new(Mutex::new(Vec::new()));
        let (entered, reached) = oneshot::channel();
        let (release, release_rx) = oneshot::channel();
        let writer = tokio::spawn(super::super::writer_loop(
            HeldStopFlush {
                entered: Some(entered),
                release: release_rx,
                bytes: bytes.clone(),
            },
            receive,
        ));
        tokio::time::timeout(Duration::from_secs(4), reached)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(*bytes.lock().unwrap(), frame);
        assert!(!writer.is_finished());

        // The owned Host caller may still finish after its result consumer has
        // disappeared, as with a lost App/browser response. Sending then drops
        // the genuine returned ACK; no cancellation or fabricated result is used.
        let relay = if lost_consumer {
            let (send_result, receive_result) = oneshot::channel();
            drop(receive_result);
            let caller = caller.take().unwrap();
            Some(tokio::spawn(async move {
                let ack = caller.await.unwrap().unwrap();
                assert!(ack.is_current());
                assert!(send_result.send(ack).is_err());
            }))
        } else {
            None
        };
        // Keep the ordinary caller only in the non-relay branch.
        f.control("valid", stop_id).await;
        if let Some(relay) = relay {
            relay.await.unwrap();
        } else {
            let ack = caller.take().unwrap().await.unwrap().unwrap();
            assert!(ack.is_current());
            record.retain();
            assert!(ack.is_current());
            drop(ack);
        }
        assert!(record.lock().input.is_none());
        assert!(record.lock().actual.is_none());
        assert!(conn.sign_out_jobs().is_empty());
        record.retain();
        assert!(!record.cancel.is_cancelled());
        assert_eq!(
            original_continuation.strong_count(),
            1,
            "only the real flush writer retains the original continuation"
        );
        assert!(original_actual.upgrade().is_some());
        assert_eq!(drops.load(Ordering::SeqCst), 0);
        assert!(
            !f.core
                .accounts()
                .sign_out_lifecycle_available_for_test("owner")
        );
        assert!(
            f.core
                .accounts()
                .storage_binding_for("owner")
                .await
                .is_err()
        );
        assert!(matches!(
            f.core.accounts().remove("owner").await,
            Err(RuntimeError::SourceInUse)
        ));
        assert!(f.core.accounts().get("owner").await.unwrap().is_some());
        assert_eq!(f.count("account.stop"), 1);
        assert_eq!(f.count(METHODS[1]), 1);

        if drop_writer {
            writer.abort();
            assert!(writer.await.unwrap_err().is_cancelled());
            drop(release);
        } else {
            release.send(()).unwrap();
            assert!(writer.await.unwrap().is_none());
        }
        until(|| drops.load(Ordering::SeqCst) == 1 && original_continuation.strong_count() == 0)
            .await;
        assert!(original_actual.upgrade().is_none());
        assert!(
            f.core
                .accounts()
                .sign_out_lifecycle_available_for_test("owner")
        );
        let binding = f
            .core
            .accounts()
            .storage_binding_for("owner")
            .await
            .unwrap();
        drop(binding);
        f.core.accounts().remove("owner").await.unwrap();
        assert!(f.core.accounts().get("owner").await.unwrap().is_none());
        f.core.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn literal_profile_manifest_api_and_original_runtime_inventory_gate_capture() {
    for mode in [
        "bool_cap",
        "extra_cap",
        "wrong_policy",
        "old_api",
        "preview_false",
    ] {
        let f = Fixture::new(mode).await;
        let storage = f
            .core
            .accounts()
            .storage_observation_for("owner")
            .await
            .unwrap();
        assert!(
            f.core
                .host()
                .capture_account_sign_out_origin(storage)
                .await
                .is_err(),
            "{mode}"
        );
        assert_eq!(f.count(METHODS[0]), 0);
        assert_eq!(f.count(METHODS[1]), 0);
        f.core.shutdown().await;
    }
    let f = Fixture::keys("valid", &["api_hash", "foreign"]).await;
    let storage = f
        .core
        .accounts()
        .storage_observation_for("owner")
        .await
        .unwrap();
    assert!(
        f.core
            .host()
            .capture_account_sign_out_origin(storage)
            .await
            .is_err()
    );
    assert_eq!(f.secrets.snapshot("fixture", "owner").len(), 2);
    assert_eq!(f.count(METHODS[0]), 0);
    f.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn ordinary_generic_pending_timeout_cannot_be_mistaken_for_native_quiescence() {
    let f = Fixture::new("valid").await;
    let host = f.core.host().clone();
    let caller = tokio::spawn(async move {
        host.call_raw(
            "fixture",
            "chats.get",
            json!({"account_id":"owner","chat_id":"-42","fixture_hold":true}),
            None,
        )
        .await
    });
    until(|| {
        f.trace()
            .iter()
            .any(|r| r["method"] == "chats.get" && r["params"]["fixture_hold"] == true)
    })
    .await;
    let origin = f.origin().await;
    let conn = origin.connection.upgrade().unwrap();
    let read = f.read(&origin, Arc::new(())).await;
    let review = read.into_review();
    until(|| {
        !origin.storage().original_work_in_use() && origin.producer.origin().snapshot_work_idle()
    })
    .await;
    let update = f
        .core
        .host()
        .review_original_account_sign_out(review)
        .unwrap();
    assert!(update.is_current());
    let held = f
        .trace()
        .into_iter()
        .find(|r| r["method"] == "chats.get" && r["params"]["fixture_hold"] == true)
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    conn.pending().get_mut(&held).unwrap().deadline = Instant::now() - Duration::from_millis(1);
    f.control("barrier", 0).await;
    assert!(caller.await.unwrap().is_err());
    assert!(!conn.pending().contains_key(&held));
    assert!(conn.original_calls().contains_key(&held));
    assert!(matches!(
        f.core
            .accounts()
            .suspend_original_sign_out(&update, Arc::new(()))
            .await,
        Err(RuntimeError::SourceInUse)
    ));
    assert!(
        f.core
            .accounts()
            .get("owner")
            .await
            .unwrap()
            .unwrap()
            .enabled
    );
    assert_eq!(f.count(METHODS[1]), 0);
    f.core.shutdown().await;
    assert!(conn.original_calls().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn actual_runtime_generation_replacement_after_dispatch_refuses_consumed_cleanup_and_preserves_new_value()
 {
    let f = Fixture::new("valid").await;
    let update = f.update().await;
    let cancel = CancellationToken::new();
    let (actual, drops) = job();
    let caller = f.begin_final(update, actual, cancel.clone()).await;
    until(|| f.count(METHODS[1]) == 1).await;
    let id = f.last_id(METHODS[1]);
    f.secrets
        .set("fixture", "owner", "api_hash", "later-runtime")
        .await
        .unwrap();
    f.control("complete", id).await;
    cancel.cancel();
    assert!(caller.await.unwrap().is_err());
    assert_eq!(
        f.secrets
            .snapshot("fixture", "owner")
            .get("api_hash")
            .map(String::as_str),
        Some("later-runtime")
    );
    assert_eq!(f.count("account.stop"), 0);
    assert_ne!(
        f.core.accounts().get("owner").await.unwrap().unwrap().state,
        "auth_required"
    );
    assert_eq!(drops.load(Ordering::SeqCst), 0);
    f.core.shutdown().await;
    until(|| drops.load(Ordering::SeqCst) == 1).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn original_deadline_is_clamped_and_cannot_be_renewed_by_a_new_read_wait() {
    let f = Fixture::new("valid").await;
    let mut origin = f.origin().await;
    origin.admitted_deadline = Instant::now() - Duration::from_millis(1);
    let (actual, drops) = job();
    assert!(
        f.core
            .host()
            .read_original_account_sign_out(&origin, CancellationToken::new(), actual, deadline())
            .await
            .is_err()
    );
    until(|| drops.load(Ordering::SeqCst) == 1).await;
    assert_eq!(f.count(METHODS[0]), 0);
    assert!(
        f.core
            .accounts()
            .get("owner")
            .await
            .unwrap()
            .unwrap()
            .enabled
    );
    f.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn generic_original_terminal_requires_publication_and_keeps_same_actual_work_through_flush() {
    use std::{
        future::Future,
        pin::Pin,
        task::{Context, Poll},
    };
    struct Flush {
        entered: Option<oneshot::Sender<()>>,
        release: oneshot::Receiver<()>,
    }
    impl tokio::io::AsyncWrite for Flush {
        fn poll_write(
            self: Pin<&mut Self>,
            _: &mut Context<'_>,
            bytes: &[u8],
        ) -> Poll<std::io::Result<usize>> {
            Poll::Ready(Ok(bytes.len().min(7)))
        }
        fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            if let Some(entered) = self.entered.take() {
                let _ = entered.send(());
            }
            match Pin::new(&mut self.release).poll(cx) {
                Poll::Pending => Poll::Pending,
                Poll::Ready(_) => Poll::Ready(Ok(())),
            }
        }
        fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            Poll::Ready(Ok(()))
        }
    }
    let f = Fixture::new("valid").await;
    let origin = f.origin().await;
    f.idle(&origin).await;
    let conn = origin.connection.upgrade().unwrap();
    let registry = conn.registry.upgrade().unwrap();
    let id = NEXT_REQUEST_ID.fetch_add(1, Ordering::Relaxed);
    let actual = registry.sign_out_lanes.admit("fixture", "owner").unwrap();
    let record = OrdinaryCall::new(&conn, id, "chats.get", actual, None);
    conn.original_calls().insert(id, record.clone());
    let (reply, _) = oneshot::channel();
    conn.pending().insert(
        id,
        Pending {
            owner: PendingOwner::default(),
            kind: PendingKind::Call,
            method: "chats.get",
            deadline: deadline(),
            timeout: Duration::from_secs(60),
            reply,
            _done: None,
        },
    );
    let raw = json!({"jsonrpc":"2.0","id":id,"result":{}}).to_string();
    observe_generic_response(&conn, raw.as_bytes());
    assert!(conn.original_calls().contains_key(&id));
    let (send, receive) = mpsc::channel(1);
    let (entered, reached) = oneshot::channel();
    let (release, release_rx) = oneshot::channel();
    send.try_send(Out::OwnedFrame(
        encode(&Request::new(
            id,
            "chats.get",
            json!({"account_id":"owner"}),
        ))
        .unwrap(),
        record.clone(),
        record.clone(),
    ))
    .ok()
    .unwrap();
    drop(send);
    let writer = tokio::spawn(super::super::writer_loop(
        Flush {
            entered: Some(entered),
            release: release_rx,
        },
        receive,
    ));
    reached.await.unwrap();
    assert!(record.published.load(Ordering::Acquire));
    let duplicate = raw.replace(&format!("\"id\":{id}"), &format!("\"id\":{id},\"id\":{id}"));
    observe_generic_response(&conn, duplicate.as_bytes());
    assert!(conn.original_calls().contains_key(&id));
    observe_generic_response(&conn, raw.as_bytes());
    assert!(!conn.original_calls().contains_key(&id));
    conn.pending().remove(&id);
    drop(record);
    assert!(
        registry
            .sign_out_lanes
            .try_retire("fixture", "owner")
            .is_err()
    );
    release.send(()).unwrap();
    assert!(writer.await.unwrap().is_none());
    let retiring = registry
        .sign_out_lanes
        .try_retire("fixture", "owner")
        .unwrap();
    assert!(retiring.current());
    drop(retiring);
    f.core.shutdown().await;
}
