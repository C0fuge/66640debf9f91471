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
use tokio::sync::{Notify, broadcast};

struct Fixture {
    app: Arc<App>,
    plugin_id: &'static str,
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
        let (plugin_id, api) = if mode.starts_with("max-") { ("max", "1.17.0") } else { ("fixture", "1.13.0") };
        let plugin = dir.path().join("plugins").join(plugin_id);
        fs::create_dir_all(&plugin).unwrap();
        fs::write(
            plugin.join("peer.py"),
            include_bytes!("../../ch-core/src/host/chat_leave_peer.py"),
        )
        .unwrap();
        fs::write(plugin.join("plugin.json"),json!({"id":plugin_id,"name":"Synthetic","version":"0.0.1","api_version":api,"entry":["python3","-I","./peer.py"],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
        let mut config = CoreConfig::new(dir.path(), Arc::new(MemorySecretStore::new()));
        config.autostart = false;
        config.host.plugin_log_dir = None;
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
                NewAccount::new(plugin_id)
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
        Self { app, plugin_id }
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
        self.app.core.host().call_raw(self.plugin_id,"chats.get",json!({"account_id":"fixture-control","chat_id":"-42","fixture_setup":true,"phase":phase,"action":action}),None).await.unwrap();
    }
    async fn call(&self, method: &str, params: Value) -> Value {
        self.app
            .request_raw(json!({"method":method,"params":params}).to_string())
            .await
    }
    async fn review(&self) -> Value {
        let before = self.count("chats.get");
        let (reply, ()) = tokio::join!(
            self.call("reviewChatLeave", json!({"thread":thread()})),
            async {
                until(|| self.count("chats.get") == before + 1).await;
                self.control("chats.get", "release").await;
            }
        );
        assert_eq!(reply["ok"], true, "{reply}");
        reply["value"].clone()
    }
    async fn leave(&self, review: &Value) -> Value {
        let reply = self
            .call(
                "leaveChat",
                json!({"thread":thread(),"context":review["context"]}),
            )
            .await;
        assert_eq!(reply["ok"], true, "{reply}");
        reply["value"].clone()
    }
    async fn settled(&self, id: &Value) -> Value {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let reply = self.call("chatLeaveStatus", json!({"attempt":id})).await;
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
    async fn durable(&self) -> Value {
        self.app.read(|db| {
            let chat=ch_db::get_conversation(db.conn(),"owner","-42")?.unwrap();
            let generation=ch_db::history_generation(db.conn(),chat.id)?.generation;
            let mut query=db.conn().prepare("SELECT message_id,text,is_scheduled FROM message WHERE conversation_id=?1 ORDER BY message_id").map_err(ch_db::Error::from)?;
            let rows=query.query_map([chat.id],|r|Ok((r.get::<_,String>(0)?,r.get::<_,Option<String>>(1)?,r.get::<_,bool>(2)?))).map_err(ch_db::Error::from)?.collect::<std::result::Result<Vec<_>,_>>().map_err(ch_db::Error::from)?;
            Ok(json!({"row":chat.id,"birth":chat.created_at,"gone":chat.is_gone,"kind":chat.kind,"generation":generation,"messages":rows}))
        }).await.unwrap()
    }
}
#[test]
fn exact_four_raw_operations_require_closed_whole_thread_and_no_renderer_authority() {
    let review = json!({"method":"reviewChatLeave","params":{"thread":thread()}}).to_string();
    assert!(!crate::wire::valid_chat_leave_transport_frame(
        &json!({"id":"wrapped","request":review}).to_string()
    ));
    let final_request =
        json!({"method":"leaveChat","params":{"thread":thread(),"context":"a".repeat(32)}});
    for value in [
        serde_json::from_str::<Value>(&review).unwrap(),
        final_request.clone(),
        json!({"method":"discardChatLeave","params":{"thread":thread(),"context":"a".repeat(32)}}),
        json!({"method":"chatLeaveStatus","params":{"attempt":"a".repeat(32)}}),
    ] {
        assert!(crate::wire::parse_chat_leave(&value.to_string()).is_ok());
    }
    for key in [
        "delete",
        "confirmed",
        "proof_id",
        "read_id",
        "kind",
        "peerLabel",
        "force",
        "retry",
    ] {
        let mut bad = final_request.clone();
        bad["params"][key] = json!(false);
        assert!(crate::wire::parse_chat_leave(&bad.to_string()).is_err());
    }
    for bad in [
        review.replace(
            "\"accountId\":\"owner\"",
            "\"accountId\":\"foreign\",\"accountId\":\"owner\"",
        ),
        review.replace(
            "\"accountId\":\"owner\"",
            "\"accountId\":\"foreign\",\"account\\u0049d\":\"owner\"",
        ),
        review.replace("\"method\":", "\"method\":\"chatLeaveStatus\",\"method\":"),
        review.replace(",\"topicId\":null", ""),
        review.replace("\"topicId\":null", "\"topicId\":\"9\""),
    ] {
        assert_ne!(bad, review);
        assert!(crate::wire::parse_chat_leave(&bad).is_err(), "{bad}");
        assert!(!crate::wire::valid_chat_leave_transport_frame(&format!(
            r#"{{"id":"one","request":{bad}}}"#
        )));
    }
}
fn notices(receiver: &mut broadcast::Receiver<crate::Invalidation>) -> Vec<(String, String)> {
    let mut result = Vec::new();
    while let Ok(event) = receiver.try_recv() {
        if let crate::Invalidation::ChatInvalidated {
            account_id,
            chat_id,
        } = event
        {
            result.push((account_id, chat_id));
        }
    }
    result
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn max_review_profile_reuses_only_original_max_metadata_and_keeps_cache() {
    let foreign = Fixture::new("max-foreign").await;
    assert_eq!(foreign.review().await["canLeave"], false);
    assert_eq!(foreign.count("chats.leave"), 0);
    foreign.app.shutdown().await;

    let f = Fixture::new("max-valid").await;
    let original = f.durable().await;
    let review = f.review().await;
    assert_eq!(review["canLeave"], true);
    assert_eq!(review["kind"], "basicGroup");
    let receipt = f.leave(&review).await;
    until(|| f.count("chats.leave") == 1).await;
    f.control("chats.leave", "release").await;
    assert_eq!(f.settled(&receipt["attempt"]).await["status"], "acknowledged");
    assert_eq!(f.durable().await, original);
    f.app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn original_review_consumes_once_ack_preserves_all_cached_history_and_real_file_bytes() {
    let f = Fixture::new("valid").await;
    let original = f.durable().await;
    let cache = f.app.core.host().config().cache_dir("owner");
    fs::create_dir_all(&cache).unwrap();
    let cached = cache.join("retained-test-file");
    fs::write(&cached, b"actual retained cache bytes").unwrap();
    let review = f.review().await;
    assert_eq!(review.as_object().unwrap().len(), 6);
    assert_eq!(review["canLeave"], true);
    assert_eq!(review["kind"], "basicGroup");
    assert_eq!(review["peerLabel"], "Synthetic group");
    for secret in ["proof_id", "read_id", "access_hash"] {
        assert!(!review.to_string().contains(secret));
    }
    let deadline = f.app.chat_flags.state().leave_reviews[review["context"].as_str().unwrap()]
        .watch
        .expires;
    let receipt = f.leave(&review).await;
    assert_eq!(receipt.as_object().unwrap().len(), 3);
    assert_eq!(receipt["status"], "pending");
    assert_eq!(
        f.app.chat_flags.state().leave_receipts[receipt["attempt"].as_str().unwrap()]
            .watch
            .expires,
        deadline
    );
    until(|| f.count("chats.leave") == 1).await;
    assert!(f.app.action_lock(&thread()).await.is_err());
    f.control("chats.leave", "release").await;
    assert_eq!(
        f.settled(&receipt["attempt"]).await["status"],
        "acknowledged"
    );
    assert_eq!(f.durable().await, original);
    assert_eq!(fs::read(cached).unwrap(), b"actual retained cache bytes");
    assert_eq!(
        f.call(
            "leaveChat",
            json!({"thread":thread(),"context":review["context"]})
        )
        .await["ok"],
        false
    );
    assert_eq!(f.count("chats.leave"), 1);
    let reads = f.count("chats.get");
    for _ in 0..3 {
        assert_eq!(
            f.call("chatLeaveStatus", json!({"attempt":receipt["attempt"]}))
                .await["value"]["status"],
            "acknowledged"
        );
    }
    assert_eq!(f.count("chats.get"), reads);
    f.app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn unavailable_and_unsupported_reviews_keep_required_nulls_and_never_grant_context() {
    for mode in ["unavailable", "old", "truthy"] {
        let f = Fixture::new(mode).await;
        let view = if mode == "unavailable" {
            f.review().await
        } else {
            f.call("reviewChatLeave", json!({"thread":thread()})).await["value"].clone()
        };
        assert_eq!(
            view,
            json!({"thread":thread(),"accountLabel":"Synthetic account","peerLabel":null,"kind":null,"context":null,"canLeave":false})
        );
        assert!(f.app.chat_flags.state().leave_reviews.is_empty());
        assert_eq!(f.count("chats.leave"), 0);
        f.app.shutdown().await;
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn discard_is_exact_and_pure_late_old_cleanup_cannot_revoke_new_review_or_attempt() {
    let f = Fixture::new("valid").await;
    let old = f.review().await;
    let current = f.review().await;
    let reads = f.count("chats.get");
    let mut first = f.app.subscribe();
    let mut second = f.app.subscribe();
    for _ in 0..2 {
        assert_eq!(
            f.call(
                "discardChatLeave",
                json!({"thread":thread(),"context":old["context"]})
            )
            .await,
            json!({"ok":true,"value":null})
        );
    }
    assert!(
        f.app
            .chat_flags
            .state()
            .leave_reviews
            .contains_key(current["context"].as_str().unwrap())
    );
    assert_eq!(f.call("discardChatLeave",json!({"thread":{"accountId":"owner","chatId":"-43","topicId":null},"context":current["context"]})).await["value"],Value::Null);
    assert!(
        f.app
            .chat_flags
            .state()
            .leave_reviews
            .contains_key(current["context"].as_str().unwrap())
    );
    assert!(notices(&mut first).is_empty());
    assert!(notices(&mut second).is_empty());
    assert_eq!(f.count("chats.get"), reads);
    let receipt = f.leave(&current).await;
    until(|| f.count("chats.leave") == 1).await;
    let _ = notices(&mut first);
    let _ = notices(&mut second);
    assert_eq!(
        f.call(
            "discardChatLeave",
            json!({"thread":thread(),"context":current["context"]})
        )
        .await["value"],
        Value::Null
    );
    assert_eq!(
        f.call("chatLeaveStatus", json!({"attempt":receipt["attempt"]}))
            .await["value"]["status"],
        "pending"
    );
    assert!(notices(&mut first).is_empty());
    assert!(notices(&mut second).is_empty());
    f.control("chats.leave", "release").await;
    assert_eq!(
        f.settled(&receipt["attempt"]).await["status"],
        "acknowledged"
    );
    f.app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn same_actual_admission_notifies_two_subscribers_once_and_second_external_fences_held_read()
{
    let f = Fixture::new("valid").await;
    let mut first = f.app.subscribe();
    let mut second = f.app.subscribe();
    let raw = json!({"method":"reviewChatLeave","params":{"thread":thread()}}).to_string();
    let frame =
        json!({"id":"one","request":serde_json::from_str::<Value>(&raw).unwrap()}).to_string();
    let admission = f.app.admit_transport_frame(&frame);
    let app = f.app.clone();
    let call = tokio::spawn(async move {
        app.request_with_admitted_liveness(Value::String(raw), CancellationToken::new(), admission)
            .await
    });
    until(|| f.count("chats.get") == 1).await;
    f.control("chats.get", "release").await;
    let review = call.await.unwrap();
    assert_eq!(review["value"]["canLeave"], true, "{review}");
    assert_eq!(notices(&mut first), vec![("owner".into(), "-42".into())]);
    assert_eq!(notices(&mut second), vec![("owner".into(), "-42".into())]);
    let previous = f.count("chats.get");
    let app = f.app.clone();
    let call = tokio::spawn(async move {
        app.chat_leave_request(
            json!({"method":"reviewChatLeave","params":{"thread":thread()}}).to_string(),
        )
        .await
    });
    until(|| f.count("chats.get") == previous + 1).await;
    let external=json!({"id":"external","request":{"method":"lookupUsername","params":{"accountId":"owner","username":"literal"}}}).to_string();
    let _ = f.app.admit_transport_frame(&external);
    f.control("chats.get", "release").await;
    assert_ne!(call.await.unwrap()["value"]["canLeave"], true);
    assert_eq!(
        notices(&mut first),
        vec![
            ("owner".into(), "-42".into()),
            ("owner".into(), "-42".into())
        ]
    );
    assert_eq!(
        notices(&mut second),
        vec![
            ("owner".into(), "-42".into()),
            ("owner".into(), "-42".into())
        ]
    );
    f.app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn retained_unknown_never_heals_or_replays_and_actual_account_thread_guards_hold_until_drain()
{
    let f = Fixture::new("valid").await;
    let view = f.review().await;
    let receipt = f.leave(&view).await;
    until(|| f.count("chats.leave") == 1).await;
    f.control("chats.leave", "bare").await;
    assert_eq!(f.settled(&receipt["attempt"]).await["status"], "unknown");
    assert_eq!(f.app.chat_flags.slots.available_permits(), 3);
    assert!(f.app.action_lock(&thread()).await.is_err());
    assert!(f.app.pinned.retain_chat_leave_account("owner").is_err());
    assert_eq!(f.app.chat_flags.state().accounts.len(), 1);
    assert_eq!(
        f.call(
            "leaveChat",
            json!({"thread":thread(),"context":view["context"]})
        )
        .await["ok"],
        false
    );
    assert_eq!(f.count("chats.leave"), 1);
    f.control("chats.leave", "release").await;
    until(|| f.app.chat_flags.slots.available_permits() == 4).await;
    assert_eq!(
        f.call("chatLeaveStatus", json!({"attempt":receipt["attempt"]}))
            .await["value"]["status"],
        "unknown"
    );
    assert_eq!(f.count("chats.leave"), 1);
    f.app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn shared_four_job_contention_and_user_account_lane_refuse_before_native_dispatch() {
    let f = Fixture::new("valid").await;
    let permits = f
        .app
        .chat_flags
        .slots
        .clone()
        .acquire_many_owned(4)
        .await
        .unwrap();
    let reply = f.call("reviewChatLeave", json!({"thread":thread()})).await;
    assert_eq!(reply["ok"], false);
    assert_eq!(f.count("chats.get"), 0);
    drop(permits);
    let user = f.app.pinned.retain_chat_leave_account("owner").unwrap();
    let reply = f.call("reviewChatLeave", json!({"thread":thread()})).await;
    assert_eq!(reply["ok"], false);
    assert_eq!(f.count("chats.get"), 0);
    drop(user);
    assert_eq!(f.review().await["canLeave"], true);
    f.app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn combined_64_pending_unknown_receipts_charge_the_settings_ledger_without_eviction() {
    let f = Fixture::new("valid").await;
    // These are genuine one-use original reviews, not manufactured ledger entries.
    for _ in 0..LIMIT {
        let review = f.review().await;
        let expected = f.count("chats.leave") + 1;
        let receipt = f.leave(&review).await;
        until(|| f.count("chats.leave") >= expected).await;
        f.control("chats.leave", "network").await;
        assert_eq!(f.settled(&receipt["attempt"]).await["status"], "unknown");
        f.control("chats.leave", "release").await;
        until(|| f.app.chat_flags.slots.available_permits() == 4).await;
        assert_eq!(
            f.call("chatLeaveStatus", json!({"attempt":receipt["attempt"]}))
                .await["value"]["status"],
            "unknown"
        );
    }
    assert_eq!(f.app.chat_flags.state().leave_receipts.len(), LIMIT);
    let before = f.count("chats.get");
    assert_eq!(
        f.call("reviewChatLeave", json!({"thread":thread()})).await["ok"],
        false
    );
    assert_eq!(f.count("chats.get"), before);
    assert_eq!(f.app.chat_flags.state().leave_receipts.len(), LIMIT);
    f.app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn actual_ack_projection_keeps_original_binding_until_gate_releases_even_after_caller_loss() {
    let f = Fixture::new("valid").await;
    let view = f.review().await;
    let entered = Arc::new(Notify::new());
    let release = Arc::new((Mutex::new(false), Condvar::new()));
    struct Unblock(Arc<(Mutex<bool>, Condvar)>);
    impl Drop for Unblock {
        fn drop(&mut self) {
            let (lock, wake) = &*self.0;
            *lock.lock().unwrap() = true;
            wake.notify_all();
        }
    }
    let _unblock = Unblock(release.clone());
    let calls = Arc::new(AtomicUsize::new(0));
    let worker_release = release.clone();
    let reached = entered.clone();
    let count = calls.clone();
    *f.app.chat_flags.leave_adopt.lock().unwrap() = Some(Arc::new(move || {
        if count.fetch_add(1, Ordering::SeqCst) == 0 {
            reached.notify_one();
            let (lock, wake) = &*worker_release;
            let mut open = lock.lock().unwrap();
            while !*open {
                open = wake.wait(open).unwrap();
            }
        }
        true
    }));
    let caller = CancellationToken::new();
    let admission = crate::RequestAdmission::new();
    let receipt = f
        .app
        .leave_chat(
            thread(),
            view["context"].as_str().unwrap().into(),
            caller.clone(),
            admission,
        )
        .await
        .unwrap();
    until(|| f.count("chats.leave") == 1).await;
    f.control("chats.leave", "release").await;
    tokio::time::timeout(Duration::from_secs(5), entered.notified())
        .await
        .unwrap();
    assert_eq!(f.app.chat_flags.slots.available_permits(), 3);
    caller.cancel();
    let original = f
        .app
        .core
        .accounts()
        .storage_observation_for("owner")
        .await
        .unwrap();
    let app = f.app.clone();
    let removing = tokio::spawn(async move { app.core.accounts().remove("owner").await });
    tokio::time::timeout(Duration::from_secs(5), original.revocation().cancelled())
        .await
        .unwrap();
    assert!(!removing.is_finished());
    {
        let (lock, wake) = &*release;
        *lock.lock().unwrap() = true;
        wake.notify_all();
    }
    let removed = removing.await.unwrap();
    if let Err(error) = removed {
        assert!(
            matches!(error, ch_core::runtime::RuntimeError::SourceInUse),
            "{error}"
        );
    }
    until(|| f.app.chat_flags.slots.available_permits() == 4).await;
    assert_eq!(
        f.call("chatLeaveStatus", json!({"attempt":receipt["attempt"]}))
            .await["value"]["status"],
        "unknown"
    );
    *f.app.chat_flags.leave_adopt.lock().unwrap() = None;
    f.app.shutdown().await;
}
type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;
async fn socket_reply(socket: &mut Socket, id: &str) -> Value {
    use futures_util::StreamExt;
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let tokio_tungstenite::tungstenite::Message::Text(raw) =
                socket.next().await.unwrap().unwrap()
            {
                let value: Value = serde_json::from_str(&raw).unwrap();
                if value["id"] == id {
                    break value["reply"].clone();
                }
            }
        }
    })
    .await
    .unwrap()
}
async fn socket_call(socket: &mut Socket, id: &str, method: &str, params: Value) -> Value {
    use futures_util::SinkExt;
    socket
        .send(tokio_tungstenite::tungstenite::Message::text(
            json!({"id":id,"request":{"method":method,"params":params}}).to_string(),
        ))
        .await
        .unwrap();
    socket_reply(socket, id).await
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn actual_socket_four_operations_lost_caller_keeps_unknown_and_original_owned_work_until_drain()
 {
    use crate::development_transport::{Operations, dispatch_frames_admitted};
    let f = Fixture::new("valid").await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let app = f.app.clone();
    let admission = f.app.clone();
    let events = f.app.subscribe();
    let operations = Operations::new();
    let running = operations.clone();
    let server = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let ws = tokio_tungstenite::accept_async(socket).await.unwrap();
        dispatch_frames_admitted(
            ws,
            events,
            running,
            move |raw, previous| admission.admit_transport_frame_reused(raw, previous),
            move |value, caller, admission| {
                let app = app.clone();
                async move {
                    app.request_with_admitted_liveness(value, caller, admission)
                        .await
                }
            },
        )
        .await
    });
    let (mut socket, _) = tokio_tungstenite::connect_async(format!("ws://{address}"))
        .await
        .unwrap();
    let (initial, ()) = tokio::join!(
        socket_call(
            &mut socket,
            "read1",
            "reviewChatLeave",
            json!({"thread":thread()})
        ),
        async {
            until(|| f.count("chats.get") == 1).await;
            f.control("chats.get", "release").await;
        }
    );
    assert_eq!(initial["value"]["canLeave"], true, "{initial}");
    assert_eq!(
        socket_call(
            &mut socket,
            "discard",
            "discardChatLeave",
            json!({"thread":thread(),"context":initial["value"]["context"]})
        )
        .await,
        json!({"ok":true,"value":null})
    );
    let (review, ()) = tokio::join!(
        socket_call(
            &mut socket,
            "read2",
            "reviewChatLeave",
            json!({"thread":thread()})
        ),
        async {
            until(|| f.count("chats.get") == 2).await;
            f.control("chats.get", "release").await;
        }
    );
    let pending = socket_call(
        &mut socket,
        "final",
        "leaveChat",
        json!({"thread":thread(),"context":review["value"]["context"]}),
    )
    .await;
    assert_eq!(pending["ok"], true, "{pending}");
    until(|| f.count("chats.leave") == 1).await;
    assert_eq!(
        socket_call(
            &mut socket,
            "status",
            "chatLeaveStatus",
            json!({"attempt":pending["value"]["attempt"]})
        )
        .await["value"]["status"],
        "pending"
    );
    socket.close(None).await.unwrap();
    drop(socket);
    let _ = server.await.unwrap();
    operations.drain().await;
    assert_eq!(
        f.settled(&pending["value"]["attempt"]).await["status"],
        "unknown"
    );
    assert_eq!(f.app.chat_flags.slots.available_permits(), 3);
    assert!(f.app.action_lock(&thread()).await.is_err());
    f.control("chats.leave", "release").await;
    until(|| f.app.chat_flags.slots.available_permits() == 4).await;
    assert_eq!(
        f.call(
            "chatLeaveStatus",
            json!({"attempt":pending["value"]["attempt"]})
        )
        .await["value"]["status"],
        "unknown"
    );
    assert_eq!(f.count("chats.leave"), 1);
    f.app.shutdown().await;
}
// Both values are syntactically valid but were never issued as own-profile
// authority: the unknown receipt lookup must be not_found, late cleanup null.
fn pure_profile_requests() -> [(&'static str, Value); 2] {
    [
        ("ownProfileUpdateStatus", json!({"attempt":"e".repeat(32)})),
        (
            "discardOwnProfileUpdate",
            json!({"accountId":"owner","context":"d".repeat(32)}),
        ),
    ]
}
fn assert_pure_profile_reply(method: &str, reply: &Value) {
    if method == "ownProfileUpdateStatus" {
        assert_eq!(reply["ok"], false, "{reply}");
        assert_eq!(reply["error"]["code"], "not_found", "{reply}");
    } else {
        assert_eq!(reply, &json!({"ok":true,"value":null}));
    }
}
#[test]
fn pure_profile_status_and_cleanup_are_not_leave_admissions_but_real_profile_calls_are() {
    for (method, params) in pure_profile_requests() {
        assert!(
            crate::wire::leave_sibling_scope(&json!({"method":method,"params":params})).is_none()
        );
    }
    for method in ["chatLeaveStatus", "discardChatLeave", "clearHistoryStatus"] {
        assert!(crate::wire::leave_sibling_scope(&json!({"method":method,"params":{}})).is_none());
    }
    for method in [
        "getOwnProfile",
        "getSenderProfile",
        "readOwnProfileEdit",
        "reviewOwnProfileUpdate",
        "updateOwnProfile",
    ] {
        assert!(
            crate::wire::leave_sibling_scope(
                &json!({"method":method,"params":{"accountId":"owner"}})
            )
            .is_some(),
            "{method}"
        );
    }
    for raw in [
        r#"{"id":"mixed","request":{"method":"getOwnProfile","method":"ownProfileUpdateStatus","params":{"accountId":"owner"}}}"#,
        r#"{"method":"ownProfileUpdateStatus","request":{"method":"updateOwnProfile","params":{"accountId":"owner"}}}"#,
        r#"{"id":"mixed","request":{"method":"ownProfileUpdateStatus","metho\u0064":"updateOwnProfile","params":{"accountId":"owner"}}}"#,
    ] {
        assert!(
            !crate::wire::leave_lookup_raw(raw),
            "mixed original ancestors are not pure: {raw}"
        );
        assert!(
            !crate::wire::valid_own_profile_transport_frame(raw),
            "{raw}"
        );
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn raw_pure_profile_lookup_and_late_cleanup_preserve_newer_leave_review_and_pending_ack() {
    let f = Fixture::new("valid").await;
    let old = f.review().await;
    until(|| f.app.chat_flags.slots.available_permits() == 4).await;
    let current = f.review().await;
    until(|| f.app.chat_flags.slots.available_permits() == 4).await;
    assert_ne!(old["context"], current["context"]);
    let mut first = f.app.subscribe();
    let mut second = f.app.subscribe();
    let reads = f.count("chats.get");
    for (method, params) in pure_profile_requests() {
        let reply = f.call(method, params).await;
        assert_pure_profile_reply(method, &reply);
        assert!(notices(&mut first).is_empty());
        assert!(notices(&mut second).is_empty());
        assert!(
            f.app
                .chat_flags
                .state()
                .leave_reviews
                .contains_key(current["context"].as_str().unwrap())
        );
    }
    assert_eq!(f.count("chats.get"), reads);
    let receipt = f.leave(&current).await;
    until(|| f.count("chats.leave") == 1).await;
    assert_eq!(notices(&mut first), vec![("owner".into(), "-42".into())]);
    assert_eq!(notices(&mut second), vec![("owner".into(), "-42".into())]);
    for (method, params) in pure_profile_requests() {
        let reply = f.call(method, params).await;
        assert_pure_profile_reply(method, &reply);
        assert!(notices(&mut first).is_empty());
        assert!(notices(&mut second).is_empty());
        assert_eq!(
            f.call("chatLeaveStatus", json!({"attempt":receipt["attempt"]}))
                .await["value"]["status"],
            "pending"
        );
        assert_eq!(
            f.app.chat_flags.slots.available_permits(),
            3,
            "same original actual leave work remains held"
        );
    }
    assert_eq!(f.count("chats.get"), reads);
    assert_eq!(f.count("chats.leave"), 1);
    f.control("chats.leave", "release").await;
    assert_eq!(
        f.settled(&receipt["attempt"]).await["status"],
        "acknowledged"
    );
    assert_eq!(f.count("profile.get"), 0);
    assert_eq!(f.count("profile.update"), 0);
    f.app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn actual_socket_pure_profile_calls_do_not_revoke_newer_leave_review_or_pending_attempt() {
    use crate::development_transport::{Operations, dispatch_frames_admitted};
    let f = Fixture::new("valid").await;
    let old = f.review().await;
    until(|| f.app.chat_flags.slots.available_permits() == 4).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let app = f.app.clone();
    let admission = f.app.clone();
    let events = f.app.subscribe();
    let operations = Operations::new();
    let running = operations.clone();
    let server = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let ws = tokio_tungstenite::accept_async(socket).await.unwrap();
        dispatch_frames_admitted(
            ws,
            events,
            running,
            move |raw, previous| admission.admit_transport_frame_reused(raw, previous),
            move |value, caller, admission| {
                let app = app.clone();
                async move {
                    app.request_with_admitted_liveness(value, caller, admission)
                        .await
                }
            },
        )
        .await
    });
    let (mut socket, _) = tokio_tungstenite::connect_async(format!("ws://{address}"))
        .await
        .unwrap();
    let before = f.count("chats.get");
    let (reply, ()) = tokio::join!(
        socket_call(
            &mut socket,
            "review",
            "reviewChatLeave",
            json!({"thread":thread()})
        ),
        async {
            until(|| f.count("chats.get") == before + 1).await;
            f.control("chats.get", "release").await;
        }
    );
    assert_eq!(reply["ok"], true, "{reply}");
    let current = reply["value"].clone();
    assert_eq!(current["canLeave"], true);
    assert_ne!(old["context"], current["context"]);
    until(|| f.app.chat_flags.slots.available_permits() == 4).await;
    let mut first = f.app.subscribe();
    let mut second = f.app.subscribe();
    let reads = f.count("chats.get");
    for (index, (method, params)) in pure_profile_requests().into_iter().enumerate() {
        let reply = socket_call(&mut socket, &format!("pure-review-{index}"), method, params).await;
        assert_pure_profile_reply(method, &reply);
        assert!(notices(&mut first).is_empty());
        assert!(notices(&mut second).is_empty());
        assert!(
            f.app
                .chat_flags
                .state()
                .leave_reviews
                .contains_key(current["context"].as_str().unwrap())
        );
    }
    let receipt = f.leave(&current).await;
    until(|| f.count("chats.leave") == 1).await;
    assert_eq!(notices(&mut first), vec![("owner".into(), "-42".into())]);
    assert_eq!(notices(&mut second), vec![("owner".into(), "-42".into())]);
    for (index, (method, params)) in pure_profile_requests().into_iter().enumerate() {
        let reply = socket_call(
            &mut socket,
            &format!("pure-pending-{index}"),
            method,
            params,
        )
        .await;
        assert_pure_profile_reply(method, &reply);
        assert!(notices(&mut first).is_empty());
        assert!(notices(&mut second).is_empty());
        assert_eq!(
            f.call("chatLeaveStatus", json!({"attempt":receipt["attempt"]}))
                .await["value"]["status"],
            "pending"
        );
        assert_eq!(
            f.app.chat_flags.slots.available_permits(),
            3,
            "same original actual leave work remains held"
        );
    }
    assert_eq!(f.count("chats.get"), reads);
    assert_eq!(f.count("chats.leave"), 1);
    f.control("chats.leave", "release").await;
    assert_eq!(
        f.settled(&receipt["attempt"]).await["status"],
        "acknowledged"
    );
    socket.close(None).await.unwrap();
    drop(socket);
    let _ = server.await.unwrap();
    operations.drain().await;
    f.app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn actual_profile_getter_and_mutation_admissions_still_fence_an_original_held_leave_read() {
    for (method, params) in [
        ("getOwnProfile", json!({"accountId":"owner"})),
        (
            "updateOwnProfile",
            json!({"accountId":"owner","context":"f".repeat(32)}),
        ),
    ] {
        let f = Fixture::new("valid").await;
        let mut first = f.app.subscribe();
        let mut second = f.app.subscribe();
        let app = f.app.clone();
        let held = tokio::spawn(async move {
            app.request_raw(
                json!({"method":"reviewChatLeave","params":{"thread":thread()}}).to_string(),
            )
            .await
        });
        until(|| f.count("chats.get") == 1).await;
        assert_eq!(notices(&mut first), vec![("owner".into(), "-42".into())]);
        assert_eq!(notices(&mut second), vec![("owner".into(), "-42".into())]);
        let reply = f.call(method, params).await;
        assert_eq!(
            reply["ok"], false,
            "isolated fixture has no profile authority: {reply}"
        );
        assert_eq!(notices(&mut first), vec![("owner".into(), "-42".into())]);
        assert_eq!(notices(&mut second), vec![("owner".into(), "-42".into())]);
        f.control("chats.get", "release").await;
        assert_ne!(held.await.unwrap()["value"]["canLeave"], true);
        assert_eq!(f.count("chats.leave"), 0);
        f.app.shutdown().await;
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mixed_pure_and_authority_method_aliases_still_revoke_before_duplicate_projection() {
    for raw in [
        r#"{"id":"mixed","request":{"method":"getOwnProfile","method":"ownProfileUpdateStatus","params":{"accountId":"owner"}}}"#,
        r#"{"method":"ownProfileUpdateStatus","request":{"method":"updateOwnProfile","params":{"accountId":"owner"}}}"#,
        r#"{"id":"mixed","request":{"method":"ownProfileUpdateStatus","metho\u0064":"updateOwnProfile","params":{"accountId":"owner"}}}"#,
    ] {
        let f = Fixture::new("valid").await;
        let review = f.review().await;
        until(|| f.app.chat_flags.slots.available_permits() == 4).await;
        let mut first = f.app.subscribe();
        let mut second = f.app.subscribe();
        let _admission = f.app.admit_transport_frame(raw);
        assert!(
            !f.app
                .chat_flags
                .state()
                .leave_reviews
                .contains_key(review["context"].as_str().unwrap())
        );
        assert_eq!(notices(&mut first), vec![("owner".into(), "-42".into())]);
        assert_eq!(notices(&mut second), vec![("owner".into(), "-42".into())]);
        assert_eq!(f.count("chats.leave"), 0);
        f.app.shutdown().await;
    }
}
