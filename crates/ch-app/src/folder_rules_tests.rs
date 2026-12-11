//! Actual isolated App/Core/Host source regressions, executed in Actions only.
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
            include_bytes!("../tests/fixtures/folder_rules_plugin.py"),
        )
        .unwrap();
        fs::write(plugin.join("plugin.json"),json!({"id":"fixture","name":"Synthetic rules","version":"0.0.1","api_version":"1.15.0","entry":["python3","-I","./peer.py"],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
        if leave_peer {
            let leave = dir.path().join("plugins/leave_fixture");
            fs::create_dir_all(&leave).unwrap();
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
            .insert("CH_TEST_FOLDER_RULES_MODE".into(), mode.into());
        config.host.env.insert(
            "CH_TEST_FOLDER_RULES_LOG".into(),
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
        f.account("owner", "fixture").await;
        f
    }
    async fn account(&self, id: &str, plugin: &str) {
        self.app
            .core
            .accounts()
            .add(
                NewAccount::new(plugin)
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
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|v| v["method"] == method)
            .collect()
    }
    fn count(&self, method: &str) -> usize {
        self.events(method).len()
    }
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
    async fn control(&self, method: &str, action: &str) {
        let id = self.events(method).last().unwrap()["id"].clone();
        self.app.core.host().call_raw("fixture","chats.get",json!({"account_id":"fixture-control","chat_id":"-42","fixture_folder_rules_control":true,"request_id":id,"action":action}),None).await.unwrap();
    }
    async fn call(&self, method: &str, params: Value) -> Value {
        self.app
            .request_raw(json!({"method":method,"params":params}).to_string())
            .await
    }
    async fn review(&self) -> Value {
        self.review_for("owner").await
    }
    async fn review_for(&self, account: &str) -> Value {
        let reply = self
            .call(
                "reviewFolderRules",
                json!({"accountId":account,"folderId":"2"}),
            )
            .await;
        assert_eq!(reply["ok"], true, "{reply}");
        assert_eq!(reply["value"]["canEdit"], true, "{reply}");
        until(|| self.app.chat_flags.slots.available_permits() == 4).await;
        reply["value"].clone()
    }
    async fn update(&self, view: &Value, changes: Value) -> Value {
        let reply = self
            .call(
                "setChatFolderRules",
                json!({"accountId":view["accountId"],"context":view["context"],"changes":changes}),
            )
            .await;
        assert_eq!(reply["ok"], true, "{reply}");
        assert_eq!(reply["value"]["status"], "pending", "{reply}");
        reply["value"].clone()
    }
    async fn status(&self, attempt: &Value) -> Value {
        self.call("folderRulesStatus", json!({"attempt":attempt}))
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
        if let crate::Invalidation::FolderRulesInvalidated { account_id } = value {
            ids.push(account_id);
        }
    }
    ids
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn original_counted_read_partial_final_and_matching_ack_without_cached_folder_or_conversation()
 {
    let f = Fixture::new("valid").await;
    let before = f
        .app
        .read(|db| Ok(ch_core::ingest::folder_snapshot(db.conn(), "owner")?.revision))
        .await
        .unwrap();
    let view = f.review().await;
    assert_eq!(view.as_object().unwrap().len(), 8);
    assert_eq!(view["folderId"], "2");
    assert_eq!(view["folderTitle"], "Original folder");
    assert_eq!(
        view["referenceCounts"],
        json!({"included":1,"pinned":0,"excluded":0})
    );
    assert!(opaque(view["context"].as_str().unwrap()));
    assert!(
        f.app
            .read(|db| Ok(ch_db::get_conversation(db.conn(), "owner", "2")?.is_none()))
            .await
            .unwrap()
    );
    let pending = f.update(&view, json!({"excludeMuted":true})).await;
    until(|| f.count("folders.set_rules") == 1).await;
    let raw = f.events("folders.set_rules").pop().unwrap();
    assert_eq!(raw["params"]["rules"], json!({"exclude_muted":true}));
    assert_eq!(raw["params"]["folder_id"], "2");
    assert_eq!(
        raw["params"]["review"]["read_id"],
        f.events("folders.preview_rules")[0]["id"]
    );
    assert_eq!(f.status(&pending["attempt"]).await, pending);
    f.control("folders.set_rules", "valid").await;
    assert_eq!(
        f.settled(&pending["attempt"]).await["status"],
        "acknowledged"
    );
    until(|| f.app.chat_flags.slots.available_permits() == 4).await;
    assert_eq!(f.count("folders.preview_rules"), 1);
    assert_eq!(f.count("folders.set_rules"), 1);
    assert_eq!(
        f.app
            .read(|db| Ok(ch_core::ingest::folder_snapshot(db.conn(), "owner")?.revision))
            .await
            .unwrap(),
        before
    );
    assert!(
        f.app
            .read(|db| Ok(ch_db::list_conversations(db.conn(), "owner", None)?.is_empty()))
            .await
            .unwrap()
    );
    f.app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_supplied_key_must_change_and_renderer_overrides_never_dispatch() {
    for changes in [
        json!({}),
        json!({"excludeMuted":false}),
        json!({"excludeMuted":true,"excludeRead":false}),
        json!({"includeKinds":["contacts"]}),
        json!({"includeKinds":["bots","groups"]}),
        json!({"includeKinds":["contacts","contacts"]}),
        json!({"includeKinds":["unknown"]}),
        json!({"excludeMuted":null}),
        json!({"excludeMuted":1}),
        json!({"referenceCounts":{"included":2,"pinned":0,"excluded":0}}),
        json!({"folderId":"3","excludeMuted":true}),
        json!({"exclude_chat_ids":[],"excludeMuted":true}),
    ] {
        let f = Fixture::new("valid").await;
        let view = f.review().await;
        let reply = f
            .call(
                "setChatFolderRules",
                json!({"accountId":"owner","context":view["context"],"changes":changes}),
            )
            .await;
        assert_eq!(reply["ok"], false, "{changes}: {reply}");
        assert_eq!(f.count("folders.set_rules"), 0);
        assert!(f.app.chat_flags.state().folder_rules_reviews.is_empty());
        f.app.shutdown().await;
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn all_eight_bits_toggle_on_and_off_with_only_the_supplied_changed_field() {
    for (mode, on) in [("all_off", true), ("all_on", false)] {
        for field in [
            "contacts",
            "non_contacts",
            "groups",
            "channels",
            "bots",
            "excludeMuted",
            "excludeRead",
            "excludeArchived",
        ] {
            let f = Fixture::new(mode).await;
            let view = f.review().await;
            let changes = if ch_protocol::folder_rules::KINDS.contains(&field) {
                let kinds = ch_protocol::folder_rules::KINDS
                    .into_iter()
                    .filter(|kind| if on { *kind == field } else { *kind != field })
                    .collect::<Vec<_>>();
                json!({"includeKinds":kinds})
            } else {
                json!({(field):on})
            };
            let pending = f.update(&view, changes).await;
            until(|| f.count("folders.set_rules") == 1).await;
            assert_eq!(
                f.events("folders.set_rules")[0]["params"]["rules"]
                    .as_object()
                    .unwrap()
                    .len(),
                1
            );
            f.control("folders.set_rules", "valid").await;
            assert_eq!(
                f.settled(&pending["attempt"]).await["status"],
                "acknowledged"
            );
            f.app.shutdown().await;
        }
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn immutable_original_reference_facts_guard_expressions_despite_empty_partial_cache() {
    for mode in ["valid", "pin_refs", "max_refs"] {
        let f = Fixture::new(mode).await;
        let view = f.review().await;
        let pending = f.update(&view, json!({"includeKinds":[]})).await;
        until(|| f.count("folders.set_rules") == 1).await;
        f.control("folders.set_rules", "valid").await;
        assert_eq!(
            f.settled(&pending["attempt"]).await["status"],
            "acknowledged"
        );
        f.app.shutdown().await;
    }
    for (mode, changes, allowed) in [
        ("no_refs", json!({"includeKinds":[]}), false),
        ("exclude_refs", json!({"includeKinds":[]}), false),
        (
            "no_refs",
            json!({"includeKinds":["contacts","non_contacts","groups","channels","bots"],"excludeArchived":true}),
            false,
        ),
        (
            "exclude_refs",
            json!({"includeKinds":["contacts","non_contacts","groups","channels","bots"],"excludeArchived":true}),
            true,
        ),
    ] {
        let f = Fixture::new(mode).await;
        let view = f.review().await;
        let reply = f
            .call(
                "setChatFolderRules",
                json!({"accountId":"owner","context":view["context"],"changes":changes}),
            )
            .await;
        assert_eq!(reply["ok"], allowed, "{mode}: {reply}");
        if allowed {
            until(|| f.count("folders.set_rules") == 1).await;
            f.control("folders.set_rules", "valid").await;
            assert_eq!(
                f.settled(&reply["value"]["attempt"]).await["status"],
                "acknowledged"
            );
        } else {
            assert_eq!(f.count("folders.set_rules"), 0);
        }
        assert_eq!(f.count("folders.preview_rules"), 1);
        f.app.shutdown().await;
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn exact_support_and_canonical_selector_are_required_before_native_preview() {
    for mode in [
        "bool_cap",
        "extra_cap",
        "wrong_fields",
        "old_api",
        "missing_matching",
        "preview_false",
        "readonly",
    ] {
        let f = Fixture::new(mode).await;
        let reply = f
            .call(
                "reviewFolderRules",
                json!({"accountId":"owner","folderId":"2"}),
            )
            .await;
        assert_eq!(reply["ok"], true, "{mode}: {reply}");
        assert_eq!(reply["value"]["canEdit"], false);
        for key in ["folderTitle", "rules", "referenceCounts", "context"] {
            assert_eq!(reply["value"][key], Value::Null, "{key}");
        }
        assert!(f.app.chat_flags.state().folder_rules_reviews.is_empty());
        assert_eq!(f.count("folders.set_rules"), 0);
        f.app.shutdown().await;
    }
    let f = Fixture::new("valid").await;
    for id in ["0", "1", "02", "-2", "2147483648", "local:2", "inbox"] {
        assert_eq!(
            f.call(
                "reviewFolderRules",
                json!({"accountId":"owner","folderId":id})
            )
            .await["ok"],
            false
        );
    }
    assert_eq!(f.count("folders.preview_rules"), 0);
    f.app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn original_raw_duplicate_ancestors_and_direct_value_cannot_create_reviewed_authority() {
    let f = Fixture::new("valid").await;
    let view = f.review().await;
    for raw in [
        r#"{"method":"reviewFolderRules","method":"inventory","params":{"accountId":"owner","folderId":"2"}}"#,
        r#"{"method":"reviewFolderRules","params":{"accountId":"owner","accountId":"other","folderId":"2"}}"#,
        r#"{"method":"setChatFolderRules","params":{"accountId":"owner","context":"a","changes":{"excludeMuted":false,"excludeMuted":true}}}"#,
        r#"{"method":"reviewFolderRules","params":{"accountId":"owner","folderId":"2"},"params":{"accountId":"other","folderId":"2"}}"#,
    ] {
        assert_eq!(f.app.request_raw(raw.into()).await["ok"], false);
    }
    assert!(
        !f.app
            .chat_flags
            .state()
            .folder_rules_reviews
            .contains_key(view["context"].as_str().unwrap())
    );
    assert_eq!(
        f.app
            .request(
                json!({"method":"reviewFolderRules","params":{"accountId":"owner","folderId":"2"}})
            )
            .await["ok"],
        false
    );
    assert_eq!(f.count("folders.preview_rules"), 1);
    assert_eq!(f.count("folders.set_rules"), 0);
    f.app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn malformed_count_and_required_null_preview_never_publish_or_release_real_work() {
    for action in [
        "read_bad_counts",
        "read_fraction_counts",
        "read_missing_counts",
        "read_null_counts",
        "read_empty_expression",
        "read_main_equivalent",
        "read_wrong_folder",
        "read_wrong_id",
        "read_missing",
        "nested_duplicate",
        "read_frame_padding",
    ] {
        let f = Fixture::new("hold_reads").await;
        let app = f.app.clone();
        let task = tokio::spawn(async move {
            app.request_raw(
                json!({"method":"reviewFolderRules","params":{"accountId":"owner","folderId":"2"}})
                    .to_string(),
            )
            .await
        });
        until(|| f.count("folders.preview_rules") == 1).await;
        f.control("folders.preview_rules", action).await;
        let reply = task.await.unwrap();
        assert_ne!(reply["value"]["canEdit"], true, "{action}: {reply}");
        assert!(f.app.chat_flags.state().folder_rules_reviews.is_empty());
        assert_eq!(f.app.chat_flags.slots.available_permits(), 3);
        f.control("folders.preview_rules", "valid").await;
        until(|| f.app.chat_flags.slots.available_permits() == 4).await;
        f.app.shutdown().await;
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn unknown_receipt_never_heals_from_later_frame_and_retains_actual_worker_until_owned_drain()
{
    for action in [
        "empty",
        "false",
        "wrong_tuple",
        "unmarked",
        "later_state",
        "nested_duplicate",
        "foreign_id",
    ] {
        let f = Fixture::new("valid").await;
        let view = f.review().await;
        let pending = f.update(&view, json!({"excludeMuted":true})).await;
        until(|| f.count("folders.set_rules") == 1).await;
        f.control("folders.set_rules", action).await;
        // A foreign ID is not a response at all; explicit external admission
        // revokes adoption without releasing the original actual sender owner.
        if action == "foreign_id" {
            f.app.chat_flags.invalidate_folder_rules_account(
                &f.app.core,
                Some("owner"),
                None,
                &crate::RequestAdmission::new(),
            );
        }
        assert_eq!(f.settled(&pending["attempt"]).await["status"], "unknown");
        assert_eq!(f.app.chat_flags.slots.available_permits(), 3);
        f.control("folders.set_rules", "valid").await;
        until(|| f.app.chat_flags.slots.available_permits() == 4).await;
        assert_eq!(f.status(&pending["attempt"]).await["status"], "unknown");
        assert_eq!(f.count("folders.set_rules"), 1);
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
            "discardFolderRules",
            json!({"accountId":"owner","context":old["context"]}),
        ),
        ("pinnedOrderStatus", json!({"attempt":"e".repeat(32)})),
        (
            "discardPinnedOrder",
            json!({"accountId":"request-only","context":"d".repeat(32)}),
        ),
        ("folderRulesStatus", json!({"attempt":"e".repeat(32)})),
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
                .folder_rules_reviews
                .contains_key(view["context"].as_str().unwrap())
        );
    }
    let p = f.update(&view, json!({"excludeMuted":true})).await;
    until(|| f.count("folders.set_rules") == 1).await;
    assert_eq!(notices(&mut a), vec!["owner"]);
    assert_eq!(notices(&mut b), vec!["owner"]);
    for (method, params) in [
        (
            "discardFolderRules",
            json!({"accountId":"owner","context":view["context"]}),
        ),
        ("folderRulesStatus", json!({"attempt":p["attempt"]})),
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
    f.control("folders.set_rules", "valid").await;
    assert_eq!(f.settled(&p["attempt"]).await["status"], "acknowledged");
    f.app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn raw_duplicate_accounts_and_method_ancestors_fence_original_held_read_before_failed_validation()
 {
    for raw in [
        r#"{"request":{"method":"reviewFolderRules","params":{"accountId":"owner","accountId":"other"}}}"#,
        r#"{"method":"getOwnProfile","request":{"method":"folderRulesStatus","params":{"accountId":"owner","attempt":"a"}}}"#,
        r#"{"request":{"method":"folderRulesStatus","metho\u0064":"updateOwnProfile","params":{"accountId":"owner"}}}"#,
    ] {
        let f = Fixture::new("hold_reads").await;
        let mut a = f.app.subscribe();
        let mut b = f.app.subscribe();
        let app = f.app.clone();
        let held = tokio::spawn(async move {
            app.request_raw(
                json!({"method":"reviewFolderRules","params":{"accountId":"owner","folderId":"2"}})
                    .to_string(),
            )
            .await
        });
        until(|| f.count("folders.preview_rules") == 1).await;
        assert_eq!(notices(&mut a), vec!["owner"]);
        assert_eq!(notices(&mut b), vec!["owner"]);
        let original = f.app.admit_transport_frame(raw);
        let _ = f.app.admit_transport_frame_reused("", Some(&original));
        assert_eq!(notices(&mut a), vec!["owner"]);
        assert_eq!(notices(&mut b), vec!["owner"]);
        f.control("folders.preview_rules", "valid").await;
        assert_ne!(held.await.unwrap()["value"]["canEdit"], true);
        assert_eq!(f.count("folders.set_rules"), 0);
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
                .folder_rules_reviews
                .contains_key(view["context"].as_str().unwrap())
        );
        f.app.shutdown().await;
    }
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
    let rejected = f
        .call(
            "setChatFolderRules",
            json!({"accountId":"owner","context":view["context"],"changes":{"excludeMuted":true}}),
        )
        .await;
    assert_eq!(rejected["ok"], false);
    assert_eq!(f.count("folders.set_rules"), 0);
    assert!(f.app.chat_flags.state().folder_rules_reviews.is_empty());
    drop(slots);
    let user = f.app.pinned.retain_chat_leave_account("owner").unwrap();
    let rejected = f
        .call(
            "reviewFolderRules",
            json!({"accountId":"owner","folderId":"2"}),
        )
        .await;
    assert_eq!(rejected["ok"], false);
    drop(user);
    let view = f.review().await;
    let original = f.app.chat_flags.state().folder_rules_reviews[view["context"].as_str().unwrap()]
        .watch
        .expires;
    let pending = f.update(&view, json!({"excludeMuted":true})).await;
    assert_eq!(
        f.app.chat_flags.state().folder_rules_receipts[pending["attempt"].as_str().unwrap()]
            .watch
            .expires,
        original
    );
    until(|| f.count("folders.set_rules") == 1).await;
    f.control("folders.set_rules", "valid").await;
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
        let before = f.count("folders.set_rules");
        let pending = f.update(&view, json!({"excludeMuted":true})).await;
        until(|| f.count("folders.set_rules") == before + 1).await;
        f.control("folders.set_rules", "valid").await;
        assert_eq!(
            f.settled(&pending["attempt"]).await["status"],
            "acknowledged"
        );
        until(|| f.app.chat_flags.slots.available_permits() == 4).await;
    }
    let before = f.count("folders.preview_rules");
    assert_eq!(f.app.chat_flags.state().group_proof_count(), LIMIT);
    let rejected = f
        .call(
            "reviewFolderRules",
            json!({"accountId":"owner","folderId":"2"}),
        )
        .await;
    assert_eq!(rejected["ok"], false);
    assert_eq!(f.count("folders.preview_rules"), before);
    // Existing chat-settings producer sees the SAME combined64 budget. The row
    // is fixture data for that sibling, never folder-rule authority.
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
    assert_eq!(f.app.chat_flags.state().folder_rules_receipts.len(), LIMIT);
    assert_eq!(f.app.chat_flags.state().group_proof_count(), LIMIT);
    f.app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn original_provisional_expiry_revokes_without_another_request_but_keeps_actual_until_original_drain()
 {
    let f = Fixture::new("hold_reads").await;
    let app = f.app.clone();
    let mut admission = crate::RequestAdmission::new();
    admission.started = Instant::now() - TTL + Duration::from_secs(2);
    let raw = json!({"method":"reviewFolderRules","params":{"accountId":"owner","folderId":"2"}})
        .to_string();
    app.admit_folder_rules_raw(&raw, &admission);
    let held = tokio::spawn(async move {
        app.request_with_admitted_liveness(Value::String(raw), CancellationToken::new(), admission)
            .await
    });
    until(|| f.count("folders.preview_rules") == 1).await;
    assert_eq!(f.app.chat_flags.state().group_proof_count(), 1);
    until(|| f.app.chat_flags.state().folder_rules_watches.is_empty()).await;
    assert_ne!(held.await.unwrap()["value"]["canEdit"], true);
    assert_eq!(
        f.app.chat_flags.slots.available_permits(),
        3,
        "expiry cannot free original writer/reader owner"
    );
    f.control("folders.preview_rules", "valid").await;
    until(|| f.app.chat_flags.slots.available_permits() == 4).await;
    assert!(f.app.chat_flags.state().folder_rules_reviews.is_empty());
    f.app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn caller_loss_retains_unknown_and_original_root_removal_veto_until_genuine_settlement() {
    let f = Fixture::new("valid").await;
    let view = f.review().await;
    let caller = CancellationToken::new();
    let raw=json!({"method":"setChatFolderRules","params":{"accountId":"owner","context":view["context"],"changes":{"excludeMuted":true}}}).to_string();
    let p = f
        .app
        .request_with_creation_liveness(Value::String(raw), caller.clone())
        .await;
    assert_eq!(p["ok"], true, "{p}");
    until(|| f.count("folders.set_rules") == 1).await;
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
        f.control("folders.set_rules", "valid").await;
        let result = removing.await.unwrap();
        assert!(
            result.is_ok() || matches!(result, Err(ch_core::runtime::RuntimeError::SourceInUse))
        );
    }
    if f.app.chat_flags.slots.available_permits() != 4 {
        f.control("folders.set_rules", "valid").await;
    }
    until(|| f.app.chat_flags.slots.available_permits() == 4).await;
    assert_eq!(f.status(&attempt).await["status"], "unknown");
    assert_eq!(f.count("folders.set_rules"), 1);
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
        "reviewFolderRules",
        json!({"accountId":"owner","folderId":"2"}),
    )
    .await;
    assert_eq!(old["value"]["canEdit"], true);
    assert_eq!(
        socket_call(
            &mut socket,
            "discard",
            "discardFolderRules",
            json!({"accountId":"owner","context":old["value"]["context"]})
        )
        .await,
        json!({"ok":true,"value":null})
    );
    until(|| f.app.chat_flags.slots.available_permits() == 4).await;
    let view = socket_call(
        &mut socket,
        "review",
        "reviewFolderRules",
        json!({"accountId":"owner","folderId":"2"}),
    )
    .await;
    assert_eq!(view["value"]["canEdit"], true);
    until(|| f.app.chat_flags.slots.available_permits() == 4).await;
    socket.send(tokio_tungstenite::tungstenite::Message::text(json!({"id":"lost-final","request":{"method":"setChatFolderRules","params":{"accountId":"owner","context":view["value"]["context"],"changes":{"excludeMuted":true}}}}).to_string())).await.unwrap();
    until(|| f.count("folders.set_rules") == 1).await;
    // Original receipt identity is read from the retained ledger only to model
    // losing the socket reply before the client can observe it.
    let attempt = json!(
        f.app
            .chat_flags
            .state()
            .folder_rules_receipts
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
    f.control("folders.set_rules", "valid").await;
    until(|| f.app.chat_flags.slots.available_permits() == 4).await;
    assert_eq!(f.status(&attempt).await, remembered);
    assert_eq!(f.count("folders.set_rules"), 1);
    f.app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn duplicate_original_read_id_collision_revokes_that_original_before_final_not_equal_items() {
    let f = Fixture::new("valid").await;
    let view = f.review().await;
    let id = f.events("folders.preview_rules")[0]["id"].clone();
    f.app.core.host().call_raw("fixture","chats.get",json!({"account_id":"fixture-control","chat_id":"-42","fixture_folder_rules_control":true,"request_id":id,"action":"old_alias"}),None).await.unwrap();
    let rejected = f
        .call(
            "setChatFolderRules",
            json!({"accountId":"owner","context":view["context"],"changes":{"excludeMuted":true}}),
        )
        .await;
    assert_eq!(rejected["ok"], false);
    assert_eq!(f.count("folders.set_rules"), 0);
    let current = f.review().await;
    assert_ne!(current["context"], view["context"]);
    let p = f.update(&current, json!({"excludeMuted":true})).await;
    until(|| f.count("folders.set_rules") == 1).await;
    f.control("folders.set_rules", "valid").await;
    assert_eq!(f.settled(&p["attempt"]).await["status"], "acknowledged");
    f.app.shutdown().await;
}

// CONSUMER-C1: rejection replay must keep original purity and scope. These use
// the actual production socket dispatcher and original framed Host owners.
fn retained_requests() -> Vec<(&'static str, Value)> {
    vec![
        ("accountSignOutStatus",json!({"attempt":"e".repeat(32)})),
        ("discardAccountSignOut",json!({"accountId":"request-only","context":"d".repeat(32)})),
        ("pinnedOrderStatus", json!({"attempt":"e".repeat(32)})),
        (
            "discardPinnedOrder",
            json!({"accountId":"request-only","context":"d".repeat(32)}),
        ),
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
        ("folderRulesStatus", json!({"attempt":"e".repeat(32)})),
        (
            "discardFolderRules",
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
        self.account("pending-owner", "fixture").await;
        let review = self
            .call(
                "reviewFolderRules",
                json!({"accountId":"pending-owner","folderId":"2"}),
            )
            .await;
        assert_eq!(review["value"]["canEdit"], true, "{review}");
        until(|| self.app.chat_flags.slots.available_permits() == 4).await;
        let pending=self.call("setChatFolderRules",json!({"accountId":"pending-owner","context":review["value"]["context"],"changes":{"excludeMuted":true}})).await;
        assert_eq!(pending["value"]["status"], "pending", "{pending}");
        until(|| self.count("folders.set_rules") == 1).await;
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
                    .folder_rules_reviews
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
                !state.folder_rules_receipts[held.pending["attempt"].as_str().unwrap()]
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
        self.control("folders.set_rules", "valid").await;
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
        let reply=rejection_socket(&f,operations.clone(),blockers,duplicate,"setChatFolderRules",json!({"accountId":"owner","context":held.pinned["context"],"changes":{"excludeMuted":true}})).await;
        if let Some(reply) = reply {
            assert_eq!(reply["error"]["retrySafe"], false);
        }
        drop(full);
        operations.drain().await;
        {
            let state = f.app.chat_flags.state();
            assert!(
                !state
                    .folder_rules_reviews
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
        assert_eq!(f.count("folders.set_rules"), 1);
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
        r#"{"method":"getOwnProfile","request":{"method":"folderRulesStatus","params":{"attempt":"a"}}}"#,
        r#"{"request":{"method":"folderRulesStatus","metho\u0064":"setChatFolderRules","params":{"accountId":"owner"}}}"#,
    ] {
        assert!(!crate::wire::retained_lookup_raw(raw), "{raw}");
    }
    assert_eq!(
        crate::wire::pinned_order_raw_scope(
            r#"{"id":"original","request":{"method":"setChatFolderRules","params":{"accountId":"owner","context":"a","changes":{"excludeMuted":true}}}}"#
        ),
        Some(Some("owner".into()))
    );
    assert_eq!(
        crate::wire::pinned_order_raw_scope(
            r#"{"request":{"method":"setChatFolderRules","params":{"accountId":"owner","accountId":"other"}}}"#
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
            .folder_rules_reviews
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
    f.control("folders.set_rules", "valid").await;
    until(|| f.app.chat_flags.slots.available_permits() == 4).await;
    assert_eq!(
        f.status(&held.pending["attempt"]).await["status"],
        "unknown"
    );
    f.app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn new_rule_admission_fences_held_legacy_manual_read_and_refresh_before_their_projection() {
    for refresh in [false, true] {
        let f = Fixture::new("hold_legacy").await;
        let before = f
            .app
            .read(|db| Ok(ch_core::ingest::folder_snapshot(db.conn(), "owner")?.revision))
            .await
            .unwrap();
        let cached = f
            .call("listChatFolders", json!({"accountId":"owner"}))
            .await;
        assert_eq!(cached["ok"], true, "{cached}");
        let app = f.app.clone();
        let context = cached["value"]["context"].clone();
        let held = tokio::spawn(async move {
            let request = if refresh {
                json!({"method":"refreshChatFolders","params":{"accountId":"owner","context":context}})
            } else {
                json!({"method":"readFolderManagement","params":{"accountId":"owner","query":""}})
            };
            app.request_raw(request.to_string()).await
        });
        until(|| f.count("folders.list") == 1).await;
        let denied = f
            .call(
                "reviewFolderRules",
                json!({"accountId":"owner","folderId":"2"}),
            )
            .await;
        assert_eq!(
            denied["ok"], false,
            "actual legacy lane stays owned: {denied}"
        );
        assert_eq!(f.count("folders.preview_rules"), 0);
        f.control("folders.list", "valid").await;
        assert_eq!(
            held.await.unwrap()["ok"],
            false,
            "held old observation cannot publish after new rule admission"
        );
        assert!(f.app.chat_flags.state().folder_rules_reviews.is_empty());
        assert_eq!(
            f.app
                .read(|db| Ok(ch_core::ingest::folder_snapshot(db.conn(), "owner")?.revision))
                .await
                .unwrap(),
            before
        );
        assert_eq!(f.count("folders.list"), 1);
        assert_eq!(f.count("folders.set_rules"), 0);
        f.app.shutdown().await;
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_legacy_manual_or_refresh_admission_fences_held_new_read_before_busy_or_validation_refusal()
 {
    for (method, params) in [
        (
            "readFolderManagement",
            json!({"accountId":"owner","query":""}),
        ),
        (
            "createChatFolder",
            json!({"accountId":"owner","context":"old","title":"New","chatChoiceIds":[]}),
        ),
        (
            "renameChatFolder",
            json!({"accountId":"owner","folderId":"2","context":"old","title":"New"}),
        ),
        (
            "deleteChatFolder",
            json!({"accountId":"owner","folderId":"2","context":"old"}),
        ),
        (
            "setChatFolderChats",
            json!({"accountId":"owner","folderId":"2","context":"old","addChoiceIds":[],"removeMemberIds":[]}),
        ),
        (
            "refreshChatFolders",
            json!({"accountId":"owner","context":"old"}),
        ),
    ] {
        let f = Fixture::new("hold_reads").await;
        let app = f.app.clone();
        let read = tokio::spawn(async move {
            app.request_raw(
                json!({"method":"reviewFolderRules","params":{"accountId":"owner","folderId":"2"}})
                    .to_string(),
            )
            .await
        });
        until(|| f.count("folders.preview_rules") == 1).await;
        let mut first = f.app.subscribe();
        let mut second = f.app.subscribe();
        assert_eq!(f.call(method, params).await["ok"], false);
        assert_eq!(notices(&mut first), vec!["owner"]);
        assert_eq!(notices(&mut second), vec!["owner"]);
        assert_eq!(
            f.app.chat_flags.slots.available_permits(),
            3,
            "rejected sibling must not release original work"
        );
        f.control("folders.preview_rules", "valid").await;
        assert_ne!(read.await.unwrap()["value"]["canEdit"], true);
        until(|| f.app.chat_flags.slots.available_permits() == 4).await;
        assert!(f.app.chat_flags.state().folder_rules_reviews.is_empty());
        assert_eq!(f.count("folders.list"), 0);
        assert_eq!(f.count("folders.set_rules"), 0);
        f.app.shutdown().await;
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn old_manual_view_is_revoked_by_rules_but_its_fresh_setter_keeps_its_own_original_view() {
    let f = Fixture::new("valid").await;
    let manual = f
        .call(
            "readFolderManagement",
            json!({"accountId":"owner","query":""}),
        )
        .await;
    assert_eq!(manual["ok"], true, "{manual}");
    assert!(manual["value"]["context"].is_string());
    let rules = f.review().await;
    let rename = json!({"accountId":"owner","folderId":"2","context":manual["value"]["context"],"title":"Renamed"});
    assert_eq!(f.call("renameChatFolder", rename).await["ok"], false);
    assert_eq!(f.count("folders.rename"), 0);
    assert!(
        !f.app
            .chat_flags
            .state()
            .folder_rules_reviews
            .contains_key(rules["context"].as_str().unwrap())
    );
    let fresh = f
        .call(
            "readFolderManagement",
            json!({"accountId":"owner","query":""}),
        )
        .await;
    assert_eq!(fresh["ok"], true, "{fresh}");
    assert_eq!(f.call("renameChatFolder",json!({"accountId":"owner","folderId":"2","context":fresh["value"]["context"],"title":"Renamed"})).await,json!({"ok":true,"value":null}));
    assert_eq!(f.count("folders.rename"), 1);
    assert_eq!(f.count("folders.set_rules"), 0);
    f.app.shutdown().await;
}
#[test]
fn exact_closed_raw_contract_retains_only_safe_selector_context_and_partial_changes() {
    let values = [
        json!({"method":"reviewFolderRules","params":{"accountId":"owner","folderId":"2"}}),
        json!({"method":"discardFolderRules","params":{"accountId":"owner","context":"a".repeat(32)}}),
        json!({"method":"setChatFolderRules","params":{"accountId":"owner","context":"a".repeat(32),"changes":{"excludeMuted":true}}}),
        json!({"method":"folderRulesStatus","params":{"attempt":"a".repeat(32)}}),
    ];
    for value in values {
        assert!(crate::wire::parse_folder_rules(&value.to_string()).is_ok());
        for key in value["params"].as_object().unwrap().keys() {
            let mut absent = value.clone();
            absent["params"].as_object_mut().unwrap().remove(key);
            assert!(crate::wire::parse_folder_rules(&absent.to_string()).is_err());
        }
        let mut extra = value.clone();
        extra["params"]["confirmed"] = json!(true);
        assert!(crate::wire::parse_folder_rules(&extra.to_string()).is_err());
    }
    for raw in [
        r#"{"method":"setChatFolderRules","params":{"accountId":"owner","context":"c","changes":{"excludeMuted":null}}}"#,
        r#"{"method":"setChatFolderRules","params":{"accountId":"owner","context":"c","changes":{"excludeMuted":true,"excludeM\u0075ted":false}}}"#,
        r#"{"method":"reviewFolderRules","params":{"accountId":"owner","folderId":"2"},"method":"folderRulesStatus"}"#,
    ] {
        assert!(crate::wire::parse_folder_rules(raw).is_err());
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn unused_context_expires_without_a_new_request_and_human_wait_owns_no_work_slot() {
    let f = Fixture::new("valid").await;
    let mut admission = crate::RequestAdmission::new();
    admission.started = Instant::now() - TTL + Duration::from_secs(2);
    let raw = json!({"method":"reviewFolderRules","params":{"accountId":"owner","folderId":"2"}})
        .to_string();
    f.app.admit_folder_rules_raw(&raw, &admission);
    let reply = f
        .app
        .request_with_admitted_liveness(Value::String(raw), CancellationToken::new(), admission)
        .await;
    assert_eq!(reply["value"]["canEdit"], true, "{reply}");
    until(|| f.app.chat_flags.slots.available_permits() == 4).await;
    let expires = {
        let state = f.app.chat_flags.state();
        state.folder_rules_reviews[reply["value"]["context"].as_str().unwrap()]
            .watch
            .expires
    };
    assert!(expires <= Instant::now() + Duration::from_secs(2));
    until(|| f.app.chat_flags.state().folder_rules_reviews.is_empty()).await;
    assert_eq!(f.app.chat_flags.slots.available_permits(), 4);
    assert_eq!(f.count("folders.preview_rules"), 1);
    assert_eq!(f.count("folders.set_rules"), 0);
    let stale=f.call("setChatFolderRules",json!({"accountId":"owner","context":reply["value"]["context"],"changes":{"excludeMuted":true}})).await;
    assert_eq!(stale["ok"], false);
    assert_eq!(f.count("folders.set_rules"), 0);
    f.app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn account_birth_aba_cannot_restore_old_rules_context_even_after_equal_new_read() {
    let f = Fixture::new("valid").await;
    let old = f.review().await;
    f.app.core.accounts().remove("owner").await.unwrap();
    f.account("owner", "fixture").await;
    let current = f.review().await;
    assert_ne!(current["context"], old["context"]);
    f.call(
        "discardFolderRules",
        json!({"accountId":"owner","context":old["context"]}),
    )
    .await;
    assert!(
        f.app
            .chat_flags
            .state()
            .folder_rules_reviews
            .contains_key(current["context"].as_str().unwrap())
    );
    let pending = f.update(&current, json!({"excludeMuted":true})).await;
    until(|| f.count("folders.set_rules") == 1).await;
    f.control("folders.set_rules", "valid").await;
    assert_eq!(
        f.settled(&pending["attempt"]).await["status"],
        "acknowledged"
    );
    f.app.shutdown().await;
}
