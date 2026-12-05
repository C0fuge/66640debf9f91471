//! Cloud-only isolated App/Core/Host source regressions; no local execution.
use super::*;
use ch_core::{
    host::MemorySecretStore,
    runtime::{CoreConfig, NewAccount, SpecDefaults},
};
use ch_db::{ConversationRow, MessageRow};
use std::{
    fs,
    sync::{
        Condvar,
        atomic::{AtomicUsize, Ordering},
    },
};
use tokio::sync::Notify;

struct Fixture {
    app: Arc<App>,
}
fn thread() -> Thread {
    Thread {
        account_id: "owner".into(),
        chat_id: "-42".into(),
        topic_id: None,
    }
}
async fn until(test: impl Fn() -> bool) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while !test() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
}
impl Fixture {
    async fn new(mode: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let plugin = dir.path().join("plugins/fixture");
        fs::create_dir_all(&plugin).unwrap();
        fs::write(
            plugin.join("peer.py"),
            include_bytes!("../../ch-core/src/host/clear_history_peer.py"),
        )
        .unwrap();
        fs::write(plugin.join("plugin.json"),json!({"id":"fixture","name":"Synthetic","version":"0.0.1","api_version":"1.11.0","entry":["python3","-I","./peer.py"],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
        let mut config = CoreConfig::new(dir.path(), Arc::new(MemorySecretStore::new()));
        config.autostart = false;
        config.host.plugin_log_dir = None;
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
        for key in [
            "CH_DATA_DIR",
            "HOME",
            "XDG_CONFIG_HOME",
            "XDG_DATA_HOME",
            "XDG_CACHE_HOME",
            "XDG_STATE_HOME",
            "XDG_RUNTIME_DIR",
        ] {
            let p = dir.path().join(key);
            fs::create_dir_all(&p).unwrap();
            config
                .host
                .env
                .insert(key.into(), p.to_string_lossy().into_owned());
        }
        let app = Arc::new(App::open(config, Some(dir)).await.unwrap());
        app.core.accounts().set_spec_defaults(SpecDefaults {
            ghost: true,
            ..Default::default()
        });
        app.core
            .accounts()
            .add(
                NewAccount::new("fixture")
                    .id("owner")
                    .label("Synthetic account")
                    .no_start(),
            )
            .await
            .unwrap();
        app.core.accounts().start("owner").await.unwrap();
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if app
                    .core
                    .accounts()
                    .storage_observation_for("owner")
                    .await
                    .unwrap()
                    .owner()
                    .me_user_id
                    .as_deref()
                    == Some("1")
                {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        app.core
            .ingest()
            .with_ingest(|ingest| {
                let chat = ch_db::insert_conversation(
                    ingest.db().conn(),
                    &ConversationRow {
                        account_id: "owner".into(),
                        chat_id: "-42".into(),
                        kind: "group".into(),
                        title: Some("Synthetic group".into()),
                        ..Default::default()
                    },
                )
                .unwrap();
                for id in ["1", "10", "11"] {
                    ch_db::insert_message(
                        ingest.db().conn(),
                        &MessageRow {
                            conversation_id: chat,
                            message_id: id.into(),
                            direction: "in".into(),
                            text: Some("Synthetic retained fixture".into()),
                            ..Default::default()
                        },
                    )
                    .unwrap();
                }
                ch_db::insert_message(
                    ingest.db().conn(),
                    &MessageRow {
                        conversation_id: chat,
                        message_id: "2".into(),
                        direction: "out".into(),
                        is_scheduled: true,
                        ..Default::default()
                    },
                )
                .unwrap();
            })
            .await
            .unwrap();
        Self { app }
    }
    fn count(&self, method: &str) -> usize {
        fs::read_to_string(self.app.core.data_dir().join("events.jsonl"))
            .unwrap_or_default()
            .lines()
            .filter_map(|s| serde_json::from_str::<Value>(s).ok())
            .filter(|v| v["method"] == method)
            .count()
    }
    async fn control(&self, phase: &str, action: &str) {
        self.app.core.host().call_raw("fixture","chats.get",json!({"account_id":"fixture-control","chat_id":"-42","fixture_setup":true,"phase":phase,"action":action}),None).await.unwrap();
    }
    async fn call(&self, method: &str, params: Value) -> Value {
        self.app
            .clear_history_request(json!({"method":method,"params":params}).to_string())
            .await
    }
    async fn review(&self) -> Value {
        let before = self.count("chats.get");
        let (reply, ()) = tokio::join!(
            self.call("reviewClearHistory", json!({"thread":thread()})),
            async {
                until(|| self.count("chats.get") == before + 1).await;
                self.control("chats.get", "release").await;
            }
        );
        assert_eq!(reply["ok"], true, "{reply}");
        reply["value"].clone()
    }
    async fn clear(&self, review: &Value) -> Value {
        let reply = self
            .call(
                "clearHistory",
                json!({"thread":thread(),"context":review["context"]}),
            )
            .await;
        assert_eq!(reply["ok"], true, "{reply}");
        reply["value"].clone()
    }
    async fn settled(&self, id: &Value) -> Value {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let reply = self.call("clearHistoryStatus", json!({"attempt":id})).await;
                assert_eq!(reply["ok"], true, "{reply}");
                if reply["value"]["status"] != "pending" {
                    break reply["value"].clone();
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap()
    }
    async fn durable(&self) -> (i64, Vec<String>) {
        self.app.read(|db| {let chat=ch_db::get_conversation(db.conn(),"owner","-42")?.unwrap();let generation=ch_db::history_generation(db.conn(),chat.id)?.generation;let mut stmt=db.conn().prepare("SELECT message_id FROM message WHERE conversation_id=?1 ORDER BY message_id").map_err(ch_db::Error::from)?;let ids=stmt.query_map([chat.id],|r|r.get(0)).map_err(ch_db::Error::from)?.collect::<std::result::Result<Vec<String>,_>>().map_err(ch_db::Error::from)?;Ok((generation,ids))}).await.unwrap()
    }
}
#[test]
fn exact_closed_raw_contracts_reject_renderer_authority_duplicates_aliases_and_missing_null() {
    let good = json!({"method":"reviewClearHistory","params":{"thread":thread()}}).to_string();
    assert!(crate::wire::parse_clear_history(&good).is_ok());
    let clear =
        json!({"method":"clearHistory","params":{"thread":thread(),"context":"a".repeat(32)}});
    assert!(crate::wire::parse_clear_history(&clear.to_string()).is_ok());
    let status = json!({"method":"clearHistoryStatus","params":{"attempt":"a".repeat(32)}});
    assert!(crate::wire::parse_clear_history(&status.to_string()).is_ok());
    for key in [
        "boundaryId",
        "proof_id",
        "read_id",
        "pluginId",
        "confirmed",
        "revoke",
        "retry",
        "force",
    ] {
        let mut value = clear.clone();
        value["params"][key] = json!(true);
        assert!(crate::wire::parse_clear_history(&value.to_string()).is_err());
    }
    for raw in [
        good.replace(
            "\"accountId\":\"owner\"",
            "\"accountId\":\"foreign\",\"accountId\":\"owner\"",
        ),
        good.replace(
            "\"accountId\":\"owner\"",
            "\"accountId\":\"foreign\",\"account\\u0049d\":\"owner\"",
        ),
        good.replace(
            "\"method\":",
            "\"method\":\"clearHistoryStatus\",\"method\":",
        ),
        good.replace(",\"topicId\":null", ""),
        good.replace("\"topicId\":null", "\"topicId\":\"1\""),
    ] {
        assert!(crate::wire::parse_clear_history(&raw).is_err(), "{raw}");
        let frame = format!(r#"{{"id":"one","request":{raw}}}"#);
        assert!(!crate::wire::valid_clear_history_transport_frame(&frame));
    }
    let duplicate = r#"{"id":"one","request":{"method":"inventory","method":"reviewClearHistory","params":{"thread":{"accountId":"owner","chatId":"-42","topicId":null}}}}"#;
    assert!(!crate::wire::valid_clear_history_transport_frame(duplicate));
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn original_exact_tuple_is_one_use_and_only_sealed_ack_plus_transaction_acknowledges() {
    let f = Fixture::new("valid").await;
    let review = f.review().await;
    assert_eq!(review.as_object().unwrap().len(), 7);
    assert_eq!(review["canClear"], true);
    assert_eq!(review["boundaryId"], "10");
    assert_eq!(review["kind"], "basicGroup");
    assert!(!review.to_string().contains("proof_id"));
    let original_deadline = f.app.chat_flags.state().clear_reviews
        [review["context"].as_str().unwrap()]
    .watch
    .expires;
    let receipt = f.clear(&review).await;
    assert_eq!(receipt.as_object().unwrap().len(), 3);
    assert_eq!(receipt["status"], "pending");
    assert_eq!(
        f.app.chat_flags.state().clear_receipts[receipt["attempt"].as_str().unwrap()]
            .watch
            .expires,
        original_deadline
    );
    until(|| f.count("chats.clear_history") == 1).await;
    assert!(
        f.app.action_lock(&thread()).await.is_err(),
        "same actual whole-thread coordinator remains held"
    );
    assert!(f.app.core.host().call_raw("fixture","messages.forward",json!({"account_id":"owner","from_chat_id":"-43","to_chat_id":"-42","message_ids":["1"]}),None).await.is_err(),"same actual canonical send fence");
    assert_eq!(f.count("messages.forward"), 0);
    f.control("chats.clear_history", "release").await;
    let settled = f.settled(&receipt["attempt"]).await;
    assert_eq!(settled["status"], "acknowledged");
    assert_eq!(settled["attempt"], receipt["attempt"]);
    assert_eq!(f.durable().await, (1, vec!["11".into(), "2".into()]));
    assert_eq!(
        f.call(
            "clearHistory",
            json!({"thread":thread(),"context":review["context"]})
        )
        .await["ok"],
        false
    );
    assert_eq!(f.count("chats.clear_history"), 1);
    let before = f.count("chats.get");
    for _ in 0..3 {
        assert_eq!(
            f.call("clearHistoryStatus", json!({"attempt":receipt["attempt"]}))
                .await["value"]["status"],
            "acknowledged"
        );
    }
    assert_eq!(f.count("chats.get"), before);
    f.app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn unavailable_original_review_has_all_required_nulls_and_no_context() {
    let f = Fixture::new("unavailable").await;
    let review = f.review().await;
    assert_eq!(
        review,
        json!({"thread":thread(),"accountLabel":"Synthetic account","peerLabel":null,"kind":null,"boundaryId":null,"context":null,"canClear":false})
    );
    assert!(f.app.chat_flags.state().clear_reviews.is_empty());
    f.app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn direct_failed_equal_and_new_boundary_getters_kill_old_original_proof_without_delete() {
    for action in ["failed", "release", "new_boundary"] {
        let f = Fixture::new("valid").await;
        let review = f.review().await;
        if action == "failed" {
            assert!(
                f.app
                    .core
                    .host()
                    .call_raw("fixture", "chats.get", json!({"account_id":"owner"}), None)
                    .await
                    .is_err()
            );
        } else {
            let before = f.count("chats.get");
            let (reply, ()) = tokio::join!(
                f.app.core.host().call_raw(
                    "fixture",
                    "chats.get",
                    json!({"account_id":"owner","chat_id":"-42","topic_id":null}),
                    None
                ),
                async {
                    until(|| f.count("chats.get") == before + 1).await;
                    f.control("chats.get", action).await;
                }
            );
            assert!(reply.is_ok());
        }
        assert_eq!(
            f.call(
                "clearHistory",
                json!({"thread":thread(),"context":review["context"]})
            )
            .await["ok"],
            false
        );
        assert_eq!(f.count("chats.clear_history"), 0);
        f.app.shutdown().await;
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn failed_sibling_and_raw_alias_scopes_revoke_before_validation_with_no_remote_work() {
    for raw in [
        r#"{"method":"refreshChatFlags","params":{"thread":{"accountId":"owner","chatId":"-42","topicId":null},"extra":true}}"#,
        r#"{"method":"refreshChatFlags","params":{"thread":{"accountId":"owner","account\u0049d":"foreign","chatId":"-42","topicId":null}}}"#,
    ] {
        let f = Fixture::new("valid").await;
        let review = f.review().await;
        let before = f.count("chats.get");
        assert_eq!(f.app.request_raw(raw.into()).await["ok"], false);
        assert_eq!(
            f.call(
                "clearHistory",
                json!({"thread":thread(),"context":review["context"]})
            )
            .await["ok"],
            false
        );
        assert_eq!(f.count("chats.get"), before);
        assert_eq!(f.count("chats.clear_history"), 0);
        f.app.shutdown().await;
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn malformed_ack_and_post_ack_local_failure_stay_unknown_without_watermark_or_replay() {
    for malformed in [false, true] {
        let f = Fixture::new("valid").await;
        if !malformed {
            f.app.core.ingest().with_ingest(|ingest|ingest.db().conn().execute_batch("CREATE TRIGGER reject_clear BEFORE DELETE ON message BEGIN SELECT RAISE(ABORT,'synthetic local failure'); END").unwrap()).await.unwrap();
        }
        let review = f.review().await;
        let pending = f.clear(&review).await;
        until(|| f.count("chats.clear_history") == 1).await;
        f.control(
            "chats.clear_history",
            if malformed { "bare" } else { "release" },
        )
        .await;
        let receipt = f.settled(&pending["attempt"]).await;
        assert_eq!(receipt["status"], "unknown");
        assert_eq!(f.durable().await.0, 0);
        assert_eq!(f.durable().await.1.len(), 4);
        let before = f.count("chats.get");
        for _ in 0..3 {
            assert_eq!(
                f.call("clearHistoryStatus", json!({"attempt":receipt["attempt"]}))
                    .await["value"]["status"],
                "unknown"
            );
        }
        assert_eq!(f.count("chats.get"), before);
        assert_eq!(f.count("chats.clear_history"), 1);
        f.app.chat_flags.invalidate_clear_account(Some("owner"));
        assert_eq!(
            f.call("clearHistoryStatus", json!({"attempt":receipt["attempt"]}))
                .await["value"]["status"],
            "unknown"
        );
        f.app.shutdown().await;
    }
}
#[derive(Default)]
struct Gate {
    entered: AtomicUsize,
    wake: Notify,
    open: Mutex<bool>,
    release: Condvar,
}
impl Gate {
    fn hold(&self) {
        self.entered.fetch_add(1, Ordering::SeqCst);
        self.wake.notify_waiters();
        let mut open = self.open.lock().unwrap();
        while !*open {
            open = self.release.wait(open).unwrap();
        }
    }
    fn release(&self) {
        *self.open.lock().unwrap() = true;
        self.release.notify_all();
    }
}
struct Release(Arc<Gate>);
impl Drop for Release {
    fn drop(&mut self) {
        self.0.release();
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn original_a0_watch_exists_before_blocked_capture_and_idle_expiry_needs_no_next_call() {
    let f = Fixture::new("valid").await;
    let gate = Arc::new(Gate::default());
    let _release = Release(gate.clone());
    let held = gate.clone();
    let core = f.app.core.clone();
    let writer = tokio::spawn(async move {
        core.ingest()
            .with_ingest(move |_| held.hold())
            .await
            .unwrap();
    });
    until(|| gate.entered.load(Ordering::SeqCst) == 1).await;
    let app = f.app.clone();
    let outer = tokio::spawn(async move {
        app.clear_history_request(
            json!({"method":"reviewClearHistory","params":{"thread":thread()}}).to_string(),
        )
        .await
    });
    until(|| f.app.chat_flags.state().clear_watches.len() == 1).await;
    {
        let mut state = f.app.chat_flags.state();
        let watch = state.clear_watches.values_mut().next().unwrap();
        assert!(watch.expires.saturating_duration_since(Instant::now()) <= TTL);
        watch.expires = Instant::now();
    }
    f.app.chat_flags.invite_wake.notify_one();
    until(|| f.app.chat_flags.state().clear_watches.is_empty()).await;
    assert_eq!(
        f.app.chat_flags.slots.available_permits(),
        3,
        "expiry does not release held original writer/account lane"
    );
    assert!(f.app.chat_flags.state().accounts.contains("owner"));
    let response = outer.await.unwrap();
    assert_eq!(response["value"]["canClear"], false);
    gate.release();
    writer.await.unwrap();
    until(|| f.app.chat_flags.slots.available_permits() == 4).await;
    assert_eq!(f.count("chats.get"), 0);
    f.app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn lost_final_caller_and_held_original_db_worker_keep_charges_until_settlement() {
    let f = Fixture::new("valid").await;
    let review = f.review().await;
    let caller = CancellationToken::new();
    let gate = Arc::new(Gate::default());
    let _release = Release(gate.clone());
    let held = gate.clone();
    let checks = AtomicUsize::new(0);
    *f.app.chat_flags.clear_adopt.lock().unwrap() = Some(Arc::new(move || {
        // Core checks adoption once before binding, then inside the actual
        // with_ingest worker before its transaction. Hold that SAME worker;
        // cancelling immediately after remote release can precede its creation.
        if checks.fetch_add(1, Ordering::SeqCst) == 1 {
            held.hold();
        }
        true
    }));
    let pending=f.app.clear_history_request_with_liveness(&json!({"method":"clearHistory","params":{"thread":thread(),"context":review["context"]}}).to_string(),caller.clone()).await["value"].clone();
    until(|| f.count("chats.clear_history") == 1).await;
    f.control("chats.clear_history", "release").await;
    until(|| gate.entered.load(Ordering::SeqCst) == 1).await;
    caller.cancel();
    f.app.chat_flags.invite_wake.notify_one();
    assert_eq!(f.settled(&pending["attempt"]).await["status"], "unknown");
    assert_eq!(f.app.chat_flags.slots.available_permits(), 3);
    assert!(f.app.chat_flags.state().accounts.contains("owner"));
    assert!(f.app.action_lock(&thread()).await.is_err());
    gate.release();
    until(|| f.app.chat_flags.slots.available_permits() == 4).await;
    assert_eq!(f.durable().await.0, 0);
    assert_eq!(f.count("chats.clear_history"), 1);
    assert_eq!(f.settled(&pending["attempt"]).await["status"], "unknown");
    f.app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn shared_combined64_receipts_and_actual4_lanes_never_evict_live_uncertain_work() {
    let f = Fixture::new("valid").await;
    {
        let mut state = f.app.chat_flags.state();
        for index in 0..LIMIT {
            let id = format!("{index:032x}");
            state.clear_receipts.insert(
                id,
                Receipt {
                    thread: thread(),
                    status: if index % 2 == 0 {
                        Status::Pending
                    } else {
                        Status::Unknown
                    },
                    watch: Watch {
                        account: "owner".into(),
                        thread: thread(),
                        expires: Instant::now() + TTL,
                        caller: CancellationToken::new(),
                        cancel: CancellationToken::new(),
                        extra: Vec::new(),
                    },
                    _account_label: "Synthetic account".into(),
                    _peer_label: "Synthetic group".into(),
                },
            );
        }
        assert_eq!(state.group_proof_count(), LIMIT);
    }
    assert_eq!(
        f.call("reviewClearHistory", json!({"thread":thread()}))
            .await["ok"],
        false
    );
    assert_eq!(f.app.chat_flags.state().clear_receipts.len(), LIMIT);
    assert_eq!(f.count("chats.get"), 0);
    f.app.shutdown().await;
    let f = Fixture::new("valid").await;
    let reviewed = f.review().await;
    let permits = f
        .app
        .chat_flags
        .slots
        .clone()
        .acquire_many_owned(4)
        .await
        .unwrap();
    assert_eq!(
        f.call(
            "clearHistory",
            json!({"thread":thread(),"context":reviewed["context"]})
        )
        .await["ok"],
        false
    );
    assert!(f.app.chat_flags.state().clear_reviews.is_empty());
    assert_eq!(f.count("chats.clear_history"), 0);
    assert_eq!(f.app.chat_flags.slots.available_permits(), 0);
    drop(permits);
    f.app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn socket_and_tauri_use_identical_closed_operations_and_status_is_retained_read_only() {
    use crate::development_transport::{Operations, dispatch_frames_admitted};
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;
    async fn reply(
        socket: &mut tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
        >,
        id: &str,
    ) -> Value {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let next = socket.next().await.unwrap().unwrap();
                let value: Value = serde_json::from_str(next.to_text().unwrap()).unwrap();
                if value["id"] == id {
                    break value["reply"].clone();
                }
            }
        })
        .await
        .unwrap()
    }
    let f = Fixture::new("valid").await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let app = f.app.clone();
    let admission = app.clone();
    let receiver = app.subscribe();
    let operations = Operations::new();
    let running = operations.clone();
    let server = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let ws = tokio_tungstenite::accept_async(socket).await.unwrap();
        dispatch_frames_admitted(
            ws,
            receiver,
            running,
            move |raw,previous| admission.admit_transport_frame_reused(raw,previous),
            move |request, caller, admission| {
                let app = app.clone();
                async move { app.request_with_admitted_liveness(request, caller, admission).await }
            },
        )
        .await
        .unwrap();
    });
    let (mut socket, _) = tokio_tungstenite::connect_async(format!("ws://{address}"))
        .await
        .unwrap();
    socket.send(Message::text(json!({"id":"review","request":{"method":"reviewClearHistory","params":{"thread":thread()}}}).to_string())).await.unwrap();
    until(|| f.count("chats.get") == 1).await;
    f.control("chats.get", "release").await;
    let reviewed = reply(&mut socket, "review").await;
    assert_eq!(reviewed["value"].as_object().unwrap().len(), 7);
    assert_eq!(reviewed["value"]["canClear"], true);
    assert_eq!(reviewed["value"]["thread"], json!(thread()));
    socket.send(Message::text(json!({"id":"clear","request":{"method":"clearHistory","params":{"thread":thread(),"context":reviewed["value"]["context"]}}}).to_string())).await.unwrap();
    let pending = reply(&mut socket, "clear").await;
    assert_eq!(pending["value"].as_object().unwrap().len(), 3);
    assert_eq!(pending["value"]["status"], "pending");
    until(|| f.count("chats.clear_history") == 1).await;
    f.control("chats.clear_history", "release").await;
    let settled = f.settled(&pending["value"]["attempt"]).await;
    assert_eq!(settled["status"], "acknowledged");
    let before = f.count("chats.get");
    socket.send(Message::text(json!({"id":"status","request":{"method":"clearHistoryStatus","params":{"attempt":settled["attempt"]}}}).to_string())).await.unwrap();
    assert_eq!(reply(&mut socket, "status").await["value"], settled);
    assert_eq!(f.count("chats.get"), before);
    assert_eq!(f.count("chats.clear_history"), 1);
    // Generic Value seams cannot authorize a renderer's reconstructed tuple.
    assert_eq!(f.app.request(json!({"method":"clearHistory","params":{"thread":thread(),"context":reviewed["value"]["context"]}})).await["ok"],false);
    socket.close(None).await.unwrap();
    server.await.unwrap();
    operations.drain().await;
    f.app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn separate_socket_raw_duplicate_getter_revokes_an_existing_tauri_review_before_map_collapse()
{
    use crate::development_transport::{Operations, dispatch_frames_admitted};
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;
    let f = Fixture::new("valid").await;
    let reviewed = f.review().await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let app = f.app.clone();
    let admission = app.clone();
    let receiver = app.subscribe();
    let server = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let ws = tokio_tungstenite::accept_async(socket).await.unwrap();
        dispatch_frames_admitted(
            ws,
            receiver,
            Operations::new(),
            move |raw,previous| admission.admit_transport_frame_reused(raw,previous),
            move |value, caller, admission| {
                let app = app.clone();
                async move { app.request_with_admitted_liveness(value, caller, admission).await }
            },
        )
        .await
    });
    let (mut socket, _) = tokio_tungstenite::connect_async(format!("ws://{address}"))
        .await
        .unwrap();
    socket.send(Message::text(r#"{"id":"bad","request":{"method":"refreshChatFlags","params":{"thread":{"accountId":"owner","account\u0049d":"foreign","chatId":"-42","topicId":null}}}}"#)).await.unwrap();
    let _ = socket.next().await;
    assert!(server.await.unwrap().is_err());
    assert_eq!(
        f.call(
            "clearHistory",
            json!({"thread":thread(),"context":reviewed["context"]})
        )
        .await["ok"],
        false
    );
    assert_eq!(f.count("chats.clear_history"), 0);
    assert_eq!(f.count("chats.get"), 1);
    f.app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn original_account_replacement_keeps_safe_unknown_receipt_and_cannot_repair_or_replay() {
    let f = Fixture::new("valid").await;
    let review = f.review().await;
    let pending = f.clear(&review).await;
    until(|| f.count("chats.clear_history") == 1).await;
    f.app
        .read(|db| {
            db.conn()
                .execute(
                    "UPDATE account SET created_at=created_at+1 WHERE account_id='owner'",
                    [],
                )
                .map_err(ch_db::Error::from)?;
            Ok(())
        })
        .await
        .unwrap();
    f.control("chats.clear_history", "release").await;
    let receipt = f.settled(&pending["attempt"]).await;
    assert_eq!(receipt["status"], "unknown");
    assert_eq!(receipt["thread"], json!(thread()));
    assert_eq!(receipt.as_object().unwrap().len(), 3);
    assert_eq!(f.durable().await.0, 0);
    let before = f.count("chats.get");
    f.app.chat_flags.invalidate_clear_account(Some("owner"));
    assert_eq!(
        f.call("clearHistoryStatus", json!({"attempt":receipt["attempt"]}))
            .await["value"],
        receipt
    );
    assert_eq!(f.count("chats.get"), before);
    assert_eq!(f.count("chats.clear_history"), 1);
    f.app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn lost_review_waiter_never_releases_same_held_original_read_or_publishes_context() {
    let f = Fixture::new("valid").await;
    let app = f.app.clone();
    let caller = tokio::spawn(async move {
        app.clear_history_request(
            json!({"method":"reviewClearHistory","params":{"thread":thread()}}).to_string(),
        )
        .await
    });
    until(|| f.count("chats.get") == 1).await;
    caller.abort();
    assert!(caller.await.unwrap_err().is_cancelled());
    assert_eq!(f.app.chat_flags.slots.available_permits(), 3);
    assert!(f.app.chat_flags.state().accounts.contains("owner"));
    f.control("chats.get", "release").await;
    until(|| f.app.chat_flags.slots.available_permits() == 4).await;
    assert!(f.app.chat_flags.state().clear_reviews.is_empty());
    assert_eq!(f.count("chats.clear_history"), 0);
    f.app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn owned_plugin_process_loss_keeps_unknown_receipt_readable_after_shutdown_without_replay() {
    let f = Fixture::new("valid").await;
    let review = f.review().await;
    let pending = f.clear(&review).await;
    until(|| f.count("chats.clear_history") == 1).await;
    f.app.core.host().shutdown().await;
    let settled = f.settled(&pending["attempt"]).await;
    assert_eq!(settled["status"], "unknown");
    until(|| f.app.chat_flags.slots.available_permits() == 4).await;
    assert_eq!(f.durable().await.0, 0);
    f.app.shutdown().await;
    assert_eq!(f.call("clearHistoryStatus", json!({"attempt": pending["attempt"]})).await["value"], settled);
    assert_eq!(f.count("chats.clear_history"), 1);
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn existing_cancel_getter_revokes_original_clear_before_failed_actual4_admission() {
    let f = Fixture::new("valid").await;
    let reviewed = f.review().await;
    let held = f.app.chat_flags.slots.clone().acquire_many_owned(4).await.unwrap();
    let result = f.app.request_raw(json!({"method":"refreshChatFlags","params":{"thread":thread()}}).to_string()).await;
    assert_eq!(result["ok"], false);
    assert!(f.app.chat_flags.state().clear_reviews.is_empty(), "Cancel read reaches raw authority revocation before busy settings admission");
    assert_eq!(f.count("chats.get"), 1);
    drop(held);
    assert_eq!(f.call("clearHistory", json!({"thread":thread(),"context":reviewed["context"]})).await["ok"], false);
    assert_eq!(f.count("chats.clear_history"), 0);
    f.app.shutdown().await;
}
