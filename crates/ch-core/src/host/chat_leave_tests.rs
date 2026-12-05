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
        fs::write(plugin.join("peer.py"), include_bytes!("chat_leave_peer.py")).unwrap();
        let python = "python3";
        fs::write(plugin.join("plugin.json"),json!({"id":"fixture","name":"Synthetic","version":"0.0.1","api_version":"1.13.0","entry":[python,"-I","./peer.py"],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
        let mut config = CoreConfig::new(dir.path(), Arc::new(MemorySecretStore::new()));
        config.autostart = false;
        config.host.plugin_log_dir = None;
        config.host.timeout_scale = 1.0;
        config.host.shutdown_grace = Duration::from_millis(100);
        config.host.exit_grace = Duration::from_millis(100);
        config
            .host
            .env
            .insert("CH_TEST_LEAVE_MODE".into(), mode.into());
        config.host.env.insert(
            "CH_TEST_LEAVE_LOG".into(),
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
    async fn origin(&self) -> Result<ChatLeaveOrigin, HostError> {
        let storage = self
            .core
            .accounts()
            .storage_observation_for("owner")
            .await
            .unwrap();
        let observation = self
            .core
            .capture_chat_leave_conversation(&storage, "-42")
            .await
            .unwrap();
        self.core
            .host()
            .capture_chat_leave_origin(observation)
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
    async fn review(&self) -> ChatLeaveReview {
        let origin = self.origin().await.unwrap();
        self.complete(
            "chats.get",
            self.core.host().review_chat_leave(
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
    async fn assert_send_blocks_clear(&self, original: &crate::chat_leave::ChatLeaveConversation) {
        assert!(!self.core.chat_leave_is_ready(original).await.unwrap());
        assert!(self.core.admit_chat_leave(original).await.is_err());
        // A fresh review cannot evade the old raw send: no durable outbox row
        // exists in this fixture, so this veto comes from the actual shared fence.
        assert!(
            self.core
                .capture_chat_leave_conversation(original.storage(), "-42")
                .await
                .is_err()
        );
    }
    async fn guard(&self, review: &ChatLeaveReview) -> ChatLeaveGuard {
        self.core
            .admit_chat_leave(&review.origin.observation)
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
        send.try_send(Command::ChatLeave(Box::new(Call {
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
    assert!(
        matches!(receive.await.unwrap(), Err(HostError::PluginNotRunning {
        plugin_id, state: PluginState::Stopped,
    }) if plugin_id == "stopped-fixture")
    );
    assert!(cancel.is_cancelled());
    assert_eq!(queued_drops.load(Ordering::SeqCst), 1);
    // Refusing another queued call cannot settle the original owned writer.
    assert!(conn.leaves().contains_key(&blocked.record.id));
    assert_eq!(blocked.drops.load(Ordering::SeqCst), 0);
    assert!(blocked.bytes.lock().unwrap().is_empty());
    blocked.release.send(()).unwrap();
    assert!(blocked.writer.await.unwrap().is_none());
    assert!(blocked.reply.await.unwrap().is_err());
    until(|| blocked.drops.load(Ordering::SeqCst) == 1).await;
    assert_eq!(f.count("chats.leave"), 0);
    f.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn genuine_read_lineage_exact_four_keys_and_ack_survive_only_as_sealed_evidence() {
    let f = Fixture::new("valid").await;
    let review = f.review().await;
    let guard = f.guard(&review).await;
    assert_eq!(review.kind(), Some("basicGroup"));
    assert_eq!(review.peer_label(), Some("Synthetic group"));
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
    assert_eq!(params.as_object().unwrap().len(), 4);
    assert_eq!(params["delete"], false);
    assert!(params.get("topic_id").is_none());
    assert_eq!(params["review"]["read_id"], original.id);
    let Input::Final { review, guard, .. } = input else {
        unreachable!()
    };
    let guard = Arc::try_unwrap(guard).ok().unwrap();
    let drops = Arc::new(AtomicUsize::new(0));
    let actual: ChatLeaveWorkOwner = Arc::new(Actual(drops.clone()));
    let ack = f
        .complete(
            "chats.leave",
            f.core.host().leave_original_chat(
                review,
                CancellationToken::new(),
                actual,
                Arc::new(()),
                guard,
            ),
        )
        .await
        .unwrap();
    assert!(Arc::ptr_eq(&original, &ack.lineage));
    assert_eq!(ack.expires_at(), original_deadline);
    assert!(ack.is_current());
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
    for mode in ["wrong_read", "bad_kind", "wrong_chat", "missing_metadata"] {
        let f = Fixture::new(mode).await;
        let origin = f.origin().await.unwrap();
        let core = f.core.clone();
        let caller = tokio::spawn(async move {
            core.host()
                .review_chat_leave(&origin, CancellationToken::new(), Arc::new(()), deadline())
                .await
        });
        until(|| f.count("chats.get") == 1).await;
        f.control("chats.get", "release").await;
        // Malformed correlated frames revoke adoption while retaining the actual
        // response holder; process exit is the independent drain boundary.
        assert!(caller.await.unwrap().is_err());
        assert_eq!(f.count("chats.leave"), 0);
        f.core.shutdown().await;
    }
    let f = Fixture::new("unavailable").await;
    let review = f.review().await;
    assert!(!review.can_leave());
    let guard = f.guard(&review).await;
    assert!(
        f.core
            .host()
            .leave_original_chat(
                review,
                CancellationToken::new(),
                Arc::new(()),
                Arc::new(()),
                guard
            )
            .await
            .is_err()
    );
    assert_eq!(f.count("chats.leave"), 0);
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
                .leave_original_chat(
                    review,
                    CancellationToken::new(),
                    Arc::new(()),
                    Arc::new(()),
                    guard
                )
                .await
                .is_err()
        );
        assert_eq!(f.count("chats.leave"), 0);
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
            .leave_original_chat(
                review,
                CancellationToken::new(),
                Arc::new(()),
                Arc::new(()),
                guard
            )
            .await
            .is_err()
    );
    assert_eq!(f.count("chats.leave"), 0);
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
        "wrong_kind",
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
            let actual: ChatLeaveWorkOwner = Arc::new(Actual(drops.clone()));
            let core = f.core.clone();
            let caller = tokio::spawn(async move {
                core.host()
                    .leave_original_chat(
                        review,
                        CancellationToken::new(),
                        actual,
                        Arc::new(()),
                        guard,
                    )
                    .await
            });
            until(|| f.count("chats.leave") == 1).await;
            let record = conn
                .leaves()
                .values()
                .find(|r| r.method == "chats.leave")
                .unwrap()
                .clone();
            if late {
                until(|| caller.is_finished()).await;
            }
            f.control("chats.leave", action).await;
            assert!(caller.await.unwrap().is_err());
            assert_eq!(drops.load(Ordering::SeqCst), 0);
            assert!(Arc::ptr_eq(conn.leaves().get(&record.id).unwrap(), &record));
            assert!(record.lock().input.is_some());
            f.control("chats.leave", "release").await;
            until(|| drops.load(Ordering::SeqCst) == 1).await;
            assert!(!conn.leaves().contains_key(&record.id));
            assert_eq!(f.count("chats.leave"), 1);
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
                .review_chat_leave(&origin, request_cancel, Arc::new(()), expires)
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
        assert_eq!(conn.leaves().len(), 1);
        assert_eq!(f.count("chats.leave"), 0);
        f.control("chats.get", "release").await;
        until(|| conn.leaves().is_empty()).await;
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
    let actual: ChatLeaveWorkOwner = Arc::new(Actual(drops.clone()));
    let (reply_tx, reply) = oneshot::channel();
    let record = Arc::new(Record {
        connection: conn.clone(),
        id,
        method,
        cancel: CancellationToken::new(),
        deadline: expires,
        finished: CancellationToken::new(),
        published: AtomicBool::new(false),
        publication: Mutex::new(()),
        retained: AtomicBool::new(false),
        work: Mutex::new(Work {
            input: Some(input),
            actual: Some(actual.clone()),
            reply: Some(reply_tx),
        }),
    });
    let (pending_tx, _) = oneshot::channel();
    conn.leaves().insert(id, record.clone());
    conn.pending().insert(
        id,
        Pending {
            owner: PendingOwner::default(),
            kind: PendingKind::ChatLeave(record.clone()),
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
    let owned: ChatLeaveWorkOwner = Arc::new((actual, thread));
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
            .leave_admissions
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
            let params: profile::ChatLeaveProfileParams =
                serde_json::from_value(wire["params"].clone()).unwrap();
            assert!(!params.delete);
            let tuple = params.review;
            let response=json!({"jsonrpc":"2.0","id":id,"result":{"chat_leave":{"version":1,"proof_id":tuple.proof_id,"read_id":tuple.read_id}}}).to_string();
            assert!(observe_response(&conn, response.as_bytes()));
            let ack = match blocked.reply.await.unwrap().unwrap() {
                Output::Final(v) => v,
                _ => unreachable!(),
            };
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
        assert_eq!(f.count("chats.leave"), 0);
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
        .leave_admissions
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
    let method = "chats.leave";
    let frame = encode(&Request::new(id, method, params)).unwrap();
    let drops = Arc::new(AtomicUsize::new(0));
    let actual: ChatLeaveWorkOwner = original
        .storage()
        .retain_original_work(Arc::new(Actual(drops.clone())))
        .unwrap();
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
        publication: Mutex::new(()),
        retained: AtomicBool::new(false),
        work: Mutex::new(Work {
            input: Some(input),
            actual: Some(actual.clone()),
            reply: Some(reply),
        }),
    });
    let (pending_tx, _) = oneshot::channel();
    conn.leaves().insert(id, record.clone());
    conn.pending().insert(
        id,
        Pending {
            owner: PendingOwner::default(),
            kind: PendingKind::ChatLeave(record.clone()),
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
    let owned: ChatLeaveWorkOwner = Arc::new((actual, Some(thread)));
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
    let raw=json!({"jsonrpc":"2.0","id":id,"result":{"chat_leave":{"version":1,"proof_id":tuple.proof_id,"read_id":tuple.read_id}}}).to_string();
    assert!(observe_response(&conn, raw.as_bytes()));
    let Output::Final(ack) = receive_reply.await.unwrap().unwrap() else {
        panic!("original final ACK");
    };
    assert!(!record.retain_active());
    record.cancel_if_active();
    assert!(!record.cancel.is_cancelled());
    assert!(ack.is_current());
    drop(ack);
    assert!(record.lock().input.is_none());
    assert_eq!(drops.load(Ordering::SeqCst), 0);
    assert!(witness.upgrade().is_some());
    assert!(f.core.admit_chat_leave(&original).await.is_err());
    assert!(original.storage().original_work_in_use());
    assert!(matches!(
        f.core.accounts().remove("owner").await,
        Err(crate::runtime::RuntimeError::SourceInUse)
    ));
    assert_eq!(drops.load(Ordering::SeqCst), 0);
    release.send(()).unwrap();
    assert!(writer.await.unwrap().is_none());
    until(|| drops.load(Ordering::SeqCst) == 1 && witness.upgrade().is_none()).await;
    assert!(!original.storage().original_work_in_use());
    f.core.accounts().remove("owner").await.unwrap();
    f.core.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn duplicate_alias_cross_family_frame_revokes_all_original_live_and_retained_holders() {
    let f = Fixture::new("valid").await;
    let review = f.review().await;
    let guard = f.guard(&review).await;
    let conn = review.origin.connection.upgrade().unwrap();
    let clear_drops = Arc::new(AtomicUsize::new(0));
    let actual: ChatLeaveWorkOwner = Arc::new(Actual(clear_drops.clone()));
    let core = f.core.clone();
    let clear = tokio::spawn(async move {
        core.host()
            .leave_original_chat(
                review,
                CancellationToken::new(),
                actual,
                Arc::new(()),
                guard,
            )
            .await
    });
    until(|| f.count("chats.leave") == 1).await;
    let original = conn.leaves().values().next().unwrap().clone();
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
        "chats.leave",
        "cross_family",
        json!({"first":original.id,"second":other}),
    )
    .await;
    assert!(join.await.unwrap().is_err());
    assert!(original.lock().input.is_some());
    assert_eq!(clear_drops.load(Ordering::SeqCst), 0);
    assert_eq!(join_drops.load(Ordering::SeqCst), 0);
    f.control("chats.leave", "release").await;
    f.control("group.preview_join_by_link", "release").await;
    until(|| clear_drops.load(Ordering::SeqCst) == 1 && join_drops.load(Ordering::SeqCst) == 1)
        .await;
    assert!(conn.leaves().is_empty());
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
    let actual: ChatLeaveWorkOwner = Arc::new(Actual(drops.clone()));
    let core = f.core.clone();
    let caller = tokio::spawn(async move {
        core.host()
            .leave_original_chat(
                review,
                CancellationToken::new(),
                actual,
                Arc::new(()),
                guard,
            )
            .await
    });
    until(|| f.count("chats.leave") == 1).await;
    let record = conn.leaves().values().next().unwrap().clone();
    caller.abort();
    let _ = caller.await;
    until(|| record.cancel.is_cancelled()).await;
    assert_eq!(drops.load(Ordering::SeqCst), 0);
    assert!(record.lock().input.is_some());
    assert!(Arc::ptr_eq(conn.leaves().get(&record.id).unwrap(), &record));
    f.control("chats.leave", "release").await;
    until(|| drops.load(Ordering::SeqCst) == 1).await;
    assert!(conn.leaves().is_empty());
    assert_eq!(f.count("chats.leave"), 1);
    f.core.shutdown().await;
}
#[test]
fn private_metadata_is_removed_from_broad_read_without_losing_other_ext_namespaces() {
    let mut result = json!({"conversation":{"id":"-42","ext":{"telegram":{"chat_leave":{"proof_id":"private"},"unrelated":1},"other":{"safe":2}}}});
    strip_metadata(&mut result);
    assert!(
        result["conversation"]["ext"]["telegram"]
            .get("chat_leave")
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
    assert!(f.core.admit_chat_leave(&observation).await.is_err());
    f.control("messages.send", "release").await;
    until(|| conn.ordinary_sends().is_empty()).await;
    drop(f.core.admit_chat_leave(&observation).await.unwrap());
    assert_eq!(f.count("messages.send"), 1);
    f.core.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn original_read_cancellation_and_idle_expiry_revoke_without_final_or_status_poll() {
    for expiry in [false, true] {
        let f = Fixture::new("valid").await;
        let origin = f.origin().await.unwrap();
        let conn = origin.connection.upgrade().unwrap();
        let cancel = CancellationToken::new();
        let expires = if expiry {
            Instant::now() + Duration::from_secs(1)
        } else {
            deadline()
        };
        let review = f
            .complete(
                "chats.get",
                f.core
                    .host()
                    .review_chat_leave(&origin, cancel.clone(), Arc::new(()), expires),
            )
            .await
            .unwrap();
        let id = review.lineage.id;
        assert_eq!(review.expires_at(), expires);
        assert!(review.can_leave());
        assert!(!review.admission.is_cancelled());
        if !expiry {
            cancel.cancel();
        }
        until(|| {
            !conn.leave_reads().contains_key(&id)
                && review.lineage.collision.is_cancelled()
                && review.admission.is_cancelled()
        })
        .await;
        assert!(!review.can_leave());
        if expiry {
            assert!(Instant::now() >= expires);
        }
        assert_eq!(f.count("chats.leave"), 0);
        f.core.shutdown().await;
    }
}

fn job() -> (ChatLeaveWorkOwner, Arc<AtomicUsize>) {
    let drops = Arc::new(AtomicUsize::new(0));
    (Arc::new(Actual(drops.clone())), drops)
}
fn read_frame(id: i64) -> Value {
    json!({"jsonrpc":"2.0","id":id,"result":{"conversation":{"id":"-42","kind":"group","title":"Synthetic group","ext":{"telegram":{"chat_leave":{"version":1,"can_leave":true,"kind":"basicGroup","peer_label":"Synthetic group","proof_id":format!("{id:064x}"),"read_id":id}}}}}})
}
struct OriginalWrite {
    record: Arc<Record>,
    reply: oneshot::Receiver<Result<Output, HostError>>,
    actual: ChatLeaveWorkOwner,
    drops: Arc<AtomicUsize>,
    frame: Vec<u8>,
}
fn original_write(origin: &ChatLeaveOrigin) -> OriginalWrite {
    let conn = origin.connection.upgrade().unwrap();
    let id = NEXT_REQUEST_ID.fetch_add(1, Ordering::Relaxed);
    let expires = deadline();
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
        work: Mutex::new(Work {
            input: Some(Input::read(
                origin,
                expires,
                conn.registry
                    .upgrade()
                    .unwrap()
                    .leave_admissions
                    .revoke(origin.plugin(), Some(origin.account_id())),
            )),
            actual: Some(actual.clone()),
            reply: Some(reply),
        }),
    });
    let (pending_tx, _) = oneshot::channel();
    conn.leaves().insert(id, record.clone());
    conn.pending().insert(
        id,
        Pending {
            owner: PendingOwner::default(),
            kind: PendingKind::ChatLeave(record.clone()),
            method: METHODS[0],
            deadline: expires,
            timeout: Duration::from_secs(60),
            reply: pending_tx,
            _done: None,
        },
    );
    let frame = encode(&Request::new(
        id,
        METHODS[0],
        json!({"account_id":"owner","chat_id":"-42"}),
    ))
    .unwrap();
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
    let origin = f.origin().await.unwrap();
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
    assert!(!record.retain_active());
    record.cancel_if_active();
    assert!(!record.cancel.is_cancelled());
    assert!(read.can_leave());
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
        let origin = f.origin().await.unwrap();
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
            json!({"jsonrpc":"2.0","id":record.id,"result":{"conversation":{},"extra":true}})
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

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn four_retained_original_reads_block_other_families_and_original_account_removal() {
    let f = Fixture::new("valid").await;
    let mut tasks = Vec::new();
    let mut counters = Vec::new();
    let mut conn = None;
    for number in 1..=4 {
        let origin = f.origin().await.unwrap();
        conn = Some(origin.connection.upgrade().unwrap());
        let (actual, drops) = job();
        counters.push(drops);
        let core = f.core.clone();
        let caller = tokio::spawn(async move {
            core.host()
                .review_chat_leave(&origin, CancellationToken::new(), actual, deadline())
                .await
        });
        until(|| f.count("chats.get") == number).await;
        tasks.push(caller);
    }
    let conn = conn.unwrap();
    let original_ids: Vec<_> = conn.leaves().keys().copied().collect();
    assert_eq!(original_ids.len(), 4);
    let origin = f.origin().await.unwrap();
    let (actual, fifth) = job();
    assert!(
        f.core
            .host()
            .review_chat_leave(&origin, CancellationToken::new(), actual, deadline())
            .await
            .is_err()
    );
    until(|| fifth.load(Ordering::SeqCst) == 1).await;
    assert_eq!(f.count("chats.get"), 4);
    let storage = f
        .core
        .accounts()
        .storage_observation_for("owner")
        .await
        .unwrap();
    let joined = f
        .core
        .host()
        .capture_group_join_origin(storage)
        .await
        .unwrap();
    assert!(
        f.core
            .host()
            .preview_group_join(
                &joined,
                ch_protocol::group_join::GroupPreviewJoinByLinkParams {
                    account_id: "owner".into(),
                    link: "https://t.me/+SyntheticPrivateBearer".into()
                },
                CancellationToken::new(),
                Arc::new(()),
                deadline()
            )
            .await
            .is_err()
    );
    assert_eq!(f.count("group.preview_join_by_link"), 0);
    for task in tasks {
        assert!(task.await.unwrap().is_err());
    }
    assert!(
        counters
            .iter()
            .all(|count| count.load(Ordering::SeqCst) == 0)
    );
    assert!(matches!(
        f.core.accounts().remove("owner").await,
        Err(crate::runtime::RuntimeError::SourceInUse)
    ));
    assert!(
        counters
            .iter()
            .all(|count| count.load(Ordering::SeqCst) == 0)
    );
    for id in original_ids {
        f.control_extra("chats.get", "release", json!({"request_id":id}))
            .await;
    }
    until(|| {
        counters
            .iter()
            .all(|count| count.load(Ordering::SeqCst) == 1)
    })
    .await;
    assert!(conn.leaves().is_empty());
    f.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn acknowledged_leave_revalidation_preserves_cached_conversation_messages_and_files() {
    let f = Fixture::new("valid").await;
    let before = f
        .core
        .ingest()
        .with_ingest(|ingest| {
            let conversation = ch_db::get_conversation(ingest.db().conn(), "owner", "-42")
                .unwrap()
                .unwrap();
            let mut message = ch_db::MessageRow {
                conversation_id: conversation.id,
                message_id: "7".into(),
                direction: "in".into(),
                sent_at: 1,
                text: Some("Retain cached history".into()),
                ..Default::default()
            };
            message.id = ch_db::insert_message(ingest.db().conn(), &message).unwrap();
            (conversation, message)
        })
        .await
        .unwrap();
    let storage = f
        .core
        .accounts()
        .storage_observation_for("owner")
        .await
        .unwrap();
    let cached_file = storage.namespace().join("retained-test-file");
    fs::write(&cached_file, b"retained cache bytes").unwrap();
    let review = f.review().await;
    let guard = f.guard(&review).await;
    let ack = f
        .complete(
            "chats.leave",
            f.core.host().leave_original_chat(
                review,
                CancellationToken::new(),
                Arc::new(()),
                Arc::new(()),
                guard,
            ),
        )
        .await
        .unwrap();
    f.core
        .complete_chat_leave_ack(ack, Arc::new(|| true))
        .await
        .unwrap();
    let after = f
        .core
        .ingest()
        .with_ingest(|ingest| {
            let conversation = ch_db::get_conversation(ingest.db().conn(), "owner", "-42")
                .unwrap()
                .unwrap();
            let message = ch_db::get_message(ingest.db().conn(), conversation.id, "7")
                .unwrap()
                .unwrap();
            (conversation, message)
        })
        .await
        .unwrap();
    assert_eq!(before, after);
    assert_eq!(fs::read(cached_file).unwrap(), b"retained cache bytes");
    assert_eq!(f.count("chats.leave"), 1);
    f.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn original_negotiation_a_b_a_and_generic_leave_never_adopt_an_old_review() {
    let f = Fixture::new("valid").await;
    let review = f.review().await;
    let original = f.core.host().plugin("fixture").unwrap().state;
    let PluginState::Running {
        api_version,
        plugin_version,
        capabilities,
    } = original.clone()
    else {
        panic!("running original");
    };
    let mut replacement = (*capabilities).clone();
    replacement
        .0
        .insert("chat.leave".into(), ch_protocol::Flag::Bool(false));
    let registry = f.core.host().test_registry();
    registry.set_plugin_state(
        "fixture",
        PluginState::Running {
            api_version,
            plugin_version,
            capabilities: Arc::new(replacement),
        },
    );
    registry.set_plugin_state("fixture", original);
    assert!(!review.can_leave());
    let raw = f
        .core
        .host()
        .call_raw(
            "fixture",
            "chats.leave",
            json!({"account_id":"owner","chat_id":"-42","delete":false}),
            None,
        )
        .await
        .unwrap_err();
    assert_eq!(raw.error_code(), Some(ErrorCode::NotSupported));
    assert_eq!(f.count("chats.leave"), 0);
    f.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn original_closed_error_drain_releases_work_without_minting_ack_or_adopting_late_success() {
    for action in ["cancelled", "timeout", "network"] {
        let f = Fixture::new("valid").await;
        let review = f.review().await;
        let conn = review.origin.connection.upgrade().unwrap();
        let guard = f.guard(&review).await;
        let (actual, drops) = job();
        let core = f.core.clone();
        let caller = tokio::spawn(async move {
            core.host()
                .leave_original_chat(
                    review,
                    CancellationToken::new(),
                    actual,
                    Arc::new(()),
                    guard,
                )
                .await
        });
        until(|| f.count("chats.leave") == 1).await;
        f.control("chats.leave", action).await;
        assert!(caller.await.unwrap().is_err());
        until(|| drops.load(Ordering::SeqCst) == 1).await;
        assert!(conn.leaves().is_empty());
        f.control("chats.leave", "release").await;
        assert!(conn.leaves().is_empty());
        assert_eq!(f.count("chats.leave"), 1);
        f.core.shutdown().await;
    }
}
