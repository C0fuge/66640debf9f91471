//! Cloud-only source regressions: actual isolated raw peer and real owned writer.
use super::*;
use crate::{
    host::MemorySecretStore,
    runtime::{Core, CoreConfig, NewAccount},
};
use serde_json::json;
use std::{fs, sync::atomic::AtomicUsize};
struct Fixture {
    dir: tempfile::TempDir,
    core: Arc<Core>,
}
impl Fixture {
    async fn new(mode: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let plugin = dir.path().join("plugins/fixture");
        fs::create_dir_all(&plugin).unwrap();
        fs::write(
            plugin.join("peer.py"),
            include_bytes!("clear_history_peer.py"),
        )
        .unwrap();
        let python = if mode.starts_with("native_") {
            std::env::var("CH_TEST_TELEGRAM_PYTHON").expect(
                "set the isolated Telegram venv Python for this explicit ignored integration",
            )
        } else {
            "python3".into()
        };
        fs::write(plugin.join("plugin.json"),json!({"id":"fixture","name":"Synthetic","version":"0.0.1","api_version":"1.11.0","entry":[python,"-I","./peer.py"],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
        let mut config = CoreConfig::new(dir.path(), Arc::new(MemorySecretStore::new()));
        config.autostart = false;
        config.host.plugin_log_dir = None;
        config.host.timeout_scale = 1.0;
        config.host.shutdown_grace = Duration::from_millis(100);
        config.host.exit_grace = Duration::from_millis(100);
        config
            .host
            .env
            .insert("CH_TEST_CLEAR_MODE".into(), mode.into());
        config.host.env.insert(
            "CH_TEST_CLEAR_LOG".into(),
            dir.path()
                .join("events.jsonl")
                .to_string_lossy()
                .into_owned(),
        );
        if mode.starts_with("native_") {
            config.host.env.insert(
                "CH_TEST_TELEGRAM_BRIDGE".into(),
                std::env::var("CH_TEST_TELEGRAM_BRIDGE")
                    .expect("set the committed ordinary_send_native.py bridge path"),
            );
        }
        let core = Arc::new(Core::open(config).await.unwrap());
        core.accounts()
            .add(NewAccount::new("fixture").id("owner").no_start())
            .await
            .unwrap();
        core.accounts().start("owner").await.unwrap();
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                let storage = core
                    .accounts()
                    .storage_observation_for("owner")
                    .await
                    .unwrap();
                if storage.owner().me_user_id.as_deref() == Some("1") {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        core.ingest()
            .with_ingest(|ing| {
                ch_db::insert_conversation(
                    ing.db().conn(),
                    &ch_db::types::ConversationRow {
                        account_id: "owner".into(),
                        chat_id: "-42".into(),
                        kind: "group".into(),
                        title: Some("Synthetic group".into()),
                        ..Default::default()
                    },
                )
                .unwrap();
            })
            .await
            .unwrap();
        Self { dir, core }
    }
    async fn origin(&self) -> Result<ClearHistoryOrigin, HostError> {
        let storage = self
            .core
            .accounts()
            .storage_observation_for("owner")
            .await
            .unwrap();
        let observation = self
            .core
            .capture_clear_history_conversation(&storage, "-42")
            .await
            .unwrap();
        self.core
            .host()
            .capture_clear_history_origin(observation)
            .await
    }
    fn count(&self, method: &str) -> usize {
        fs::read_to_string(self.dir.path().join("events.jsonl"))
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|v| v["method"] == method)
            .count()
    }
    async fn control(&self, phase: &str, action: &str) {
        self.control_extra(phase, action, json!({})).await;
    }
    async fn control_extra(&self, phase: &str, action: &str, extra: Value) {
        let mut params = json!({"account_id":"fixture-control","chat_id":"-42","fixture_setup":true,"phase":phase,"action":action});
        params
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        self.core
            .host()
            .call_raw("fixture", "chats.get", params, None)
            .await
            .unwrap();
    }
    async fn complete<T>(
        &self,
        phase: &str,
        call: impl std::future::Future<Output = Result<T, HostError>>,
    ) -> Result<T, HostError> {
        let before = self.count(phase);
        let (result, ()) = tokio::join!(call, async {
            until(|| self.count(phase) == before + 1).await;
            self.control(phase, "release").await;
        });
        result
    }
    async fn review(&self) -> ClearHistoryReview {
        let origin = self.origin().await.unwrap();
        self.complete(
            "chats.get",
            self.core.host().review_clear_history(
                &origin,
                CancellationToken::new(),
                Arc::new(()),
                deadline(),
            ),
        )
        .await
        .unwrap()
    }
    fn begin_send(
        &self,
        typed: bool,
        method: &str,
    ) -> tokio::task::JoinHandle<Result<Value, HostError>> {
        let core = self.core.clone();
        let method = method.to_owned();
        tokio::spawn(async move {
            let params = if method == "messages.forward" {
                json!({"account_id":"owner","from_chat_id":"-43","to_chat_id":"-42","message_ids":["1"]})
            } else if method == "scheduled.send_now" {
                json!({"account_id":"owner","chat_id":"-42","message_ids":["1"]})
            } else {
                json!({"account_id":"owner","chat_id":"-42","text":"synthetic"})
            };
            if typed {
                let result: ch_protocol::methods::MessagesSendResult =
                    core.host().call("fixture", &method, &params).await?;
                Ok(serde_json::to_value(result).unwrap())
            } else {
                core.host().call_raw("fixture", &method, params, None).await
            }
        })
    }
    async fn assert_send_blocks_clear(
        &self,
        original: &crate::clear_history::ClearHistoryConversation,
    ) {
        assert!(!self.core.clear_history_is_ready(original).await.unwrap());
        assert!(self.core.admit_clear_history(original).await.is_err());
        // A fresh review cannot evade the old raw send: no durable outbox row
        // exists in this fixture, so this veto comes from the actual shared fence.
        assert!(
            self.core
                .capture_clear_history_conversation(original.storage(), "-42")
                .await
                .is_err()
        );
    }
    async fn guard(&self, review: &ClearHistoryReview) -> ClearHistoryGuard {
        self.core
            .admit_clear_history(&review.origin.observation)
            .await
            .unwrap()
    }
}
fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(60)
}
async fn until(f: impl Fn() -> bool) {
    tokio::time::timeout(Duration::from_secs(3), async {
        while !f() {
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn idle_clear_refusal_cancels_only_its_original_call_and_answers_lifecycle_error() {
    let f = Fixture::new("valid").await;
    let review = f.review().await;
    let conn = review.origin.connection.upgrade().unwrap();
    let guard = f.guard(&review).await;
    let blocked = blocked_original_write(Input::Final {
        review,
        admission: CancellationToken::new(),
        guard: Arc::new(guard),
        thread: Arc::new(()),
    })
    .await;
    blocked.record.retain();
    let input = {
        let work = blocked.record.lock();
        let Input::Final { review, .. } = work.input.as_ref().unwrap() else {
            unreachable!()
        };
        Input::read(&review.origin, deadline(), CancellationToken::new())
    };
    let (send, rx) = mpsc::channel(2);
    let mut idle = Supervisor {
        plugin_id: "stopped-fixture".into(),
        info: f.core.host().plugin("fixture").unwrap().info,
        config: Arc::new(f.core.host().config().clone()),
        registry: f.core.host().test_registry(),
        sink: Arc::new(crate::host::NullSink),
        secrets: Arc::new(MemorySecretStore::new()),
        source_inputs: None,
        photo_jobs: None,
        directories: None,
        owned_sink: None,
        rx,
        failures: 0,
        last_failure: String::new(),
    };
    let cancel = CancellationToken::new();
    let queued_drops = Arc::new(AtomicUsize::new(0));
    let (reply, receive) = oneshot::channel();
    assert!(
        send.try_send(Command::ClearHistory(Box::new(Call {
            input,
            cancel: cancel.clone(),
            actual: Some(Arc::new(Actual(queued_drops.clone()))),
            reply,
        })))
        .is_ok()
    );
    let (reply, _) = oneshot::channel();
    assert!(send.try_send(Command::Shutdown { reply }).is_ok());
    assert!(matches!(
        idle.wait_idle(None).await,
        super::super::Idle::Shutdown(_)
    ));
    assert!(matches!(receive.await.unwrap(), Err(HostError::PluginNotRunning {
        plugin_id, state: PluginState::Stopped,
    }) if plugin_id == "stopped-fixture"));
    assert!(cancel.is_cancelled());
    assert_eq!(queued_drops.load(Ordering::SeqCst), 1);
    // Refusing another queued call cannot settle the original owned writer.
    assert!(conn.clears().contains_key(&blocked.record.id));
    assert_eq!(blocked.drops.load(Ordering::SeqCst), 0);
    assert!(blocked.bytes.lock().unwrap().is_empty());
    blocked.release.send(()).unwrap();
    assert!(blocked.writer.await.unwrap().is_none());
    assert!(blocked.reply.await.unwrap().is_err());
    until(|| blocked.drops.load(Ordering::SeqCst) == 1).await;
    assert_eq!(f.count("chats.clear_history"), 0);
    f.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn genuine_read_lineage_exact_five_keys_and_ack_survive_only_as_sealed_evidence() {
    let f = Fixture::new("valid").await;
    let review = f.review().await;
    let guard = f.guard(&review).await;
    assert_eq!(review.kind(), Some("basicGroup"));
    assert_eq!(review.peer_label(), Some("Synthetic group"));
    assert_eq!(review.boundary_id(), Some("10"));
    let original = review.lineage.clone();
    let original_deadline = review.deadline;
    let input = Input::Final {
        review,
        guard: Arc::new(guard),
        admission: CancellationToken::new(),
        thread: Arc::new(()),
    };
    let (_, expires, _, params) = request(&input).unwrap();
    assert_eq!(expires, original_deadline);
    assert_eq!(params.as_object().unwrap().len(), 5);
    assert_eq!(params["revoke"], false);
    assert!(params["topic_id"].is_null());
    assert_eq!(params["review"]["read_id"], original.id);
    assert_eq!(params["review"]["boundary_id"], "10");
    let Input::Final { review, guard, .. } = input else {
        unreachable!()
    };
    let guard = Arc::try_unwrap(guard).ok().unwrap();
    let drops = Arc::new(AtomicUsize::new(0));
    let actual: ClearHistoryWorkOwner = Arc::new(Actual(drops.clone()));
    let ack = f
        .complete(
            "chats.clear_history",
            f.core.host().clear_original_history(
                review,
                CancellationToken::new(),
                actual,
                Arc::new(()),
                guard,
            ),
        )
        .await
        .unwrap();
    assert_eq!(ack.boundary_id(), 10);
    assert!(Arc::ptr_eq(&original, &ack.lineage));
    assert_eq!(ack.expires_at(), original_deadline);
    assert!(ack.live());
    assert_eq!(drops.load(Ordering::SeqCst), 0);
    drop(ack);
    until(|| drops.load(Ordering::SeqCst) == 1).await;
    assert!(
        !fs::read_to_string(f.dir.path().join("events.jsonl"))
            .unwrap()
            .contains(&"a".repeat(64))
    );
    f.core.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn missing_wrong_and_unavailable_metadata_never_supply_destructive_authority() {
    for mode in [
        "wrong_read",
        "bad_boundary",
        "wrong_chat",
        "missing_metadata",
    ] {
        let f = Fixture::new(mode).await;
        let origin = f.origin().await.unwrap();
        let core = f.core.clone();
        let caller = tokio::spawn(async move {
            core.host()
                .review_clear_history(&origin, CancellationToken::new(), Arc::new(()), deadline())
                .await
        });
        until(|| f.count("chats.get") == 1).await;
        f.control("chats.get", "release").await;
        // Malformed correlated frames revoke adoption while retaining the actual
        // response holder; process exit is the independent drain boundary.
        assert!(caller.await.unwrap().is_err());
        assert_eq!(f.count("chats.clear_history"), 0);
        f.core.shutdown().await;
    }
    let f = Fixture::new("unavailable").await;
    let review = f.review().await;
    assert!(!review.can_clear());
    let guard = f.guard(&review).await;
    assert!(
        f.core
            .host()
            .clear_original_history(
                review,
                CancellationToken::new(),
                Arc::new(()),
                Arc::new(()),
                guard
            )
            .await
            .is_err()
    );
    assert_eq!(f.count("chats.clear_history"), 0);
    f.core.shutdown().await;
    for mode in ["old", "truthy"] {
        let f = Fixture::new(mode).await;
        assert!(f.origin().await.is_err());
        assert_eq!(f.count("chats.get"), 0);
        f.core.shutdown().await;
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_same_account_getter_including_failed_admission_revokes_original_review() {
    for method in ["chats.get", "group.preview_create", "unknown.vendor"] {
        let f = Fixture::new("valid").await;
        let review = f.review().await;
        let guard = f.guard(&review).await;
        // Unknown/invalid calls still cross the admission seam before support or
        // external input guards reject them. Never enable a fixture vendor bypass.
        let result = if method == "chats.get" {
            f.complete(
                method,
                f.core.host().call_raw(
                    "fixture",
                    method,
                    json!({"account_id":"owner","chat_id":"-42"}),
                    None,
                ),
            )
            .await
        } else {
            f.core
                .host()
                .call_raw("fixture", method, json!({"account_id":"owner"}), None)
                .await
        };
        let _ = result;
        assert!(
            f.core
                .host()
                .clear_original_history(
                    review,
                    CancellationToken::new(),
                    Arc::new(()),
                    Arc::new(()),
                    guard
                )
                .await
                .is_err()
        );
        assert_eq!(f.count("chats.clear_history"), 0);
        f.core.shutdown().await;
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn retained_read_id_alias_collision_cannot_rebind_equal_native_metadata() {
    let f = Fixture::new("valid").await;
    let review = f.review().await;
    let guard = f.guard(&review).await;
    f.control_extra(
        "chats.get",
        "retained_read_alias",
        json!({"read_id":review.lineage.id}),
    )
    .await;
    assert!(review.lineage.collision.is_cancelled());
    assert!(
        f.core
            .host()
            .clear_original_history(
                review,
                CancellationToken::new(),
                Arc::new(()),
                Arc::new(()),
                guard
            )
            .await
            .is_err()
    );
    assert_eq!(f.count("chats.clear_history"), 0);
    f.core.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn malformed_live_and_late_final_never_seal_or_release_original_actual_work() {
    for action in [
        "duplicate",
        "alias",
        "exponent",
        "mixed",
        "nested_duplicate",
        "bare",
        "wrong_tuple",
        "wrong_proof",
        "wrong_read",
    ] {
        for late in [false, true] {
            let f = Fixture::new("valid").await;
            let mut review = f.review().await;
            let guard = f.guard(&review).await;
            if late {
                review.deadline = Instant::now() + Duration::from_secs(1);
            }
            let conn = review.origin.connection.upgrade().unwrap();
            let drops = Arc::new(AtomicUsize::new(0));
            let actual: ClearHistoryWorkOwner = Arc::new(Actual(drops.clone()));
            let core = f.core.clone();
            let caller = tokio::spawn(async move {
                core.host()
                    .clear_original_history(
                        review,
                        CancellationToken::new(),
                        actual,
                        Arc::new(()),
                        guard,
                    )
                    .await
            });
            until(|| f.count("chats.clear_history") == 1).await;
            let record = conn
                .clears()
                .values()
                .find(|r| r.method == "chats.clear_history")
                .unwrap()
                .clone();
            if late {
                until(|| caller.is_finished()).await;
            }
            f.control("chats.clear_history", action).await;
            assert!(caller.await.unwrap().is_err());
            assert_eq!(drops.load(Ordering::SeqCst), 0);
            assert!(Arc::ptr_eq(conn.clears().get(&record.id).unwrap(), &record));
            assert!(record.lock().input.is_some());
            f.control("chats.clear_history", "release").await;
            until(|| drops.load(Ordering::SeqCst) == 1).await;
            assert!(!conn.clears().contains_key(&record.id));
            assert_eq!(f.count("chats.clear_history"), 1);
            f.core.shutdown().await;
        }
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn held_original_read_deadline_newer_getter_and_run_loss_cannot_mint_authority() {
    for drift in ["deadline", "getter", "run", "cancel"] {
        let f = Fixture::new("valid").await;
        let origin = f.origin().await.unwrap();
        let conn = origin.connection.upgrade().unwrap();
        let cancel = CancellationToken::new();
        let request_cancel = cancel.clone();
        let core = f.core.clone();
        let expires = if drift == "deadline" {
            Instant::now() + Duration::from_secs(1)
        } else {
            deadline()
        };
        let caller = tokio::spawn(async move {
            core.host()
                .review_clear_history(&origin, request_cancel, Arc::new(()), expires)
                .await
        });
        until(|| f.count("chats.get") == 1).await;
        match drift {
            "deadline" => until(|| caller.is_finished()).await,
            "getter" => {
                let _ = f
                    .core
                    .host()
                    .call_raw(
                        "fixture",
                        "invalid.method",
                        json!({"account_id":"owner"}),
                        None,
                    )
                    .await;
                until(|| caller.is_finished()).await;
            }
            "run" => {
                f.core.accounts().set_enabled("owner", false).await.unwrap();
                until(|| caller.is_finished()).await;
            }
            "cancel" => {
                cancel.cancel();
                until(|| caller.is_finished()).await;
            }
            _ => unreachable!(),
        }
        assert!(caller.await.unwrap().is_err());
        assert_eq!(conn.clears().len(), 1);
        assert_eq!(f.count("chats.clear_history"), 0);
        f.control("chats.get", "release").await;
        until(|| conn.clears().is_empty()).await;
        f.core.shutdown().await;
    }
}

/// The production byte writer polls a genuine original Record while an actual
/// synthetic AsyncWrite holds byte zero. No callback manufactures publication.
struct BlockedWrite {
    record: Arc<Record>,
    reply: oneshot::Receiver<Result<Output, HostError>>,
    release: oneshot::Sender<()>,
    bytes: Arc<Mutex<Vec<u8>>>,
    polls: Arc<AtomicUsize>,
    drops: Arc<AtomicUsize>,
    writer: JoinHandle<Option<std::io::Error>>,
}
async fn blocked_original_write(input: Input) -> BlockedWrite {
    use std::{
        future::Future,
        pin::Pin,
        task::{Context, Poll},
    };
    struct HeldWrite {
        entered: Option<oneshot::Sender<()>>,
        release: oneshot::Receiver<()>,
        bytes: Arc<Mutex<Vec<u8>>>,
        polls: Arc<AtomicUsize>,
    }
    impl tokio::io::AsyncWrite for HeldWrite {
        fn poll_write(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            bytes: &[u8],
        ) -> Poll<std::io::Result<usize>> {
            self.polls.fetch_add(1, Ordering::SeqCst);
            match Pin::new(&mut self.release).poll(cx) {
                Poll::Pending => {
                    if let Some(entered) = self.entered.take() {
                        let _ = entered.send(());
                    }
                    Poll::Pending
                }
                Poll::Ready(Ok(())) => {
                    self.bytes.lock().unwrap().extend_from_slice(bytes);
                    Poll::Ready(Ok(bytes.len()))
                }
                Poll::Ready(Err(_)) => Poll::Ready(Err(std::io::ErrorKind::BrokenPipe.into())),
            }
        }
        fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            Poll::Ready(Ok(()))
        }
        fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            Poll::Ready(Ok(()))
        }
    }
    let (conn, expires, params) = {
        let (origin, expires, _, params) = request(&input).unwrap();
        (origin.connection.upgrade().unwrap(), expires, params)
    };
    let method = match &input {
        Input::Read { .. } => METHODS[0],
        Input::Final { .. } => METHODS[1],
        _ => unreachable!(),
    };
    let id = NEXT_REQUEST_ID.fetch_add(1, Ordering::Relaxed);
    let frame = encode(&Request::new(id, method, params)).unwrap();
    let drops = Arc::new(AtomicUsize::new(0));
    let actual: ClearHistoryWorkOwner = Arc::new(Actual(drops.clone()));
    let (reply_tx, reply) = oneshot::channel();
    let record = Arc::new(Record {
        connection: conn.clone(),
        id,
        method,
        cancel: CancellationToken::new(),
        deadline: expires,
        finished: CancellationToken::new(),
        published: AtomicBool::new(false),
        retained: AtomicBool::new(false),
        work: Mutex::new(Work {
            input: Some(input),
            actual: Some(actual.clone()),
            reply: Some(reply_tx),
        }),
    });
    let (pending_tx, _) = oneshot::channel();
    conn.clears().insert(id, record.clone());
    conn.pending().insert(
        id,
        Pending {
            owner: PendingOwner::default(),
            kind: PendingKind::ClearHistory(record.clone()),
            method,
            deadline: expires,
            timeout: Duration::from_secs(60),
            reply: pending_tx,
            _done: None,
        },
    );
    let thread = {
        let work = record.lock();
        match work.input.as_ref().unwrap() {
            Input::Final { guard, thread, .. } => Some((guard.clone(), thread.clone())),
            _ => None,
        }
    };
    let owned: ClearHistoryWorkOwner = Arc::new((actual, thread));
    let (send, receive) = mpsc::channel(1);
    let (entered_tx, entered_rx) = oneshot::channel();
    let (release, release_rx) = oneshot::channel();
    let bytes = Arc::new(Mutex::new(Vec::new()));
    let polls = Arc::new(AtomicUsize::new(0));
    assert!(
        send.try_send(Out::OwnedFrame(frame, owned, record.clone()))
            .is_ok()
    );
    drop(send);
    let writer = tokio::spawn(super::super::writer_loop(
        HeldWrite {
            entered: Some(entered_tx),
            release: release_rx,
            bytes: bytes.clone(),
            polls: polls.clone(),
        },
        receive,
    ));
    entered_rx.await.unwrap();
    assert_eq!(polls.load(Ordering::SeqCst), 1);
    assert!(!record.published.load(Ordering::Acquire));
    assert!(bytes.lock().unwrap().is_empty());
    BlockedWrite {
        record,
        reply,
        release,
        bytes,
        polls,
        drops,
        writer,
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn blocked_original_final_rechecks_each_zero_byte_poll_without_releasing_on_waiter_loss() {
    for drift in [
        "control", "cancel", "getter", "deadline", "owner", "pending", "waiter",
    ] {
        let f = Fixture::new("valid").await;
        let mut review = f.review().await;
        let guard = f.guard(&review).await;
        if drift == "deadline" {
            review.deadline = Instant::now() + Duration::from_secs(1);
        }
        let admission = f
            .core
            .host()
            .test_registry()
            .clear_admissions
            .consume("fixture", "owner", &review.admission)
            .unwrap();
        let blocked = blocked_original_write(Input::Final {
            review,
            admission,
            guard: Arc::new(guard),
            thread: Arc::new(()),
        })
        .await;
        let conn = blocked.record.connection.clone();
        let id = blocked.record.id;
        match drift {
            "cancel" | "waiter" => blocked.record.retain(),
            "getter" => {
                let _ = f
                    .core
                    .host()
                    .call_raw(
                        "fixture",
                        "unknown.invalid",
                        json!({"account_id":"owner"}),
                        None,
                    )
                    .await;
            }
            "deadline" => until(|| Instant::now() >= blocked.record.deadline).await,
            "owner" => {
                f.core.accounts().set_enabled("owner", false).await.unwrap();
            }
            "pending" => {
                conn.pending().get_mut(&id).unwrap().kind = PendingKind::Call;
            }
            _ => {}
        }
        assert_eq!(blocked.drops.load(Ordering::SeqCst), 0);
        assert!(blocked.bytes.lock().unwrap().is_empty());
        blocked.release.send(()).unwrap();
        assert!(blocked.writer.await.unwrap().is_none());
        if drift == "control" {
            assert_eq!(blocked.polls.load(Ordering::SeqCst), 2);
            assert!(blocked.record.published.load(Ordering::Acquire));
            let raw = String::from_utf8(blocked.bytes.lock().unwrap().clone()).unwrap();
            let wire = profile::decode_profile_request(raw.trim_end()).unwrap();
            assert_eq!(wire.params.review.boundary_id, "10");
            let tuple = wire.params.review;
            let response=json!({"jsonrpc":"2.0","id":id,"result":{"clear_history":{"version":1,"proof_id":tuple.proof_id,"read_id":tuple.read_id,"boundary_id":tuple.boundary_id}}}).to_string();
            assert!(observe_response(&conn, response.as_bytes()));
            let ack = match blocked.reply.await.unwrap().unwrap() {
                Output::Final(v) => v,
                _ => unreachable!(),
            };
            assert_eq!(ack.boundary_id(), 10);
            assert_eq!(blocked.drops.load(Ordering::SeqCst), 0);
            drop(ack);
        } else {
            assert!(blocked.bytes.lock().unwrap().is_empty());
            assert_eq!(blocked.polls.load(Ordering::SeqCst), 1);
            assert!(!blocked.record.published.load(Ordering::Acquire));
            assert!(blocked.reply.await.unwrap().is_err());
        }
        until(|| blocked.drops.load(Ordering::SeqCst) == 1).await;
        assert!(blocked.record.lock().input.is_none());
        assert_eq!(f.count("chats.clear_history"), 0);
        f.core.shutdown().await;
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn original_final_flush_retains_same_actual_and_thread_fence_after_ack_waiter_disappears() {
    use std::{
        future::Future,
        pin::Pin,
        task::{Context, Poll},
    };
    struct HeldFlush {
        entered: Option<oneshot::Sender<()>>,
        release: oneshot::Receiver<()>,
    }
    impl tokio::io::AsyncWrite for HeldFlush {
        fn poll_write(
            self: Pin<&mut Self>,
            _: &mut Context<'_>,
            bytes: &[u8],
        ) -> Poll<std::io::Result<usize>> {
            Poll::Ready(Ok(bytes.len()))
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
    let review = f.review().await;
    let guard = f.guard(&review).await;
    let original = review.origin.observation.clone();
    let admission = f
        .core
        .host()
        .test_registry()
        .clear_admissions
        .consume("fixture", "owner", &review.admission)
        .unwrap();
    let input = Input::Final {
        review,
        admission,
        guard: Arc::new(guard),
        thread: Arc::new(()),
    };
    let (conn, expires, params) = {
        let (origin, expires, _, params) = request(&input).unwrap();
        (origin.connection.upgrade().unwrap(), expires, params)
    };
    let id = NEXT_REQUEST_ID.fetch_add(1, Ordering::Relaxed);
    let method = "chats.clear_history";
    let frame = encode(&Request::new(id, method, params)).unwrap();
    let drops = Arc::new(AtomicUsize::new(0));
    let actual: ClearHistoryWorkOwner = Arc::new(Actual(drops.clone()));
    let thread = match &input {
        Input::Final { guard, thread, .. } => (guard.clone(), thread.clone()),
        _ => unreachable!(),
    };
    let witness = Arc::downgrade(&thread.0);
    let (reply, receive_reply) = oneshot::channel();
    let record = Arc::new(Record {
        connection: conn.clone(),
        id,
        method,
        cancel: CancellationToken::new(),
        deadline: expires,
        finished: CancellationToken::new(),
        published: AtomicBool::new(false),
        retained: AtomicBool::new(false),
        work: Mutex::new(Work {
            input: Some(input),
            actual: Some(actual.clone()),
            reply: Some(reply),
        }),
    });
    let (pending_tx, _) = oneshot::channel();
    conn.clears().insert(id, record.clone());
    conn.pending().insert(
        id,
        Pending {
            owner: PendingOwner::default(),
            kind: PendingKind::ClearHistory(record.clone()),
            method,
            deadline: expires,
            timeout: Duration::from_secs(60),
            reply: pending_tx,
            _done: None,
        },
    );
    let (send, receive) = mpsc::channel(1);
    let (entered_tx, entered_rx) = oneshot::channel();
    let (release, release_rx) = oneshot::channel();
    let owned: ClearHistoryWorkOwner = Arc::new((actual, Some(thread)));
    assert!(
        send.try_send(Out::OwnedFrame(frame, owned, record.clone()))
            .is_ok()
    );
    drop(send);
    let writer = tokio::spawn(super::super::writer_loop(
        HeldFlush {
            entered: Some(entered_tx),
            release: release_rx,
        },
        receive,
    ));
    entered_rx.await.unwrap();
    assert!(record.published.load(Ordering::Acquire));
    let tuple = {
        let work = record.lock();
        let Some(Input::Final { review, .. }) = work.input.as_ref() else {
            unreachable!()
        };
        review.tuple().unwrap()
    };
    let raw=json!({"jsonrpc":"2.0","id":id,"result":{"clear_history":{"version":1,"proof_id":tuple.proof_id,"read_id":tuple.read_id,"boundary_id":tuple.boundary_id}}}).to_string();
    assert!(observe_response(&conn, raw.as_bytes()));
    drop(receive_reply);
    assert!(record.lock().input.is_none());
    assert_eq!(drops.load(Ordering::SeqCst), 0);
    assert!(witness.upgrade().is_some());
    assert!(f.core.admit_clear_history(&original).await.is_err());
    release.send(()).unwrap();
    assert!(writer.await.unwrap().is_none());
    until(|| drops.load(Ordering::SeqCst) == 1 && witness.upgrade().is_none()).await;
    drop(f.core.admit_clear_history(&original).await.unwrap());
    f.core.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn duplicate_alias_cross_family_frame_revokes_all_original_live_and_retained_holders() {
    let f = Fixture::new("valid").await;
    let review = f.review().await;
    let guard = f.guard(&review).await;
    let conn = review.origin.connection.upgrade().unwrap();
    let clear_drops = Arc::new(AtomicUsize::new(0));
    let actual: ClearHistoryWorkOwner = Arc::new(Actual(clear_drops.clone()));
    let core = f.core.clone();
    let clear = tokio::spawn(async move {
        core.host()
            .clear_original_history(
                review,
                CancellationToken::new(),
                actual,
                Arc::new(()),
                guard,
            )
            .await
    });
    until(|| f.count("chats.clear_history") == 1).await;
    let original = conn.clears().values().next().unwrap().clone();
    let storage = f
        .core
        .accounts()
        .storage_observation_for("owner")
        .await
        .unwrap();
    let join_origin = f
        .core
        .host()
        .capture_group_join_origin(storage)
        .await
        .unwrap();
    let core = f.core.clone();
    let join_drops = Arc::new(AtomicUsize::new(0));
    let actual: crate::host::JoinWorkOwner = Arc::new(Actual(join_drops.clone()));
    let join = tokio::spawn(async move {
        core.host()
            .preview_group_join(
                &join_origin,
                ch_protocol::group_join::GroupPreviewJoinByLinkParams {
                    account_id: "owner".into(),
                    link: "https://t.me/+SyntheticPrivateBearer".into(),
                },
                CancellationToken::new(),
                actual,
                deadline(),
            )
            .await
    });
    until(|| f.count("group.preview_join_by_link") == 1).await;
    assert!(clear.await.unwrap().is_err());
    let other = *conn.joins().keys().next().unwrap();
    f.control_extra(
        "chats.clear_history",
        "cross_family",
        json!({"first":original.id,"second":other}),
    )
    .await;
    assert!(join.await.unwrap().is_err());
    assert!(original.lock().input.is_some());
    assert_eq!(clear_drops.load(Ordering::SeqCst), 0);
    assert_eq!(join_drops.load(Ordering::SeqCst), 0);
    f.control("chats.clear_history", "release").await;
    f.control("group.preview_join_by_link", "release").await;
    until(|| clear_drops.load(Ordering::SeqCst) == 1 && join_drops.load(Ordering::SeqCst) == 1)
        .await;
    assert!(conn.clears().is_empty());
    assert!(conn.joins().is_empty());
    f.core.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn lost_original_waiter_revokes_adoption_and_keeps_actual_task_until_real_raw_settlement() {
    let f = Fixture::new("valid").await;
    let review = f.review().await;
    let guard = f.guard(&review).await;
    let conn = review.origin.connection.upgrade().unwrap();
    let drops = Arc::new(AtomicUsize::new(0));
    let actual: ClearHistoryWorkOwner = Arc::new(Actual(drops.clone()));
    let core = f.core.clone();
    let caller = tokio::spawn(async move {
        core.host()
            .clear_original_history(
                review,
                CancellationToken::new(),
                actual,
                Arc::new(()),
                guard,
            )
            .await
    });
    until(|| f.count("chats.clear_history") == 1).await;
    let record = conn.clears().values().next().unwrap().clone();
    caller.abort();
    let _ = caller.await;
    until(|| record.cancel.is_cancelled()).await;
    assert_eq!(drops.load(Ordering::SeqCst), 0);
    assert!(record.lock().input.is_some());
    assert!(Arc::ptr_eq(conn.clears().get(&record.id).unwrap(), &record));
    f.control("chats.clear_history", "release").await;
    until(|| drops.load(Ordering::SeqCst) == 1).await;
    assert!(conn.clears().is_empty());
    assert_eq!(f.count("chats.clear_history"), 1);
    f.core.shutdown().await;
}
#[test]
fn private_metadata_is_removed_from_broad_read_without_losing_other_ext_namespaces() {
    let mut result = json!({"conversation":{"id":"-42","ext":{"telegram":{"clear_history":{"proof_id":"private"},"unrelated":1},"other":{"safe":2}}}});
    strip_metadata(&mut result);
    assert!(
        result["conversation"]["ext"]["telegram"]
            .get("clear_history")
            .is_none()
    );
    assert_eq!(result["conversation"]["ext"]["telegram"]["unrelated"], 1);
    assert_eq!(result["conversation"]["ext"]["other"]["safe"], 2);
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn generic_raw_send_uses_same_actual_fence_through_lost_waiter_and_raw_settlement() {
    let f = Fixture::new("valid").await;
    let review = f.review().await;
    let observation = review.origin.observation.clone();
    let guard = f.guard(&review).await;
    assert!(
        f.core
            .host()
            .call_raw(
                "fixture",
                "messages.send",
                json!({"account_id":"owner","chat_id":"-42","text":"synthetic"}),
                None
            )
            .await
            .is_err()
    );
    assert_eq!(f.count("messages.send"), 0);
    drop(guard);
    let core = f.core.clone();
    let raw = tokio::spawn(async move {
        core.host()
            .call_raw(
                "fixture",
                "messages.send",
                json!({"account_id":"owner","chat_id":"-42","text":"synthetic"}),
                None,
            )
            .await
    });
    until(|| f.count("messages.send") == 1).await;
    let conn = review.origin.connection.upgrade().unwrap();
    raw.abort();
    let _ = raw.await;
    assert_eq!(conn.ordinary_sends().len(), 1);
    assert!(f.core.admit_clear_history(&observation).await.is_err());
    f.control("messages.send", "release").await;
    until(|| conn.ordinary_sends().is_empty()).await;
    drop(f.core.admit_clear_history(&observation).await.unwrap());
    assert_eq!(f.count("messages.send"), 1);
    f.core.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn genuine_generic_send_unknown_is_fenced_until_owned_process_and_workers_drain() {
    let f = Fixture::new("valid").await;
    let review = f.review().await;
    let observation = review.origin.observation.clone();
    let conn = review.origin.connection.upgrade().unwrap();
    let core = f.core.clone();
    let raw = tokio::spawn(async move {
        core.host()
            .call_raw(
                "fixture",
                "messages.send",
                json!({"account_id":"owner","chat_id":"-42","text":"synthetic"}),
                None,
            )
            .await
    });
    until(|| f.count("messages.send") == 1).await;
    f.control("messages.send", "outcome_unknown").await;
    assert!(raw.await.unwrap().is_err());
    assert_eq!(conn.ordinary_sends().len(), 1);
    assert!(f.core.admit_clear_history(&observation).await.is_err());
    f.control("messages.send", "release").await;
    assert_eq!(conn.ordinary_sends().len(), 1);
    assert!(f.core.admit_clear_history(&observation).await.is_err());
    f.core.host().restart_plugin("fixture").await.unwrap();
    until(|| conn.ordinary_sends().is_empty()).await;
    assert!(!review.can_clear());
    assert_eq!(f.count("messages.send"), 1);
    f.core.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ordinary_send_original_typed_results_settle_only_the_original_method_and_target() {
    for (typed, method) in [
        (false, "messages.send"),
        (true, "messages.send"),
        (false, "messages.forward"),
        (false, "scheduled.send_now"),
    ] {
        let f = Fixture::new("valid").await;
        let review = f.review().await;
        let observation = review.origin.observation.clone();
        let conn = review.origin.connection.upgrade().unwrap();
        let send = f.begin_send(typed, method);
        until(|| f.count(method) == 1).await;
        f.assert_send_blocks_clear(&observation).await;
        f.control(method, "release").await;
        assert!(send.await.unwrap().is_ok());
        until(|| conn.ordinary_sends().is_empty()).await;
        assert!(f.core.clear_history_is_ready(&observation).await.unwrap());
        drop(f.core.admit_clear_history(&observation).await.unwrap());
        f.core.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn malformed_original_send_results_never_release_before_or_after_generic_decode() {
    for (method, action) in [
        ("messages.send", "bare"),
        ("messages.send", "wrong_send_shape"),
        ("messages.send", "wrong_send_method"),
        ("messages.send", "wrong_send_target"),
        ("messages.send", "duplicate"),
        ("messages.forward", "wrong_send_method"),
        ("messages.forward", "wrong_send_target"),
    ] {
        for typed in [false, true] {
            if typed && method != "messages.send" {
                continue;
            }
            let f = Fixture::new("valid").await;
            let review = f.review().await;
            let observation = review.origin.observation.clone();
            let conn = review.origin.connection.upgrade().unwrap();
            let send = f.begin_send(typed, method);
            until(|| f.count(method) == 1).await;
            f.control(method, action).await;
            let error = send.await.unwrap().unwrap_err();
            // Host rejects before raw/typed projection, rather than releasing
            // the actual send then discovering a decoder error in Host::call.
            assert_eq!(error.error_code(), Some(ErrorCode::Internal));
            assert_eq!(conn.ordinary_sends().len(), 1);
            f.assert_send_blocks_clear(&observation).await;
            f.control(method, "release").await;
            assert_eq!(conn.ordinary_sends().len(), 1);
            f.assert_send_blocks_clear(&observation).await;
            f.core.host().restart_plugin("fixture").await.unwrap();
            until(|| conn.ordinary_sends().is_empty()).await;
            assert!(!review.can_clear());
            f.core.shutdown().await;
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unmarked_send_errors_and_late_frames_keep_actual_fence_through_waiter_loss_and_timeout() {
    for (action, expected) in [
        ("cancelled", ErrorCode::Cancelled),
        ("timeout", ErrorCode::Timeout),
        ("network", ErrorCode::Network),
    ] {
        for waiter in ["live", "lost", "expired"] {
            for typed in [false, true] {
                let f = Fixture::new("valid").await;
                let review = f.review().await;
                let observation = review.origin.observation.clone();
                let conn = review.origin.connection.upgrade().unwrap();
                let send = f.begin_send(typed, "messages.send");
                until(|| f.count("messages.send") == 1).await;
                if waiter == "lost" {
                    send.abort();
                    assert!(send.await.unwrap_err().is_cancelled());
                } else if waiter == "expired" {
                    // Expire the original Host pending request via its real
                    // supervisor sweep; no mocked error/observer invocation.
                    for pending in conn.pending().values_mut() {
                        if pending.method == "messages.send" {
                            pending.deadline = Instant::now();
                        }
                    }
                    f.control("messages.send", "barrier").await;
                    let error = tokio::time::timeout(Duration::from_secs(3), send)
                        .await
                        .unwrap()
                        .unwrap()
                        .unwrap_err();
                    assert_eq!(error.error_code(), Some(ErrorCode::Timeout));
                } else {
                    f.control("messages.send", action).await;
                    let error = send.await.unwrap().unwrap_err();
                    assert_eq!(error.error_code(), Some(expected.clone()));
                }
                if waiter != "live" {
                    f.control("messages.send", action).await;
                }
                assert_eq!(conn.ordinary_sends().len(), 1);
                f.assert_send_blocks_clear(&observation).await;
                for late in ["bare", "wrong_send_shape", "release"] {
                    f.control("messages.send", late).await;
                    assert_eq!(conn.ordinary_sends().len(), 1);
                    f.assert_send_blocks_clear(&observation).await;
                }
                assert_eq!(f.count("messages.send"), 1);
                f.core.host().restart_plugin("fixture").await.unwrap();
                until(|| conn.ordinary_sends().is_empty()).await;
                assert!(!review.can_clear());
                f.core.shutdown().await;
            }
        }
    }
}

// The normal Rust gates have no SDK/Telethon dependencies. Actions must run
// this explicitly after the locked Telegram venv sync, using its absolute Python
// and the committed native helper path. No synthetic exception substitutes for
// the actual SDK -> Telethon UserMethods -> original MTProtoSender boundary.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires isolated Telegram venv; explicit Actions boundary gate"]
async fn native_sdk_unmarked_send_errors_feed_real_host_reader_and_block_core_until_owned_drain() {
    for variant in ["cancelled", "timeout"] {
        for typed in [false, true] {
            let f = Fixture::new(&format!("native_{variant}")).await;
            let review = f.review().await;
            let observation = review.origin.observation.clone();
            let conn = review.origin.connection.upgrade().unwrap();
            let send = f.begin_send(typed, "messages.send");
            let error = tokio::time::timeout(Duration::from_secs(10), send)
                .await
                .unwrap()
                .unwrap()
                .unwrap_err();
            assert_eq!(
                error.error_code(),
                Some(if variant == "cancelled" {
                    ErrorCode::Cancelled
                } else {
                    ErrorCode::Timeout
                })
            );
            // The bridge asserts it emitted the actual SDK frame only after
            // sender.send published the original request and its real sender
            // response remained held. Its task/transport live in this same
            // Host-owned process through every assertion and late frame.
            assert_eq!(f.count("native_sender_held"), 1);
            assert_eq!(conn.ordinary_sends().len(), 1);
            f.assert_send_blocks_clear(&observation).await;
            for late in ["bare", "wrong_send_shape", "release"] {
                f.control("messages.send", late).await;
                assert_eq!(conn.ordinary_sends().len(), 1);
                f.assert_send_blocks_clear(&observation).await;
            }
            f.core.host().restart_plugin("fixture").await.unwrap();
            until(|| conn.ordinary_sends().is_empty()).await;
            assert!(!review.can_clear());
            assert_eq!(f.count("messages.send"), 1);
            f.core.shutdown().await;
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn original_read_cancellation_and_idle_expiry_revoke_without_final_or_status_poll() {
    let f = Fixture::new("valid").await;
    let review = f.review().await;
    let guard = f.guard(&review).await;
    review.original_cancel.cancel();
    assert!(!review.can_clear());
    assert!(
        f.core
            .host()
            .clear_original_history(
                review,
                CancellationToken::new(),
                Arc::new(()),
                Arc::new(()),
                guard
            )
            .await
            .is_err()
    );
    assert_eq!(f.count("chats.clear_history"), 0);
    let origin = f.origin().await.unwrap();
    let conn = origin.connection.upgrade().unwrap();
    let expires = Instant::now() + Duration::from_secs(1);
    let review = f
        .complete(
            "chats.get",
            f.core.host().review_clear_history(
                &origin,
                CancellationToken::new(),
                Arc::new(()),
                expires,
            ),
        )
        .await
        .unwrap();
    let id = review.lineage.id;
    assert_eq!(review.expires_at(), expires);
    assert!(conn.clear_reads().contains_key(&id));
    assert!(
        f.core
            .host()
            .test_registry()
            .clear_admissions
            .0
            .lock()
            .unwrap()
            .get(&("fixture".into(), "owner".into()))
            .is_some_and(|admission| !admission.is_cancelled())
    );
    // The original lineage and admission have separate autonomous deadline
    // tasks. Observe both completions before asserting their final state;
    // lineage removal alone does not mean the admission task has been polled.
    // Neither observation nor can_clear() performs expiry cleanup.
    until(|| {
        !conn.clear_reads().contains_key(&id)
            && review.lineage.collision.is_cancelled()
            && f.core
                .host()
                .test_registry()
                .clear_admissions
                .0
                .lock()
                .unwrap()
                .get(&("fixture".into(), "owner".into()))
                .is_none()
    })
    .await;
    assert!(Instant::now() >= expires);
    assert!(!review.can_clear());
    assert!(review.lineage.collision.is_cancelled());
    assert!(
        f.core
            .host()
            .test_registry()
            .clear_admissions
            .0
            .lock()
            .unwrap()
            .get(&("fixture".into(), "owner".into()))
            .is_none()
    );
    assert_eq!(f.count("chats.clear_history"), 0);
    f.core.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn noncanonical_raw_send_alias_cannot_choose_another_fence_for_the_reviewed_chat() {
    let f = Fixture::new("valid").await;
    let review = f.review().await;
    for alias in ["-042", " -42", "-42.0", "@synthetic", "local:-42"] {
        assert!(
            f.core
                .host()
                .call_raw(
                    "fixture",
                    "messages.send",
                    json!({"account_id":"owner","chat_id":alias,"text":"synthetic"}),
                    None
                )
                .await
                .is_err()
        );
    }
    assert_eq!(f.count("messages.send"), 0);
    assert!(review.can_clear());
    f.core.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn delayed_original_read_cannot_issue_after_newer_valid_equal_or_new_boundary_getter() {
    for action in ["release", "new_boundary"] {
        let f = Fixture::new("valid").await;
        let origin = f.origin().await.unwrap();
        let conn = origin.connection.upgrade().unwrap();
        let core = f.core.clone();
        let old = tokio::spawn(async move {
            core.host()
                .review_clear_history(&origin, CancellationToken::new(), Arc::new(()), deadline())
                .await
        });
        until(|| f.count("chats.get") == 1).await;
        let original_id = *conn.clears().keys().next().unwrap();
        let wire = Arc::new(std::sync::OnceLock::new());
        let observed = wire.clone();
        let core = f.core.clone();
        let replacement = tokio::spawn(async move {
            core.host()
                .call_raw_tracked(
                    "fixture",
                    "chats.get",
                    json!({"account_id":"owner","chat_id":"-42","topic_id":null}),
                    None,
                    Some(wire),
                )
                .await
        });
        until(|| f.count("chats.get") == 2 && observed.get().is_some()).await;
        f.control_extra(
            "chats.get",
            action,
            json!({"request_id":observed.get().copied().unwrap()}),
        )
        .await;
        let result = replacement.await.unwrap().unwrap();
        assert!(
            result["conversation"]["ext"]["telegram"]
                .get("clear_history")
                .is_none()
        );
        assert!(old.await.unwrap().is_err());
        assert!(conn.clear_reads().get(&original_id).is_none());
        assert_eq!(f.count("chats.clear_history"), 0);
        f.control_extra("chats.get", "release", json!({"request_id":original_id}))
            .await;
        until(|| conn.clears().is_empty()).await;
        assert!(conn.clear_reads().get(&original_id).is_none());
        f.core.shutdown().await;
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unknown_outbox_settled_during_original_native_read_cannot_become_actionable() {
    let f = Fixture::new("valid").await;
    let origin = f.origin().await.unwrap();
    let core = f.core.clone();
    let read = tokio::spawn(async move {
        core.host()
            .review_clear_history(&origin, CancellationToken::new(), Arc::new(()), deadline())
            .await
    });
    until(|| f.count("chats.get") == 1).await;
    f.core
        .ingest()
        .with_ingest(|ingest| {
            ch_db::insert_outbox(
                ingest.db().conn(),
                &ch_db::OutboxRow {
                    account_id: "owner".into(),
                    chat_id: "-42".into(),
                    client_id: "synthetic-unknown".into(),
                    kind: "send_text".into(),
                    method: "messages.send".into(),
                    params: json!({"account_id":"owner","chat_id":"-42","text":"synthetic"}),
                    state: "unknown".into(),
                    ..Default::default()
                },
            )
            .unwrap();
        })
        .await
        .unwrap();
    f.control("chats.get", "release").await;
    assert!(read.await.unwrap().is_err());
    assert_eq!(f.count("chats.clear_history"), 0);
    assert!(
        f.core
            .ingest()
            .with_ingest(|ingest| ch_db::get_outbox_by_client_id(
                ingest.db().conn(),
                "synthetic-unknown"
            )
            .unwrap()
            .is_some())
            .await
            .unwrap()
    );
    f.core.shutdown().await;
}
