//! Isolated genuine framed baseline before adversarial consumer cases. CI only.
use super::*;
use ch_core::{
    host::MemorySecretStore,
    runtime::{CoreConfig, NewAccount, SpecDefaults},
};
use std::fs;
use tokio::sync::broadcast;
struct Fixture {
    app: Arc<App>,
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
        Self::create(mode, false).await
    }
    async fn create(mode: &str, leave_peer: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let plugin = dir.path().join("plugins/fixture");
        fs::create_dir_all(&plugin).unwrap();
        fs::write(
            plugin.join("peer.py"),
            include_bytes!("../tests/fixtures/pinned_order_plugin.py"),
        )
        .unwrap();
        fs::write(plugin.join("plugin.json"),json!({"id":"fixture","name":"Synthetic","version":"0.0.1","api_version":"1.14.0","entry":["python3","-I","./peer.py"],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
        if leave_peer {
            let leave = dir.path().join("plugins/leave_fixture");
            fs::create_dir_all(&leave).unwrap();
            // Same genuine framed leave peer with an isolated account ID. No
            // authority is constructed by this fixture or from cache rows.
            let source = include_str!("../../ch-core/src/host/chat_leave_peer.py").replace(
                "\"account_id\": \"owner\"",
                "\"account_id\": params[\"account_id\"]",
            );
            fs::write(leave.join("peer.py"), source).unwrap();
            fs::write(leave.join("plugin.json"),json!({"id":"leave_fixture","name":"Synthetic leave","version":"0.0.1","api_version":"1.13.0","entry":["python3","-I","./peer.py"],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
        }
        let mut config = CoreConfig::new(dir.path(), Arc::new(MemorySecretStore::new()));
        config.autostart = false;
        config.host.plugin_log_dir = None;
        config.host.shutdown_grace = Duration::from_millis(100);
        config.host.exit_grace = Duration::from_millis(100);
        config
            .host
            .env
            .insert("CH_TEST_PINNED_ORDER_MODE".into(), mode.into());
        config.host.env.insert(
            "CH_TEST_PINNED_ORDER_LOG".into(),
            dir.path()
                .join("events.jsonl")
                .to_string_lossy()
                .into_owned(),
        );
        config.host.env.insert(
            "CH_TEST_LEAVE_LOG".into(),
            dir.path()
                .join("leave-events.jsonl")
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
            let path = dir.path().join(key);
            fs::create_dir_all(&path).unwrap();
            config
                .host
                .env
                .insert(key.into(), path.to_string_lossy().into_owned());
        }
        let app = Arc::new(App::open(config, Some(dir)).await.unwrap());
        app.core.accounts().set_spec_defaults(SpecDefaults {
            ghost: true,
            ..Default::default()
        });
        let f = Self { app };
        f.account("owner").await;
        f
    }
    async fn account(&self, id: &str) {
        self.app
            .core
            .accounts()
            .add(
                NewAccount::new("fixture")
                    .id(id)
                    .label("Synthetic account")
                    .no_start(),
            )
            .await
            .unwrap();
        self.app.core.accounts().start(id).await.unwrap();
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if self
                    .app
                    .core
                    .accounts()
                    .storage_observation_for(id)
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
    }
    fn events(&self, method: &str) -> Vec<Value> {
        fs::read_to_string(self.app.core.data_dir().join("events.jsonl"))
            .unwrap_or_default()
            .lines()
            .filter_map(|s| serde_json::from_str::<Value>(s).ok())
            .filter(|v| v["method"] == method)
            .collect()
    }
    fn count(&self, method: &str) -> usize {
        self.events(method).len()
    }
    async fn control(&self, method: &str, action: &str) {
        let id = self.events(method).last().unwrap()["id"].clone();
        self.app.core.host().call_raw("fixture","chats.get",json!({"account_id":"fixture-control","chat_id":"-42","fixture_pinned_order_control":true,"request_id":id,"action":action}),None).await.unwrap();
    }
    async fn call(&self, method: &str, params: Value) -> Value {
        self.app
            .request_raw(json!({"method":method,"params":params}).to_string())
            .await
    }
    async fn review(&self) -> Value {
        let r = self
            .call("reviewPinnedOrder", json!({"accountId":"owner"}))
            .await;
        assert_eq!(r["ok"], true, "{r}");
        assert_eq!(r["value"]["canReorder"], true, "{r}");
        until(|| self.app.chat_flags.slots.available_permits() == 4).await;
        r["value"].clone()
    }
    fn desired(view: &Value) -> Value {
        json!([
            view["items"][3]["itemId"],
            view["items"][0]["itemId"],
            view["items"][2]["itemId"],
            view["items"][1]["itemId"]
        ])
    }
    async fn reorder(&self, view: &Value) -> Value {
        let r=self.call("reorderPinnedChats",json!({"accountId":"owner","context":view["context"],"itemIds":Self::desired(view)})).await;
        assert_eq!(r["ok"], true, "{r}");
        assert_eq!(r["value"]["status"], "pending");
        r["value"].clone()
    }
    async fn status(&self, attempt: &Value) -> Value {
        self.call("pinnedOrderStatus", json!({"attempt":attempt}))
            .await["value"]
            .clone()
    }
    async fn settled(&self, attempt: &Value) -> Value {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let value = self.status(attempt).await;
                if value["status"] != "pending" {
                    break value;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap()
    }
}
fn notices(rx: &mut broadcast::Receiver<crate::Invalidation>) -> Vec<String> {
    let mut ids = Vec::new();
    while let Ok(value) = rx.try_recv() {
        if let crate::Invalidation::PinnedOrderInvalidated { account_id } = value {
            ids.push(account_id);
        }
    }
    ids
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn genuine_original_raw_read_complete_opaque_permutation_and_matching_ack_without_cached_rows()
 {
    let f = Fixture::new("valid").await;
    let view = f.review().await;
    assert_eq!(view["folder"], "inbox");
    assert_eq!(view["items"].as_array().unwrap().len(), 4);
    for (item, kind) in view["items"].as_array().unwrap().iter().zip([
        "savedMessages",
        "bot",
        "basicGroup",
        "broadcast",
    ]) {
        assert_eq!(item["kind"], kind);
        assert!(opaque(item["itemId"].as_str().unwrap()));
    }
    assert!(opaque(view["context"].as_str().unwrap()));
    assert!(
        f.app
            .read(|db| Ok(ch_db::get_conversation(db.conn(), "owner", "-42")?.is_none()))
            .await
            .unwrap()
    );
    let pending = f.reorder(&view).await;
    until(|| f.count("chats.reorder_pinned") == 1).await;
    let raw = f.events("chats.reorder_pinned").pop().unwrap();
    assert_eq!(
        raw["params"]["chat_ids"],
        json!(["-1000000000042", "1", "-42", "2"])
    );
    assert_eq!(raw["params"]["folder_id"], Value::Null);
    assert_eq!(
        raw["params"]["review"]["read_id"],
        f.events("chats.preview_pinned_order")[0]["id"]
    );
    assert_eq!(f.status(&pending["attempt"]).await["status"], "pending");
    f.control("chats.reorder_pinned", "valid").await;
    assert_eq!(
        f.settled(&pending["attempt"]).await["status"],
        "acknowledged"
    );
    assert_eq!(f.count("chats.preview_pinned_order"), 1);
    assert_eq!(f.count("chats.reorder_pinned"), 1);
    assert!(
        f.app
            .read(|db| Ok(ch_db::get_conversation(db.conn(), "owner", "-42")?.is_none()))
            .await
            .unwrap()
    );
    f.app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn original_mapping_rejects_noop_omission_duplicate_foreign_and_old_context_before_wire() {
    for mode in ["noop", "omission", "duplicate", "foreign", "old"] {
        let f = Fixture::new("valid").await;
        let old = f.review().await;
        let view = if mode == "old" {
            f.review().await
        } else {
            old.clone()
        };
        let mut items = Fixture::desired(&view).as_array().unwrap().clone();
        match mode {
            "noop" => {
                items = view["items"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v["itemId"].clone())
                    .collect()
            }
            "omission" => {
                items.pop();
            }
            "duplicate" => items[0] = items[1].clone(),
            "foreign" => items[0] = json!("e".repeat(32)),
            _ => {}
        }
        let reply=f.call("reorderPinnedChats",json!({"accountId":"owner","context":if mode=="old" {&old["context"]}else{&view["context"]},"itemIds":items})).await;
        assert_eq!(reply["ok"], false, "{mode}: {reply}");
        assert_eq!(f.count("chats.reorder_pinned"), 0);
        assert!(f.app.chat_flags.state().pinned_reviews.is_empty());
        f.app.shutdown().await;
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pure_old_status_and_exact_discard_preserve_newer_review_pending_receipt_and_two_subscribers()
 {
    let f = Fixture::new("valid").await;
    let old = f.review().await;
    let view = f.review().await;
    let mut a = f.app.subscribe();
    let mut b = f.app.subscribe();
    for (method, params) in [
        (
            "discardPinnedOrder",
            json!({"accountId":"owner","context":old["context"]}),
        ),
        ("pinnedOrderStatus", json!({"attempt":"e".repeat(32)})),
        ("ownProfileUpdateStatus", json!({"attempt":"e".repeat(32)})),
        (
            "discardOwnProfileUpdate",
            json!({"accountId":"owner","context":"d".repeat(32)}),
        ),
        ("chatLeaveStatus", json!({"attempt":"e".repeat(32)})),
        (
            "discardChatLeave",
            json!({"thread":{"accountId":"owner","chatId":"-42","topicId":null},"context":"d".repeat(32)}),
        ),
        ("clearHistoryStatus", json!({"attempt":"e".repeat(32)})),
    ] {
        let _ = f.call(method, params).await;
        assert!(notices(&mut a).is_empty());
        assert!(notices(&mut b).is_empty());
        assert!(
            f.app
                .chat_flags
                .state()
                .pinned_reviews
                .contains_key(view["context"].as_str().unwrap())
        );
    }
    let p = f.reorder(&view).await;
    until(|| f.count("chats.reorder_pinned") == 1).await;
    assert_eq!(notices(&mut a), vec!["owner"]);
    assert_eq!(notices(&mut b), vec!["owner"]);
    for (method, params) in [
        (
            "discardPinnedOrder",
            json!({"accountId":"owner","context":view["context"]}),
        ),
        ("pinnedOrderStatus", json!({"attempt":p["attempt"]})),
        ("ownProfileUpdateStatus", json!({"attempt":"e".repeat(32)})),
        (
            "discardOwnProfileUpdate",
            json!({"accountId":"owner","context":"d".repeat(32)}),
        ),
    ] {
        let _ = f.call(method, params).await;
        assert!(notices(&mut a).is_empty());
        assert!(notices(&mut b).is_empty());
        assert_eq!(f.status(&p["attempt"]).await["status"], "pending");
    }
    f.control("chats.reorder_pinned", "valid").await;
    assert_eq!(f.settled(&p["attempt"]).await["status"], "acknowledged");
    f.app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn raw_duplicate_accounts_and_method_ancestors_fence_original_held_read_before_failed_validation()
 {
    for raw in [
        r#"{"request":{"method":"reviewPinnedOrder","params":{"accountId":"owner","accountId":"other"}}}"#,
        r#"{"method":"getOwnProfile","request":{"method":"pinnedOrderStatus","params":{"accountId":"owner","attempt":"a"}}}"#,
        r#"{"request":{"method":"pinnedOrderStatus","metho\u0064":"updateOwnProfile","params":{"accountId":"owner"}}}"#,
    ] {
        let f = Fixture::new("hold_reads").await;
        let mut a = f.app.subscribe();
        let mut b = f.app.subscribe();
        let app = f.app.clone();
        let held = tokio::spawn(async move {
            app.request_raw(
                json!({"method":"reviewPinnedOrder","params":{"accountId":"owner"}}).to_string(),
            )
            .await
        });
        until(|| f.count("chats.preview_pinned_order") == 1).await;
        assert_eq!(notices(&mut a), vec!["owner"]);
        assert_eq!(notices(&mut b), vec!["owner"]);
        let original = f.app.admit_transport_frame(raw);
        let _ = f.app.admit_transport_frame_reused("", Some(&original));
        assert_eq!(notices(&mut a), vec!["owner"]);
        assert_eq!(notices(&mut b), vec!["owner"]);
        f.control("chats.preview_pinned_order", "valid").await;
        assert_ne!(held.await.unwrap()["value"]["canReorder"], true);
        assert_eq!(f.count("chats.reorder_pinned"), 0);
        f.app.shutdown().await;
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn genuine_profile_getter_and_mutation_remain_external_admissions() {
    for method in ["getOwnProfile", "readOwnProfileEdit", "updateOwnProfile"] {
        let f = Fixture::new("valid").await;
        let view = f.review().await;
        let mut events = f.app.subscribe();
        let _ = f
            .call(
                method,
                json!({"accountId":"owner","context":"e".repeat(32)}),
            )
            .await;
        assert_eq!(notices(&mut events), vec!["owner"]);
        assert!(
            !f.app
                .chat_flags
                .state()
                .pinned_reviews
                .contains_key(view["context"].as_str().unwrap())
        );
        f.app.shutdown().await;
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn possible_publication_wrong_ack_retains_unknown_nonretryable_and_manual_status_never_rereads()
 {
    for action in ["wrong_tuple", "empty", "false", "unmarked", "later_state"] {
        let f = Fixture::new("valid").await;
        let view = f.review().await;
        let p = f.reorder(&view).await;
        until(|| f.count("chats.reorder_pinned") == 1).await;
        f.control("chats.reorder_pinned", action).await;
        assert_eq!(f.settled(&p["attempt"]).await["status"], "unknown");
        assert_eq!(f.status(&p["attempt"]).await["status"], "unknown");
        assert_eq!(f.count("chats.preview_pinned_order"), 1);
        assert_eq!(f.count("chats.reorder_pinned"), 1);
        // Malformed ACK retains the actual original allocation until genuine drain.
        if action != "unmarked" {
            f.control("chats.reorder_pinned", "valid").await;
        }
        f.app.shutdown().await;
    }
}
#[test]
fn exact_closed_raw_shapes_pure_methods_and_opaque_projection_frame_bound() {
    for raw in [
        r#"{"method":"reviewPinnedOrder","params":{"accountId":"owner","folder":"inbox"}}"#,
        r#"{"method":"reviewPinnedOrder","params":{"accountId":"owner","accountId":"owner"}}"#,
        r#"{"method":"reorderPinnedChats","params":{"accountId":"owner","context":"a","itemIds":[],"force":false}}"#,
        r#"{"method":"pinnedOrderStatus","params":{}}"#,
    ] {
        assert!(crate::wire::parse_pinned_order(raw).is_err());
    }
    for name in [
        "pinnedOrderStatus",
        "discardPinnedOrder",
        "ownProfileUpdateStatus",
        "discardOwnProfileUpdate",
        "chatLeaveStatus",
        "discardChatLeave",
        "clearHistoryStatus",
    ] {
        assert!(
            crate::wire::pinned_order_raw_scope(&json!({"method":name,"params":{}}).to_string())
                .is_none()
        );
    }
    let items = vec![
        Item {
            item_id: "a".repeat(32),
            label: "x".repeat(32768),
            kind: "user".into()
        };
        5
    ];
    assert!(review_value("owner", "Account", &items, Some(&"c".repeat(32))).is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn shared_four_settings_slots_account_lane_and_original_deadline_are_not_renewed() {
    let f = Fixture::new("valid").await;
    let view = f.review().await;
    let slots = f
        .app
        .chat_flags
        .slots
        .clone()
        .acquire_many_owned(4)
        .await
        .unwrap();
    let rejected=f.call("reorderPinnedChats",json!({"accountId":"owner","context":view["context"],"itemIds":Fixture::desired(&view)})).await;
    assert_eq!(rejected["ok"], false);
    assert_eq!(f.count("chats.reorder_pinned"), 0);
    assert!(f.app.chat_flags.state().pinned_reviews.is_empty());
    drop(slots);
    let user = f.app.pinned.retain_chat_leave_account("owner").unwrap();
    let rejected = f
        .call("reviewPinnedOrder", json!({"accountId":"owner"}))
        .await;
    assert_eq!(rejected["ok"], false);
    drop(user);
    let view = f.review().await;
    let original = f.app.chat_flags.state().pinned_reviews[view["context"].as_str().unwrap()]
        .watch
        .expires;
    let pending = f.reorder(&view).await;
    assert_eq!(
        f.app.chat_flags.state().pinned_receipts[pending["attempt"].as_str().unwrap()]
            .watch
            .expires,
        original
    );
    until(|| f.count("chats.reorder_pinned") == 1).await;
    f.control("chats.reorder_pinned", "valid").await;
    assert_eq!(
        f.settled(&pending["attempt"]).await["status"],
        "acknowledged"
    );
    f.app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn all_sixty_four_original_receipts_charge_the_shared_ledger_without_eviction_or_extra_family_pool()
 {
    let f = Fixture::new("valid").await;
    for _ in 0..LIMIT {
        let view = f.review().await;
        let before = f.count("chats.reorder_pinned");
        let pending = f.reorder(&view).await;
        until(|| f.count("chats.reorder_pinned") == before + 1).await;
        f.control("chats.reorder_pinned", "valid").await;
        assert_eq!(
            f.settled(&pending["attempt"]).await["status"],
            "acknowledged"
        );
        until(|| f.app.chat_flags.slots.available_permits() == 4).await;
    }
    let before = f.count("chats.preview_pinned_order");
    assert_eq!(f.app.chat_flags.state().group_proof_count(), LIMIT);
    let rejected = f
        .call("reviewPinnedOrder", json!({"accountId":"owner"}))
        .await;
    assert_eq!(rejected["ok"], false);
    assert_eq!(f.count("chats.preview_pinned_order"), before);
    // Existing chat-settings producer sees the SAME combined64 budget. The row
    // is fixture data for that sibling, never pinned-order authority.
    f.app
        .core
        .ingest()
        .with_ingest(|ingest| {
            ch_db::insert_conversation(
                ingest.db().conn(),
                &ch_db::ConversationRow {
                    account_id: "owner".into(),
                    chat_id: "-42".into(),
                    kind: "group".into(),
                    ..Default::default()
                },
            )
        })
        .await
        .unwrap()
        .unwrap();
    let rejected = f
        .call(
            "refreshChatFlags",
            json!({"thread":{"accountId":"owner","chatId":"-42","topicId":null}}),
        )
        .await;
    assert_eq!(rejected["ok"], false);
    assert_eq!(f.app.chat_flags.state().pinned_receipts.len(), LIMIT);
    assert_eq!(f.app.chat_flags.state().group_proof_count(), LIMIT);
    f.app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn original_provisional_expiry_revokes_without_another_request_but_keeps_actual_until_original_drain()
 {
    let f = Fixture::new("hold_reads").await;
    let app = f.app.clone();
    let mut admission = crate::RequestAdmission::new();
    admission.started = Instant::now() - TTL + Duration::from_millis(250);
    let raw = json!({"method":"reviewPinnedOrder","params":{"accountId":"owner"}}).to_string();
    app.admit_pinned_raw(&raw, &admission);
    let held = tokio::spawn(async move {
        app.request_with_admitted_liveness(Value::String(raw), CancellationToken::new(), admission)
            .await
    });
    until(|| f.count("chats.preview_pinned_order") == 1).await;
    assert_eq!(f.app.chat_flags.state().group_proof_count(), 1);
    until(|| f.app.chat_flags.state().pinned_watches.is_empty()).await;
    assert_ne!(held.await.unwrap()["value"]["canReorder"], true);
    assert_eq!(
        f.app.chat_flags.slots.available_permits(),
        3,
        "expiry cannot free original writer/reader owner"
    );
    f.control("chats.preview_pinned_order", "valid").await;
    until(|| f.app.chat_flags.slots.available_permits() == 4).await;
    assert!(f.app.chat_flags.state().pinned_reviews.is_empty());
    f.app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn caller_loss_retains_unknown_and_original_root_removal_veto_until_genuine_settlement() {
    let f = Fixture::new("valid").await;
    let view = f.review().await;
    let caller = CancellationToken::new();
    let raw=json!({"method":"reorderPinnedChats","params":{"accountId":"owner","context":view["context"],"itemIds":Fixture::desired(&view)}}).to_string();
    let p = f
        .app
        .request_with_creation_liveness(Value::String(raw), caller.clone())
        .await;
    assert_eq!(p["ok"], true, "{p}");
    until(|| f.count("chats.reorder_pinned") == 1).await;
    caller.cancel();
    let attempt = p["value"]["attempt"].clone();
    assert_eq!(f.settled(&attempt).await["status"], "unknown");
    assert_eq!(f.app.chat_flags.slots.available_permits(), 3);
    let storage = f
        .app
        .core
        .accounts()
        .storage_observation_for("owner")
        .await
        .unwrap();
    let app = f.app.clone();
    let removing = tokio::spawn(async move { app.core.accounts().remove("owner").await });
    tokio::time::timeout(Duration::from_secs(5), storage.revocation().cancelled())
        .await
        .unwrap();
    // Removal may refuse immediately or wait; neither path may delete the source
    // while the actual original sender has not drained.
    if removing.is_finished() {
        assert!(matches!(
            removing.await.unwrap(),
            Err(ch_core::runtime::RuntimeError::SourceInUse)
        ));
    } else {
        f.control("chats.reorder_pinned", "valid").await;
        let result = removing.await.unwrap();
        assert!(
            result.is_ok() || matches!(result, Err(ch_core::runtime::RuntimeError::SourceInUse))
        );
    }
    if f.app.chat_flags.slots.available_permits() != 4 {
        f.control("chats.reorder_pinned", "valid").await;
    }
    until(|| f.app.chat_flags.slots.available_permits() == 4).await;
    assert_eq!(f.status(&attempt).await["status"], "unknown");
    assert_eq!(f.count("chats.reorder_pinned"), 1);
    f.app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn account_birth_aba_and_host_old_read_collision_cannot_reconstitute_original_context() {
    let f = Fixture::new("valid").await;
    let old = f.review().await;
    f.app.core.accounts().remove("owner").await.unwrap();
    f.account("owner").await;
    let current = f.review().await;
    assert_ne!(old["context"], current["context"]);
    f.call(
        "discardPinnedOrder",
        json!({"accountId":"owner","context":old["context"]}),
    )
    .await;
    assert!(
        f.app
            .chat_flags
            .state()
            .pinned_reviews
            .contains_key(current["context"].as_str().unwrap())
    );
    let old_id = f.events("chats.preview_pinned_order")[0]["id"].clone();
    f.app.core.host().call_raw("fixture","chats.get",json!({"account_id":"fixture-control","chat_id":"-42","fixture_pinned_order_control":true,"request_id":old_id,"action":"old_alias"}),None).await.unwrap();
    let p = f.reorder(&current).await;
    until(|| f.count("chats.reorder_pinned") == 1).await;
    f.control("chats.reorder_pinned", "valid").await;
    assert_eq!(f.settled(&p["attempt"]).await["status"], "acknowledged");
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
async fn actual_socket_four_operations_lost_final_response_retains_manual_status_and_same_actual_work()
 {
    use crate::development_transport::{Operations, dispatch_frames_admitted};
    use futures_util::SinkExt;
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
    let old = socket_call(
        &mut socket,
        "review-old",
        "reviewPinnedOrder",
        json!({"accountId":"owner"}),
    )
    .await;
    assert_eq!(old["value"]["canReorder"], true);
    assert_eq!(
        socket_call(
            &mut socket,
            "discard",
            "discardPinnedOrder",
            json!({"accountId":"owner","context":old["value"]["context"]})
        )
        .await,
        json!({"ok":true,"value":null})
    );
    until(|| f.app.chat_flags.slots.available_permits() == 4).await;
    let view = socket_call(
        &mut socket,
        "review",
        "reviewPinnedOrder",
        json!({"accountId":"owner"}),
    )
    .await;
    assert_eq!(view["value"]["canReorder"], true);
    until(|| f.app.chat_flags.slots.available_permits() == 4).await;
    socket.send(tokio_tungstenite::tungstenite::Message::text(json!({"id":"lost-final","request":{"method":"reorderPinnedChats","params":{"accountId":"owner","context":view["value"]["context"],"itemIds":Fixture::desired(&view["value"])}}}).to_string())).await.unwrap();
    until(|| f.count("chats.reorder_pinned") == 1).await;
    // Original receipt identity is read from the retained ledger only to model
    // losing the socket reply before the client can observe it.
    let attempt = json!(
        f.app
            .chat_flags
            .state()
            .pinned_receipts
            .keys()
            .next()
            .unwrap()
    );
    socket.close(None).await.unwrap();
    drop(socket);
    let _ = server.await.unwrap();
    operations.drain().await;
    assert_eq!(f.settled(&attempt).await["status"], "unknown");
    assert_eq!(f.app.chat_flags.slots.available_permits(), 3);
    let remembered = f.status(&attempt).await;
    assert_eq!(remembered["status"], "unknown");
    f.control("chats.reorder_pinned", "valid").await;
    until(|| f.app.chat_flags.slots.available_permits() == 4).await;
    assert_eq!(f.status(&attempt).await, remembered);
    assert_eq!(f.count("chats.reorder_pinned"), 1);
    f.app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn duplicate_original_read_id_collision_revokes_that_original_before_final_not_equal_items() {
    let f = Fixture::new("valid").await;
    let view = f.review().await;
    let id = f.events("chats.preview_pinned_order")[0]["id"].clone();
    f.app.core.host().call_raw("fixture","chats.get",json!({"account_id":"fixture-control","chat_id":"-42","fixture_pinned_order_control":true,"request_id":id,"action":"old_alias"}),None).await.unwrap();
    let rejected=f.call("reorderPinnedChats",json!({"accountId":"owner","context":view["context"],"itemIds":Fixture::desired(&view)})).await;
    assert_eq!(rejected["ok"], false);
    assert_eq!(f.count("chats.reorder_pinned"), 0);
    let current = f.review().await;
    assert_ne!(current["context"], view["context"]);
    let p = f.reorder(&current).await;
    until(|| f.count("chats.reorder_pinned") == 1).await;
    f.control("chats.reorder_pinned", "valid").await;
    assert_eq!(f.settled(&p["attempt"]).await["status"], "acknowledged");
    f.app.shutdown().await;
}

// CONSUMER-C1: rejection replay must keep original purity and scope. These use
// the actual production socket dispatcher and original framed Host owners.
fn retained_requests() -> Vec<(&'static str, Value)> {
    vec![
        ("accountSignOutStatus",json!({"attempt":"e".repeat(32)})),
        ("discardAccountSignOut",json!({"accountId":"request-only","context":"d".repeat(32)})),
        ("folderRulesStatus",json!({"attempt":"e".repeat(32)})),
        ("discardFolderRules",json!({"accountId":"request-only","context":"d".repeat(32)})),
        ("chatLeaveStatus", json!({"attempt":"e".repeat(32)})),
        (
            "discardChatLeave",
            json!({"thread":{"accountId":"request-only","chatId":"-42","topicId":null},"context":"d".repeat(32)}),
        ),
        ("clearHistoryStatus", json!({"attempt":"e".repeat(32)})),
        ("ownProfileUpdateStatus", json!({"attempt":"e".repeat(32)})),
        (
            "discardOwnProfileUpdate",
            json!({"accountId":"request-only","context":"d".repeat(32)}),
        ),
        ("pinnedOrderStatus", json!({"attempt":"e".repeat(32)})),
        (
            "discardPinnedOrder",
            json!({"accountId":"request-only","context":"d".repeat(32)}),
        ),
    ]
}
struct HeldScopes {
    pinned: Value,
    leave: Value,
    pending: Value,
}
impl Fixture {
    fn rpc_count(&self) -> usize {
        ["events.jsonl", "leave-events.jsonl"]
            .into_iter()
            .map(|name| {
                fs::read_to_string(self.app.core.data_dir().join(name))
                    .unwrap_or_default()
                    .lines()
                    .count()
            })
            .sum()
    }
    async fn held_rejection_scopes(&self) -> HeldScopes {
        self.app
            .core
            .accounts()
            .add(
                NewAccount::new("leave_fixture")
                    .id("leave-owner")
                    .label("Synthetic leave account")
                    .no_start(),
            )
            .await
            .unwrap();
        self.app.core.accounts().start("leave-owner").await.unwrap();
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if self
                    .app
                    .core
                    .accounts()
                    .storage_observation_for("leave-owner")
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
        self.app
            .core
            .ingest()
            .with_ingest(|ingest| {
                ch_db::insert_conversation(
                    ingest.db().conn(),
                    &ch_db::ConversationRow {
                        account_id: "leave-owner".into(),
                        chat_id: "-42".into(),
                        kind: "group".into(),
                        title: Some("Synthetic group".into()),
                        ..Default::default()
                    },
                )
            })
            .await
            .unwrap()
            .unwrap();
        let old = self.review().await;
        let pinned = self.review().await;
        assert_ne!(old["context"], pinned["context"]);
        let thread = json!({"accountId":"leave-owner","chatId":"-42","topicId":null});
        let mut previous = Value::Null;
        for _ in 0..2 {
            let (reply, ()) = tokio::join!(
                self.call("reviewChatLeave", json!({"thread":thread})),
                async {
                    until(|| self.app.chat_flags.slots.available_permits() == 3).await;
                    // Wait for this original getter, then release that exact framed
                    // peer operation. Controls are outside all held account scopes.
                    until(|| {
                        fs::read_to_string(self.app.core.data_dir().join("leave-events.jsonl"))
                            .unwrap_or_default()
                            .lines()
                            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
                            .filter(|v| v["method"] == "chats.get")
                            .count()
                            > if previous.is_null() { 0 } else { 1 }
                    })
                    .await;
                    self.app.core.host().call_raw("leave_fixture","chats.get",json!({"account_id":"fixture-control","chat_id":"-42","fixture_setup":true,"phase":"chats.get","action":"release"}),None).await.unwrap();
                }
            );
            assert_eq!(reply["ok"], true, "{reply}");
            assert_eq!(reply["value"]["canLeave"], true, "{reply}");
            if !previous.is_null() {
                assert_ne!(previous["context"], reply["value"]["context"]);
            }
            previous = reply["value"].clone();
            until(|| self.app.chat_flags.slots.available_permits() == 4).await;
        }
        self.account("pending-owner").await;
        let review = self
            .call("reviewPinnedOrder", json!({"accountId":"pending-owner"}))
            .await;
        assert_eq!(review["value"]["canReorder"], true, "{review}");
        until(|| self.app.chat_flags.slots.available_permits() == 4).await;
        let pending=self.call("reorderPinnedChats",json!({"accountId":"pending-owner","context":review["value"]["context"],"itemIds":Fixture::desired(&review["value"])})).await;
        assert_eq!(pending["value"]["status"], "pending", "{pending}");
        until(|| self.count("chats.reorder_pinned") == 1).await;
        HeldScopes {
            pinned,
            leave: previous,
            pending: pending["value"].clone(),
        }
    }
    async fn assert_held(&self, held: &HeldScopes, rpc: usize) {
        {
            let state = self.app.chat_flags.state();
            assert!(
                state
                    .pinned_reviews
                    .get(held.pinned["context"].as_str().unwrap())
                    .is_some_and(Proof::live)
            );
            assert!(
                state
                    .leave_reviews
                    .get(held.leave["context"].as_str().unwrap())
                    .is_some_and(|p| p.live())
            );
            assert_eq!(
                receipt(&state, held.pending["attempt"].as_str().unwrap()).unwrap(),
                held.pending
            );
            assert!(
                !state.pinned_receipts[held.pending["attempt"].as_str().unwrap()]
                    .watch
                    .cancel
                    .is_cancelled()
            );
        }
        assert_eq!(
            self.rpc_count(),
            rpc,
            "rejection of a retained lookup must publish no RPC"
        );
        assert_eq!(
            self.app.chat_flags.slots.available_permits(),
            3,
            "same original pending ACK stays owned"
        );
        assert_eq!(self.status(&held.pending["attempt"]).await, held.pending);
    }
    async fn finish_held(&self, held: &HeldScopes) {
        self.control("chats.reorder_pinned", "valid").await;
        assert_eq!(
            self.settled(&held.pending["attempt"]).await["status"],
            "acknowledged"
        );
        self.app.shutdown().await;
    }
}
fn no_notices(rx: &mut broadcast::Receiver<crate::Invalidation>) {
    // Storage-row readiness and events::pump advance independently. As observed
    // in the earlier own-profile CI fixture, only these late startup Account
    // notices are orthogonal; every authority notice remains forbidden.
    loop {
        match rx.try_recv() {
            Ok(crate::Invalidation::Account { account_id })
                if matches!(
                    account_id.as_str(),
                    "owner" | "leave-owner" | "pending-owner"
                ) => {}
            Err(broadcast::error::TryRecvError::Empty) => return,
            other => panic!("pure rejection emitted an authority or unexpected event: {other:?}"),
        }
    }
}
async fn rejection_socket(
    f: &Fixture,
    operations: crate::development_transport::Operations,
    blockers: usize,
    duplicate: bool,
    method: &str,
    params: Value,
) -> Option<Value> {
    use crate::development_transport::dispatch_frames_admitted;
    use futures_util::{SinkExt, StreamExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let app = f.app.clone();
    let admission = f.app.clone();
    let events = f.app.subscribe();
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    let held = gate.clone();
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
                let gate = held.clone();
                async move {
                    if value["method"] == "inventory" {
                        let _permit = gate.acquire().await.unwrap();
                    }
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
    for index in 0..blockers {
        socket
            .send(tokio_tungstenite::tungstenite::Message::text(
                json!({"id":format!("block-{index}"),"request":{"method":"inventory","params":{}}})
                    .to_string(),
            ))
            .await
            .unwrap();
    }
    if blockers > 0 {
        until(|| {
            operations.0.available_permits()
                == crate::development_transport::Operations::LIMIT as usize - blockers
        })
        .await;
    }
    let id = if duplicate {
        "block-0"
    } else {
        "pure-rejected"
    };
    socket
        .send(tokio_tungstenite::tungstenite::Message::text(
            json!({"id":id,"request":{"method":method,"params":params}}).to_string(),
        ))
        .await
        .unwrap();
    let reply = if blockers == 0 {
        let reply = socket_reply(&mut socket, id).await;
        assert_eq!(reply["ok"], false);
        assert_eq!(reply["error"]["code"], "unavailable");
        // Operations saturation returns busy on this fresh socket without
        // disconnecting it. Closing it later cannot explain lost other scopes.
        socket
            .send(tokio_tungstenite::tungstenite::Message::Ping(
                vec![7].into(),
            ))
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Some(Ok(tokio_tungstenite::tungstenite::Message::Pong(bytes))) =
                    socket.next().await
                {
                    assert_eq!(bytes.as_ref(), &[7]);
                    break;
                }
            }
        })
        .await
        .unwrap();
        socket.close(None).await.unwrap();
        Some(reply)
    } else {
        None
    };
    let _ = tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .unwrap()
        .unwrap();
    drop(socket);
    gate.add_permits(blockers);
    if blockers > 0 {
        operations.drain().await;
    }
    reply
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn consumer_c1_exhausted_global_operations_reject_each_pure_method_without_revoking_other_original_scopes()
 {
    use crate::development_transport::Operations;
    let f = Fixture::create("valid", true).await;
    let held = f.held_rejection_scopes().await;
    let mut first = f.app.subscribe();
    let mut second = f.app.subscribe();
    let operations = Operations::new();
    let full = operations
        .0
        .clone()
        .acquire_many_owned(Operations::LIMIT)
        .await
        .unwrap();
    for (method, params) in retained_requests() {
        let rpc = f.rpc_count();
        let reply = rejection_socket(&f, operations.clone(), 0, false, method, params)
            .await
            .unwrap();
        assert_eq!(reply["error"]["message"], "The service is busy.");
        no_notices(&mut first);
        no_notices(&mut second);
        f.assert_held(&held, rpc).await;
    }
    drop(full);
    operations.drain().await;
    no_notices(&mut first);
    no_notices(&mut second);
    f.finish_held(&held).await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn consumer_c1_active_id_and_sixteen_capacity_reject_each_pure_method_without_revoking_other_scopes()
 {
    use crate::development_transport::Operations;
    for (blockers, duplicate) in [(1, true), (16, false)] {
        let f = Fixture::create("valid", true).await;
        let held = f.held_rejection_scopes().await;
        let mut first = f.app.subscribe();
        let mut second = f.app.subscribe();
        for (method, params) in retained_requests() {
            let rpc = f.rpc_count();
            let reply =
                rejection_socket(&f, Operations::new(), blockers, duplicate, method, params).await;
            assert!(
                reply.is_none(),
                "active-ID/capacity branch disconnects without dispatch"
            );
            no_notices(&mut first);
            no_notices(&mut second);
            f.assert_held(&held, rpc).await;
        }
        f.finish_held(&held).await;
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn consumer_c1_genuine_final_failure_consumes_kept_original_scope_without_fencing_unrelated_owners()
 {
    use crate::development_transport::Operations;
    for (blockers, duplicate) in [(0, false), (1, true), (16, false)] {
        let f = Fixture::create("valid", true).await;
        let held = f.held_rejection_scopes().await;
        let mut first = f.app.subscribe();
        let mut second = f.app.subscribe();
        let rpc = f.rpc_count();
        let operations = Operations::new();
        let full = if blockers == 0 {
            Some(
                operations
                    .0
                    .clone()
                    .acquire_many_owned(Operations::LIMIT)
                    .await
                    .unwrap(),
            )
        } else {
            None
        };
        let reply=rejection_socket(&f,operations.clone(),blockers,duplicate,"reorderPinnedChats",json!({"accountId":"owner","context":held.pinned["context"],"itemIds":Fixture::desired(&held.pinned)})).await;
        if let Some(reply) = reply {
            assert_eq!(reply["error"]["retrySafe"], false);
        }
        drop(full);
        operations.drain().await;
        {
            let state = f.app.chat_flags.state();
            assert!(
                !state
                    .pinned_reviews
                    .contains_key(held.pinned["context"].as_str().unwrap())
            );
            assert!(
                state
                    .leave_reviews
                    .get(held.leave["context"].as_str().unwrap())
                    .is_some_and(|p| p.live())
            );
            assert_eq!(
                receipt(&state, held.pending["attempt"].as_str().unwrap()).unwrap(),
                held.pending
            );
        }
        // Original admission and its rejection replay each use the same narrow
        // account and notice sets. No broad sentinel-derived global fence.
        assert_eq!(notices(&mut first), vec!["owner"]);
        assert_eq!(notices(&mut second), vec!["owner"]);
        assert_eq!(f.rpc_count(), rpc);
        assert_eq!(f.count("chats.reorder_pinned"), 1);
        f.finish_held(&held).await;
    }
}
#[test]
fn consumer_c1_original_replay_classification_rejects_mixed_ancestors_and_does_not_invent_global_purity()
 {
    for (method, params) in retained_requests() {
        let raw = json!({"id":"original","request":{"method":method,"params":params}}).to_string();
        assert!(crate::wire::retained_lookup_raw(&raw));
    }
    for raw in [
        "",
        r#"{"request":{"method":"discardGroupPhotoSelection","params":{"accountId":"owner"}}}"#,
        r#"{"method":"getOwnProfile","request":{"method":"pinnedOrderStatus","params":{"attempt":"a"}}}"#,
        r#"{"request":{"method":"pinnedOrderStatus","metho\u0064":"reorderPinnedChats","params":{"accountId":"owner"}}}"#,
    ] {
        assert!(!crate::wire::retained_lookup_raw(raw), "{raw}");
    }
    assert_eq!(
        crate::wire::pinned_order_raw_scope(
            r#"{"id":"original","request":{"method":"reorderPinnedChats","params":{"accountId":"owner","context":"a","itemIds":[]}}}"#
        ),
        Some(Some("owner".into()))
    );
    assert_eq!(
        crate::wire::pinned_order_raw_scope(
            r#"{"request":{"method":"reorderPinnedChats","params":{"accountId":"owner","accountId":"other"}}}"#
        ),
        Some(None)
    );
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn consumer_c1_unknown_first_ingress_still_fences_original_authority_and_preserves_owned_drain()
 {
    let f = Fixture::create("valid", true).await;
    let held = f.held_rejection_scopes().await;
    let rpc = f.rpc_count();
    let unknown = f.app.admit_transport_frame("");
    assert!(!unknown.transport_origin.as_ref().unwrap().authority_neutral);
    assert_eq!(unknown.transport_origin.as_ref().unwrap().scope, Some(None));
    assert!(
        !f.app
            .chat_flags
            .state()
            .pinned_reviews
            .contains_key(held.pinned["context"].as_str().unwrap())
    );
    assert!(
        !f.app
            .chat_flags
            .state()
            .leave_reviews
            .contains_key(held.leave["context"].as_str().unwrap())
    );
    assert_eq!(
        f.status(&held.pending["attempt"]).await["status"],
        "unknown"
    );
    assert_eq!(f.rpc_count(), rpc);
    assert_eq!(f.app.chat_flags.slots.available_permits(), 3);
    f.control("chats.reorder_pinned", "valid").await;
    until(|| f.app.chat_flags.slots.available_permits() == 4).await;
    assert_eq!(
        f.status(&held.pending["attempt"]).await["status"],
        "unknown"
    );
    f.app.shutdown().await;
}
