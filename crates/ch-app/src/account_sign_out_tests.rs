//! Actual isolated App/Core/Host source regressions. Actions only.
//! The synthetic peer does not certify Telegram or original Native file cleanup.
use super::*;
use ch_core::{
    host::{MemorySecretStore, SecretStore},
    runtime::{CoreConfig, NewAccount, SpecDefaults},
};
use std::fs;
use tokio::sync::broadcast;

struct Fixture {
    app: Arc<App>,
    secrets: Arc<MemorySecretStore>,
}
async fn until(test: impl Fn() -> bool) {
    until_stage("unlabelled fixture condition", test).await;
}
async fn until_stage(stage: &str, test: impl Fn() -> bool) {
    tokio::time::timeout(Duration::from_secs(8), async {
        while !test() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("isolated sign-out checkpoint timed out: {stage}"));
}
impl Fixture {
    async fn new(mode: &str) -> Self {
        Self::keys(mode, &["api_hash", "proxy_username", "proxy_password"]).await
    }
    async fn keys(mode: &str, keys: &[&str]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let plugin = dir.path().join("plugins/fixture");
        fs::create_dir_all(&plugin).unwrap();
        fs::write(
            plugin.join("peer.py"),
            include_bytes!("../tests/fixtures/account_sign_out_plugin.py"),
        )
        .unwrap();
        fs::write(plugin.join("plugin.json"),json!({"id":"fixture","name":"Synthetic sign out","version":"0.0.1","api_version":"1.16.0","entry":["python3","-I","./peer.py"],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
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
        let f = Self { app, secrets };
        f.account("metadata-checkpoint").await;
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
        self.ready(id).await;
    }
    async fn ready(&self, id: &str) {
        let starts = self.trace().iter().filter(|v| {
            v["method"] == "account.start" && v["params"]["account_id"] == id
        }).count();
        assert!(starts > 0);
        tokio::time::timeout(Duration::from_secs(8), async {
            loop {
                let row = self.app.core.accounts().get(id).await.unwrap().unwrap();
                let ingested = self.trace().iter().filter(|v| v["startup_status_ack"] == id).count();
                if row.state == "connected" && row.me_user_id.as_deref() == Some("1")
                    && ingested == starts
                {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("isolated sign-out connected/self checkpoint: {id}"));
        if id != "metadata-checkpoint" {
            self.metadata_checkpoint(&format!("startup metadata drained for {id}")).await;
        }
    }
    async fn metadata_checkpoint(&self, stage: &str) {
        // Call after actual startup status ingestion is acknowledged. Its
        // ordinary foreign-account status traverses the same reader/forward_host
        // FIFO. That later exact committed event proves the preceding owner's
        // queued MetadataWork snapshot was dropped; the owner row alone cannot.
        // No owner status, private idle grant or final operation is retried.
        let marker = format!("{stage}:{}", self.trace().len());
        let mut changes = self.app.core.subscribe();
        self.app
            .core
            .host()
            .call_raw(
                "fixture",
                "chats.get",
                json!({"account_id":"fixture-control", "chat_id":"-42",
                    "fixture_metadata_checkpoint":&marker}),
                None,
            )
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(8), async {
            loop {
                match changes.recv().await.unwrap() {
                    ch_core::runtime::CoreChange::Host(ch_core::host::StateChange::Account(info))
                        if info.account_id == "metadata-checkpoint"
                            && info.detail.as_deref() == Some(marker.as_str()) =>
                    {
                        break;
                    }
                    _ => {}
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("isolated sign-out metadata FIFO checkpoint: {stage}"));
    }
    async fn writer_checkpoint(&self) {
        // The reply follows this ordinary frame through the same actual writer
        // FIFO. Earlier preview writers have finished dropping their complete
        // original consumer + trailing Host Work before this frame is read.
        // No status, original owner field, tuple, private idle grant or final is
        // changed/retried by this synthetic control.
        self.control("account.preview_sign_out", "barrier").await;
    }
    async fn final_published(&self, pending: &Value, expected: usize, stage: &str) {
        let observed = tokio::time::timeout(Duration::from_secs(8), async {
            loop {
                if self.count("account.sign_out") == expected {
                    break;
                }
                let receipt = self.status(&pending["attempt"]).await;
                assert_eq!(
                    receipt["status"], "pending",
                    "{stage}: receipt settled before original final publication: {receipt}; {}",
                    self.final_diagnostic(pending).await
                );
                tokio::task::yield_now().await;
            }
        })
        .await;
        assert!(
            observed.is_ok(),
            "{stage}: original final publication checkpoint; expected={expected}; {}",
            self.final_diagnostic(pending).await
        );
    }
    async fn final_diagnostic(&self, pending: &Value) -> String {
        // Read-only isolated evidence, never sent through a renderer response.
        let private = {
            let state = self.app.chat_flags.state();
            state.account_sign_out_receipts.get(pending["attempt"].as_str().unwrap())
                .map(|r| (r.diagnostic.clone(), r.watch.diagnostic()))
        };
        let account = pending["accountId"].as_str().unwrap();
        let row = self.app.core.accounts().get(account).await.unwrap();
        let host = self.app.core.host().account("fixture", account);
        let run = self.app.core.host().running_account_token("fixture", account);
        format!(
            "phase/watch={private:?}; finals={}; slots={}; row_present={} row_enabled={:?} row_connected={} row_original_self={}; host_present={} host_running={} host_connected={} host_original_self={}; run_present={} run_cancelled={:?}",
            self.count("account.sign_out"), self.app.chat_flags.slots.available_permits(),
            row.is_some(), row.as_ref().map(|r| r.enabled),
            row.as_ref().is_some_and(|r| r.state == "connected"),
            row.as_ref().is_some_and(|r| r.me_user_id.as_deref() == Some("1")),
            host.is_some(), host.as_ref().is_some_and(|h| matches!(h.phase, ch_core::host::AccountPhase::Running)),
            host.as_ref().is_some_and(|h| matches!(h.state, ch_protocol::events::AccountState::Connected)),
            host.as_ref().is_some_and(|h| h.me.as_ref().is_some_and(|u| u.id == "1")),
            run.is_some(), run.as_ref().map(CancellationToken::is_cancelled)
        )
    }
    fn trace(&self) -> Vec<Value> {
        fs::read_to_string(self.app.core.data_dir().join("events.jsonl"))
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
    fn last(&self, method: &str) -> i64 {
        self.trace()
            .iter()
            .rev()
            .find(|v| v["method"] == method)
            .unwrap()["id"]
            .as_i64()
            .unwrap()
    }
    async fn control(&self, method: &str, action: &str) {
        self.app.core.host().call_raw("fixture","chats.get",json!({"account_id":"fixture-control","chat_id":"-42","fixture_sign_out_control":true,"action":action,"request_id":self.last(method)}),None).await.unwrap();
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
        let value = self
            .call("reviewAccountSignOut", json!({"accountId":account}))
            .await;
        assert_eq!(value["ok"], true, "{value}");
        assert_eq!(value["value"]["canSignOut"], true, "{value}");
        until_stage(&format!("review allocation released for {account}"), || {
            self.app.chat_flags.slots.available_permits() == 4
        })
        .await;
        self.writer_checkpoint().await;
        value["value"].clone()
    }
    async fn final_for(&self, view: &Value) -> Value {
        let value = self
            .call(
                "signOutAccount",
                json!({"accountId":view["accountId"],"context":view["context"]}),
            )
            .await;
        assert_eq!(value["ok"], true, "{value}");
        assert_eq!(value["value"]["status"], "pending", "{value}");
        value["value"].clone()
    }
    async fn status(&self, attempt: &Value) -> Value {
        self.call("accountSignOutStatus", json!({"attempt":attempt}))
            .await["value"]
            .clone()
    }
    async fn settled(&self, attempt: &Value) -> Value {
        tokio::time::timeout(Duration::from_secs(8), async {
            loop {
                let value = self.status(attempt).await;
                if value["status"] != "pending" {
                    break value;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("isolated sign-out receipt settlement: {attempt}"))
    }
}
fn no_admission(rx: &mut broadcast::Receiver<crate::Invalidation>, accounts: &[&str]) {
    loop {
        match rx.try_recv() {
            // Original committed rows and the independent App relay are distinct.
            // The one synthetic setup account has its own ordinary status relay;
            // no authority/cache event or other foreign account is allowed.
            Ok(crate::Invalidation::Account { account_id })
                if accounts.contains(&account_id.as_str()) || account_id == "metadata-checkpoint" => {}
            Err(broadcast::error::TryRecvError::Empty) => return,
            other => {
                panic!("pure lookup/cleanup emitted authority/cache/wrong-scope event: {other:?}")
            }
        }
    }
}
fn one_final_admission(rx: &mut broadcast::Receiver<crate::Invalidation>, account: &str) {
    let (mut pinned, mut rules, mut sign_out, mut started) = (0, 0, 0, 0);
    // Only ordinary metadata of the exact setup account may relay late. All
    // authority/cache events still require the original final's exact account.
    loop {
        match rx.try_recv() {
            Ok(crate::Invalidation::Account { account_id })
                if account_id == account || account_id == "metadata-checkpoint" => {}
            Ok(crate::Invalidation::PinnedOrderInvalidated { account_id })
                if account_id == account =>
            {
                pinned += 1
            }
            Ok(crate::Invalidation::FolderRulesInvalidated { account_id })
                if account_id == account =>
            {
                rules += 1
            }
            Ok(crate::Invalidation::AccountSignOutInvalidated { account_id })
                if account_id == account =>
            {
                sign_out += 1
            }
            Ok(crate::Invalidation::AccountSignOutStarted { account_id })
                if account_id == account =>
            {
                started += 1
            }
            Err(broadcast::error::TryRecvError::Empty) => break,
            other => panic!("unexpected final cache or scope event: {other:?}"),
        }
    }
    assert_eq!(
        (pinned, rules, sign_out, started),
        (1, 1, 1, 1),
        "once per original raw admission"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn original_sign_out_baseline_requires_durable_suspend_callbacks_authentication_and_stop() {
    let f = Fixture::new("hold_stop").await;
    let mut changes = f.app.subscribe();
    let listing = f.app.request_raw(json!({
        "method": "listMediaJobs",
        "params": {"thread": {"accountId": "owner", "chatId": "fixture-chat", "topicId": null},
            "cursor": null, "requestKey": null}
    }).to_string()).await;
    assert_eq!(listing["ok"], true);
    let mut invalidated_review = false;
    while let Ok(change) = changes.try_recv() {
        match change {
            crate::Invalidation::AccountSignOutInvalidated { account_id } if account_id == "owner" => {
                invalidated_review = true;
            }
            crate::Invalidation::AccountSignOutStarted { .. } => panic!("a job listing cannot start sign-out"),
            _ => {}
        }
    }
    assert!(invalidated_review);
    let original_row = f.app.core.accounts().get("owner").await.unwrap().unwrap();
    let view = f.review().await;
    assert_eq!(
        f.app.core.accounts().get("owner").await.unwrap().unwrap(),
        original_row,
        "actual startup ingest and Host metadata drain precede the original full-row review"
    );
    assert_eq!(view.as_object().unwrap().len(), 5);
    assert_eq!(view["accountId"], "owner");
    assert_eq!(view["userLabel"], "Synthetic self");
    assert!(opaque(view["context"].as_str().unwrap()));
    let pending = f.final_for(&view).await;
    f.final_published(&pending, 1, "baseline original final").await;
    assert!(
        !f.app
            .core
            .accounts()
            .get("owner")
            .await
            .unwrap()
            .unwrap()
            .enabled
    );
    assert_eq!(f.status(&pending["attempt"]).await["status"], "pending");
    f.control("account.sign_out", "complete").await;
    until_stage("baseline controlled stop publication", || f.count("account.stop") == 1).await;
    assert_eq!(
        f.status(&pending["attempt"]).await["status"],
        "pending",
        "Native combined ACK alone is not owned stop completion"
    );
    let row = f.app.core.accounts().get("owner").await.unwrap().unwrap();
    assert!(!row.enabled);
    assert_eq!(row.state, "auth_required");
    assert!(f.secrets.snapshot("fixture", "owner").is_empty());
    assert_eq!(
        f.secrets
            .snapshot("fixture/settings", "owner")
            .get("api_hash")
            .map(String::as_str),
        Some("preserved Core credential")
    );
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
    f.control("account.stop", "valid").await;
    assert_eq!(
        f.settled(&pending["attempt"]).await["status"],
        "acknowledged"
    );
    until_stage("baseline final allocation release", || f.app.chat_flags.slots.available_permits() == 4).await;
    assert_eq!(f.count("account.sign_out"), 1);
    assert_eq!(f.count("account.preview_sign_out"), 1);
    assert_eq!(f.count("account.stop"), 1);
    assert!(
        f.app
            .read(|db| Ok(ch_db::get_conversation(db.conn(), "owner", "1")?.is_none()))
            .await
            .unwrap()
    );
    assert!(f.app.core.accounts().get("owner").await.unwrap().is_some());
    f.app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn empty_and_known_runtime_subsets_use_only_original_actual_callbacks() {
    for keys in [
        vec![],
        vec!["api_hash"],
        vec!["proxy_username", "proxy_password"],
    ] {
        let f = Fixture::keys("valid", &keys).await;
        let view = f.review().await;
        let pending = f.final_for(&view).await;
        f.final_published(&pending, 1, &format!("runtime subset {keys:?}")).await;
        f.control("account.sign_out", "complete").await;
        assert_eq!(
            f.settled(&pending["attempt"]).await["status"],
            "acknowledged"
        );
        let mut actual: Vec<_> = f
            .trace()
            .iter()
            .filter(|v| v["callback"].as_str().is_some_and(|k| k != "auth"))
            .map(|v| v["callback"].as_str().unwrap().to_owned())
            .collect();
        actual.sort();
        let mut expected = keys.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        expected.sort();
        assert_eq!(actual, expected);
        assert!(
            f.secrets
                .snapshot("fixture/settings", "owner")
                .contains_key("api_hash")
        );
        f.app.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn exact_profile_and_supported_required_null_distinction_refuse_before_native_final() {
    for mode in [
        "readonly",
        "old_api",
        "bool_cap",
        "extra_cap",
        "wrong_policy",
        "preview_false",
    ] {
        let f = Fixture::new(mode).await;
        let value = f
            .call("reviewAccountSignOut", json!({"accountId":"owner"}))
            .await;
        assert_eq!(value["ok"], true, "{mode}: {value}");
        let view = &value["value"];
        assert_eq!(view.as_object().unwrap().len(), 5);
        assert_eq!(view["canSignOut"], false);
        assert!(view["context"].is_null() && view["userLabel"].is_null());
        assert_eq!(f.count("account.sign_out"), 0);
        assert!(
            f.app
                .core
                .accounts()
                .get("owner")
                .await
                .unwrap()
                .unwrap()
                .enabled
        );
        f.app.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn malformed_raw_final_and_generic_value_bypass_revoke_original_context_without_dispatch() {
    for extra in [
        json!({"cleanup":true}),
        json!({"userId":"1"}),
        json!({"enabled":false}),
        json!({"review":{"proof_id":"a".repeat(64),"read_id":1}}),
    ] {
        let f = Fixture::new("valid").await;
        let view = f.review().await;
        let mut params = json!({"accountId":"owner","context":view["context"]});
        params
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert_eq!(f.call("signOutAccount", params).await["ok"], false);
        assert_eq!(
            f.call(
                "signOutAccount",
                json!({"accountId":"owner","context":view["context"]})
            )
            .await["ok"],
            false
        );
        assert_eq!(f.count("account.sign_out"), 0);
        assert!(
            f.app
                .core
                .accounts()
                .get("owner")
                .await
                .unwrap()
                .unwrap()
                .enabled
        );
        f.app.shutdown().await;
    }
    let f = Fixture::new("valid").await;
    let view = f.review().await;
    assert_eq!(f.app.request(json!({"method":"signOutAccount","params":{"accountId":"owner","context":view["context"]}})).await["ok"],false);
    assert_eq!(
        f.call(
            "signOutAccount",
            json!({"accountId":"owner","context":view["context"]})
        )
        .await["ok"],
        false
    );
    assert_eq!(f.count("account.sign_out"), 0);
    f.app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn raw_duplicate_accounts_and_escaped_method_ancestors_fence_a_held_read() {
    for raw in [
        r#"{"method":"reviewAccountSignOut","params":{"accountId":"owner","accountId":"other"}}"#,
        r#"{"method":"accountSignOutStatus","metho\u0064":"reviewAccountSignOut","params":{"accountId":"owner"}}"#,
        r#"{"method":"reviewAccountSignOut","request":{"method":"accountSignOutStatus","params":{"accountId":"owner"}}}"#,
    ] {
        let f = Fixture::new("hold_reads").await;
        let app = f.app.clone();
        let call = tokio::spawn(async move {
            app.request_raw(
                json!({"method":"reviewAccountSignOut","params":{"accountId":"owner"}}).to_string(),
            )
            .await
        });
        until(|| f.count("account.preview_sign_out") == 1).await;
        let _ = f.app.request_raw(raw.into()).await;
        f.control("account.preview_sign_out", "valid").await;
        let value = call.await.unwrap();
        assert!(
            value["ok"] == false || value["value"]["canSignOut"] == false,
            "{value}"
        );
        assert_eq!(f.count("account.sign_out"), 0);
        assert!(f.app.chat_flags.state().account_sign_out_reviews.is_empty());
        f.app.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn pure_old_status_and_late_exact_discard_keep_new_review_then_pending_disabled_receipt() {
    let f = Fixture::new("valid").await;
    let old = f.review().await;
    let view = f.review().await;
    let mut first = f.app.subscribe();
    let mut second = f.app.subscribe();
    let rpc = f.trace().len();
    let pure = vec![
        (
            "discardAccountSignOut",
            json!({"accountId":"owner","context":old["context"]}),
        ),
        ("accountSignOutStatus", json!({"attempt":"e".repeat(32)})),
        ("folderRulesStatus", json!({"attempt":"e".repeat(32)})),
        (
            "discardFolderRules",
            json!({"accountId":"owner","context":"d".repeat(32)}),
        ),
        ("ownProfileUpdateStatus", json!({"attempt":"e".repeat(32)})),
        (
            "discardOwnProfileUpdate",
            json!({"accountId":"owner","context":"d".repeat(32)}),
        ),
        ("pinnedOrderStatus", json!({"attempt":"e".repeat(32)})),
        (
            "discardPinnedOrder",
            json!({"accountId":"owner","context":"d".repeat(32)}),
        ),
        ("clearHistoryStatus", json!({"attempt":"e".repeat(32)})),
        ("chatLeaveStatus", json!({"attempt":"e".repeat(32)})),
    ];
    for (method, params) in &pure {
        let _ = f.call(method, params.clone()).await;
        no_admission(&mut first, &["owner"]);
        no_admission(&mut second, &["owner"]);
        assert!(
            f.app
                .chat_flags
                .state()
                .account_sign_out_reviews
                .contains_key(view["context"].as_str().unwrap())
        );
    }
    assert_eq!(f.trace().len(), rpc);
    let pending = f.final_for(&view).await;
    until(|| f.count("account.sign_out") == 1).await;
    one_final_admission(&mut first, "owner");
    one_final_admission(&mut second, "owner");
    let rpc = f.trace().len();
    for (method, params) in pure {
        let _ = f.call(method, params).await;
        assert_eq!(f.status(&pending["attempt"]).await["status"], "pending");
        no_admission(&mut first, &["owner"]);
        no_admission(&mut second, &["owner"]);
    }
    assert_eq!(f.trace().len(), rpc);
    f.control("account.sign_out", "complete").await;
    assert_eq!(
        f.settled(&pending["attempt"]).await["status"],
        "acknowledged"
    );
    f.app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn received_wrong_or_incomplete_final_never_adopts_disabled_or_later_auth_state() {
    for action in [
        "empty",
        "wrong_ack",
        "duplicate",
        "alias",
        "nested_duplicate",
        "foreign_id",
        "fake_status",
        "wrong_tuple",
        "unknown_key",
        "callback_duplicate",
        "callback_escaped",
    ] {
        let f = Fixture::new("valid").await;
        let view = f.review().await;
        let pending = f.final_for(&view).await;
        f.final_published(&pending, 1, action).await;
        f.control("account.sign_out", action).await;
        // This is an external original admission and must make the visible pending
        // receipt unknown even when a malformed peer keeps its actual work owned.
        let _ = f.call("getOwnProfile", json!({"accountId":"owner"})).await;
        assert_eq!(f.status(&pending["attempt"]).await["status"], "unknown");
        let before = f.count("account.sign_out");
        assert_eq!(f.status(&pending["attempt"]).await["status"], "unknown");
        assert_eq!(f.count("account.sign_out"), before);
        assert!(
            !f.app
                .core
                .accounts()
                .get("owner")
                .await
                .unwrap()
                .unwrap()
                .enabled
        );
        assert_eq!(f.count("account.stop"), 0);
        f.app.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn old_context_cannot_survive_external_profile_or_settings_admission_or_account_aba() {
    for method in [
        "getOwnProfile",
        "readAccountSessions",
        "getPrivacy",
        "reviewFolderRules",
    ] {
        let f = Fixture::new("valid").await;
        let view = f.review().await;
        let _ = f.call(method, json!({"accountId":"owner"})).await;
        assert_eq!(
            f.call(
                "signOutAccount",
                json!({"accountId":"owner","context":view["context"]})
            )
            .await["ok"],
            false
        );
        assert_eq!(f.count("account.sign_out"), 0);
        f.app.shutdown().await;
    }
    let f = Fixture::new("valid").await;
    let view = f.review().await;
    f.app
        .core
        .accounts()
        .set_enabled("owner", false)
        .await
        .unwrap();
    f.app
        .core
        .accounts()
        .set_enabled("owner", true)
        .await
        .unwrap();
    f.ready("owner").await;
    assert_eq!(
        f.call(
            "signOutAccount",
            json!({"accountId":"owner","context":view["context"]})
        )
        .await["ok"],
        false
    );
    assert_eq!(f.count("account.sign_out"), 0);
    f.app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn unused_original_review_expires_autonomously_without_status_rpc_or_extension() {
    let f = Fixture::new("valid").await;
    let view = f.review().await;
    {
        let mut s = f.app.chat_flags.state();
        s.account_sign_out_reviews
            .get_mut(view["context"].as_str().unwrap())
            .unwrap()
            .watch
            .expires = Instant::now() + Duration::from_millis(20);
    }
    f.app.chat_flags.invite_wake.notify_one();
    until(|| f.app.chat_flags.state().account_sign_out_reviews.is_empty()).await;
    assert_eq!(f.count("account.sign_out"), 0);
    assert_eq!(
        f.call(
            "signOutAccount",
            json!({"accountId":"owner","context":view["context"]})
        )
        .await["ok"],
        false
    );
    f.app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn four_pending_original_signouts_share_existing_actual_slots() {
    let f = Fixture::new("valid").await;
    for i in 1..5 {
        f.account(&format!("owner{i}")).await;
    }
    let mut views = Vec::new();
    for id in ["owner", "owner1", "owner2", "owner3", "owner4"] {
        views.push(f.review_for(id).await);
    }
    let mut pending = Vec::new();
    for view in &views[..4] {
        pending.push(f.final_for(view).await);
    }
    until(|| f.count("account.sign_out") == 4).await;
    assert_eq!(f.app.chat_flags.slots.available_permits(), 0);
    let failure = f
        .call(
            "signOutAccount",
            json!({"accountId":"owner4","context":views[4]["context"]}),
        )
        .await;
    assert_eq!(failure["ok"], false);
    assert_eq!(f.count("account.sign_out"), 4);
    for receipt in &pending {
        assert_eq!(f.status(&receipt["attempt"]).await["status"], "pending");
    }
    // Holding these original Native finals retains all four existing permits;
    // no fifth family allocation or replacement allocation can be admitted.
    assert_eq!(f.app.chat_flags.slots.available_permits(), 0);
    f.app.shutdown().await;
}

#[test]
fn original_transport_closed_shapes_and_pure_rejection_classification_do_not_project_authority() {
    for method in [
        "reviewAccountSignOut",
        "discardAccountSignOut",
        "signOutAccount",
        "accountSignOutStatus",
    ] {
        let params = match method {
            "reviewAccountSignOut" => json!({"accountId":"owner"}),
            "accountSignOutStatus" => json!({"attempt":"a".repeat(32)}),
            _ => json!({"accountId":"owner","context":"a".repeat(32)}),
        };
        let request = json!({"method":method,"params":params});
        let frame = json!({"id":"original","request":request});
        assert!(crate::wire::valid_account_sign_out_transport_frame(
            &frame.to_string()
        ));
        assert!(crate::wire::parse_account_sign_out(&request.to_string()).is_ok());
        let mut invalid = request;
        invalid["params"]["override"] = json!(true);
        assert!(crate::wire::parse_account_sign_out(&invalid.to_string()).is_err());
    }
    for method in [
        "accountSignOutStatus",
        "discardAccountSignOut",
        "folderRulesStatus",
        "discardFolderRules",
        "pinnedOrderStatus",
        "discardPinnedOrder",
        "ownProfileUpdateStatus",
        "discardOwnProfileUpdate",
        "chatLeaveStatus",
        "discardChatLeave",
        "clearHistoryStatus",
    ] {
        let raw = json!({"method":method,"params":{"accountId":"owner"}}).to_string();
        assert!(crate::wire::retained_lookup_raw(&raw));
        assert!(crate::wire::account_sign_out_raw_scope(&raw).is_none());
    }
    assert_eq!(
        crate::wire::account_sign_out_raw_scope(
            r#"{"method":"signOutAccount","params":{"accountId":"owner","accountId":"other"}}"#
        ),
        Some(None)
    );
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

fn local_notification_requests(account: &str) -> [(&'static str, Value); 3] {
    let thread = json!({"accountId":account,"chatId":"-42","topicId":null});
    [
        ("getChatNotificationMode", json!({"thread":thread})),
        ("setChatNotificationMode", json!({"thread":thread,"mode":"never","expectedMode":"default","expectedRevision":"a".repeat(64)})),
        ("listChatNotificationExceptions", json!({})),
    ]
}

fn retained_requests() -> Vec<(&'static str, Value)> {
    vec![
        ("accountSignOutStatus", json!({"attempt":"e".repeat(32)})),
        (
            "discardAccountSignOut",
            json!({"accountId":"request-only","context":"d".repeat(32)}),
        ),
        ("folderRulesStatus", json!({"attempt":"e".repeat(32)})),
        (
            "discardFolderRules",
            json!({"accountId":"request-only","context":"d".repeat(32)}),
        ),
        ("pinnedOrderStatus", json!({"attempt":"e".repeat(32)})),
        (
            "discardPinnedOrder",
            json!({"accountId":"request-only","context":"d".repeat(32)}),
        ),
        ("ownProfileUpdateStatus", json!({"attempt":"e".repeat(32)})),
        (
            "discardOwnProfileUpdate",
            json!({"accountId":"request-only","context":"d".repeat(32)}),
        ),
        ("clearHistoryStatus", json!({"attempt":"e".repeat(32)})),
        ("chatLeaveStatus", json!({"attempt":"e".repeat(32)})),
        (
            "discardChatLeave",
            json!({"thread":{"accountId":"request-only","chatId":"-42","topicId":null},"context":"d".repeat(32)}),
        ),
    ]
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn original_socket_rejected_pure_calls_keep_new_review_pending_final_and_all_other_scopes() {
    use crate::development_transport::Operations;
    for (blockers, duplicate) in [(0, false), (1, true), (16, false)] {
        let f = Fixture::new("valid").await;
        f.account("pending-owner").await;
        let view = f.review().await;
        let pending_view = f.review_for("pending-owner").await;
        let pending = f.final_for(&pending_view).await;
        until(|| f.count("account.sign_out") == 1).await;
        let mut first = f.app.subscribe();
        let mut second = f.app.subscribe();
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
        for (method, params) in retained_requests().into_iter()
            .chain(local_notification_requests("owner"))
            .chain(local_notification_requests("pending-owner"))
        {
            let rpc = f.trace().len();
            let reply =
                rejection_socket(&f, operations.clone(), blockers, duplicate, method, params).await;
            if blockers == 0 {
                assert_eq!(reply.unwrap()["error"]["message"], "The service is busy.");
            }
            no_admission(&mut first, &["owner", "pending-owner"]);
            no_admission(&mut second, &["owner", "pending-owner"]);
            assert!(
                f.app
                    .chat_flags
                    .state()
                    .account_sign_out_reviews
                    .contains_key(view["context"].as_str().unwrap())
            );
            assert_eq!(f.status(&pending["attempt"]).await["status"], "pending");
            assert_eq!(f.trace().len(), rpc);
        }
        drop(full);
        operations.drain().await;
        // A genuine external profile getter through the same rejected queue is
        // still an authority-producing failure; it must fence these old tuples.
        let full = operations
            .0
            .clone()
            .acquire_many_owned(Operations::LIMIT)
            .await
            .unwrap();
        let _ = rejection_socket(
            &f,
            operations.clone(),
            0,
            false,
            "getOwnProfile",
            json!({"accountId":"owner"}),
        )
        .await;
        assert!(
            !f.app
                .chat_flags
                .state()
                .account_sign_out_reviews
                .contains_key(view["context"].as_str().unwrap())
        );
        assert_eq!(
            f.status(&pending["attempt"]).await["status"],
            "pending",
            "known account scope must not widen to the pending other account"
        );
        drop(full);
        operations.drain().await;
        f.app.shutdown().await;
    }
}

async fn socket(
    f: &Fixture,
) -> (
    Socket,
    tokio::task::JoinHandle<()>,
    crate::development_transport::Operations,
) {
    use crate::development_transport::{Operations, dispatch_frames_admitted};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let app = f.app.clone();
    let admission = app.clone();
    let events = app.subscribe();
    let operations = Operations::new();
    let running = operations.clone();
    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let ws = tokio_tungstenite::accept_async(stream).await.unwrap();
        let _ = dispatch_frames_admitted(
            ws,
            events,
            running,
            move |raw, old| admission.admit_transport_frame_reused(raw, old),
            move |value, caller, admission| {
                let app = app.clone();
                async move {
                    app.request_with_admitted_liveness(value, caller, admission)
                        .await
                }
            },
        )
        .await;
    });
    let (ws, _) = tokio_tungstenite::connect_async(format!("ws://{address}"))
        .await
        .unwrap();
    (ws, server, operations)
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn exact_original_socket_read_final_and_disabled_pure_status_cross_same_dispatcher() {
    let f = Fixture::new("valid").await;
    let (mut ws, server, operations) = socket(&f).await;
    let read = socket_call(
        &mut ws,
        "read",
        "reviewAccountSignOut",
        json!({"accountId":"owner"}),
    )
    .await;
    assert_eq!(read["ok"], true);
    assert_eq!(read["value"]["canSignOut"], true);
    until(|| f.app.chat_flags.slots.available_permits() == 4).await;
    f.writer_checkpoint().await;
    let pending = socket_call(
        &mut ws,
        "final",
        "signOutAccount",
        json!({"accountId":"owner","context":read["value"]["context"]}),
    )
    .await;
    assert_eq!(pending["ok"], true);
    assert_eq!(pending["value"]["status"], "pending");
    until(|| f.count("account.sign_out") == 1).await;
    assert!(
        !f.app
            .core
            .accounts()
            .get("owner")
            .await
            .unwrap()
            .unwrap()
            .enabled
    );
    let status = socket_call(
        &mut ws,
        "status",
        "accountSignOutStatus",
        json!({"attempt":pending["value"]["attempt"]}),
    )
    .await;
    assert_eq!(status["value"]["status"], "pending");
    f.control("account.sign_out", "complete").await;
    assert_eq!(
        f.settled(&pending["value"]["attempt"]).await["status"],
        "acknowledged"
    );
    let ack = socket_call(
        &mut ws,
        "ack",
        "accountSignOutStatus",
        json!({"attempt":pending["value"]["attempt"]}),
    )
    .await;
    assert_eq!(ack["value"]["status"], "acknowledged");
    ws.close(None).await.unwrap();
    server.await.unwrap();
    operations.drain().await;
    f.app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn socket_caller_loss_keeps_original_actual_until_native_drain_and_never_adopts_late_ack() {
    let f = Fixture::new("valid").await;
    let (mut ws, server, operations) = socket(&f).await;
    let read = socket_call(
        &mut ws,
        "read",
        "reviewAccountSignOut",
        json!({"accountId":"owner"}),
    )
    .await;
    assert_eq!(read["value"]["canSignOut"], true);
    until_stage("socket caller-loss allocation release", || f.app.chat_flags.slots.available_permits() == 4).await;
    f.writer_checkpoint().await;
    let pending = socket_call(
        &mut ws,
        "final",
        "signOutAccount",
        json!({"accountId":"owner","context":read["value"]["context"]}),
    )
    .await;
    assert_eq!(pending["value"]["status"], "pending");
    f.final_published(&pending["value"], 1, "socket caller-loss original final").await;
    ws.close(None).await.unwrap();
    server.await.unwrap();
    operations.drain().await;
    assert_eq!(
        f.settled(&pending["value"]["attempt"]).await["status"],
        "unknown"
    );
    assert_eq!(
        f.app.chat_flags.slots.available_permits(),
        3,
        "cancelled caller cannot release original actual work"
    );
    f.control("account.sign_out", "complete").await;
    until_stage("socket caller-loss allocation release", || f.app.chat_flags.slots.available_permits() == 4).await;
    assert_eq!(
        f.status(&pending["value"]["attempt"]).await["status"],
        "unknown"
    );
    assert_eq!(f.count("account.sign_out"), 1);
    f.app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pending_original_continuation_blocks_actual_root_removal_until_original_process_exit() {
    let f = Fixture::new("valid").await;
    let view = f.review().await;
    let pending = f.final_for(&view).await;
    until(|| f.count("account.sign_out") == 1).await;
    assert!(
        f.app.core.accounts().remove("owner").await.is_err(),
        "actual original retirement rejects removal before acquiring its lifecycle"
    );
    assert_eq!(f.settled(&pending["attempt"]).await["status"], "unknown");
    assert!(f.app.core.accounts().get("owner").await.unwrap().is_some());
    assert_eq!(f.app.chat_flags.slots.available_permits(), 3);
    let _=f.app.core.host().call_raw("fixture","chats.get",json!({"account_id":"fixture-control","chat_id":"-42","fixture_sign_out_control":true,"action":"exit","request_id":f.last("account.sign_out")}),None).await;
    until(|| f.app.chat_flags.slots.available_permits() == 4).await;
    assert_eq!(f.status(&pending["attempt"]).await["status"], "unknown");
    f.app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn all_sixty_four_original_signout_receipts_share_combined_budget_and_never_evict() {
    let f = Fixture::new("valid").await;
    let mut attempts = Vec::new();
    for index in 0..LIMIT {
        if index > 0 {
            f.app
                .core
                .accounts()
                .set_enabled("owner", true)
                .await
                .unwrap();
            f.ready("owner").await;
        }
        let stage = format!("retained receipt {index}");
        let view = f.review().await;
        let pending = f.final_for(&view).await;
        f.final_published(&pending, index + 1, &stage).await;
        f.control("account.sign_out", "complete").await;
        assert_eq!(
            f.settled(&pending["attempt"]).await["status"],
            "acknowledged"
        );
        until_stage(&format!("{stage}: final allocation released"), || {
            f.app.chat_flags.slots.available_permits() == 4
        })
        .await;
        attempts.push(pending["attempt"].clone());
    }
    assert_eq!(f.app.chat_flags.state().group_proof_count(), LIMIT);
    assert_eq!(
        f.app.chat_flags.state().account_sign_out_receipts.len(),
        LIMIT
    );
    f.app
        .core
        .accounts()
        .set_enabled("owner", true)
        .await
        .unwrap();
    f.ready("owner").await;
    let before = f.count("account.preview_sign_out");
    assert_eq!(
        f.call("reviewAccountSignOut", json!({"accountId":"owner"}))
            .await["ok"],
        false
    );
    assert_eq!(f.count("account.preview_sign_out"), before);
    assert_eq!(
        f.call(
            "reviewFolderRules",
            json!({"accountId":"owner","folderId":"2"})
        )
        .await["ok"],
        false,
        "existing rules producer shares all 64 retained slots"
    );
    assert_eq!(
        f.app.chat_flags.state().account_sign_out_receipts.len(),
        LIMIT
    );
    for attempt in attempts {
        assert_eq!(f.status(&attempt).await["status"], "acknowledged");
    }
    f.app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn expired_pending_receipt_never_extends_or_adopts_late_combined_ack_but_original_actual_drains()
 {
    let f = Fixture::new("valid").await;
    let view = f.review().await;
    let pending = f.final_for(&view).await;
    f.final_published(&pending, 1, "expiring receipt original final").await;
    {
        let mut s = f.app.chat_flags.state();
        s.account_sign_out_receipts
            .get_mut(pending["attempt"].as_str().unwrap())
            .unwrap()
            .watch
            .expires = Instant::now() + Duration::from_millis(20);
    }
    f.app.chat_flags.invite_wake.notify_one();
    assert_eq!(f.settled(&pending["attempt"]).await["status"], "unknown");
    assert_eq!(f.app.chat_flags.slots.available_permits(), 3);
    f.control("account.sign_out", "complete").await;
    until_stage("expired receipt final allocation release", || f.app.chat_flags.slots.available_permits() == 4).await;
    assert_eq!(f.status(&pending["attempt"]).await["status"], "unknown");
    assert_eq!(f.count("account.sign_out"), 1);
    f.app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn actual_preview_wrong_self_read_or_missing_required_null_never_publishes_an_app_context() {
    for action in ["wrong_self", "wrong_read", "missing_nullable"] {
        let f = Fixture::new("hold_reads").await;
        let app = f.app.clone();
        let request = tokio::spawn(async move {
            app.request_raw(
                json!({"method":"reviewAccountSignOut","params":{"accountId":"owner"}}).to_string(),
            )
            .await
        });
        until(|| f.count("account.preview_sign_out") == 1).await;
        f.control("account.preview_sign_out", action).await;
        let reply = request.await.unwrap();
        assert_eq!(
            reply["ok"], false,
            "malformed original data must fail, not become an unsupported view: {action}: {reply}"
        );
        assert!(f.app.chat_flags.state().account_sign_out_reviews.is_empty());
        assert_eq!(f.count("account.sign_out"), 0);
        f.app.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn direct_failed_sibling_validation_permanently_revokes_original_issued_signout_review() {
    for case in 0..7 {
        let f = Fixture::new("valid").await;
        let view = f.review().await;
        let rpc = f.trace().len();
        let thread = crate::wire::Thread {
            account_id: "owner".into(),
            chat_id: "-42".into(),
            topic_id: None,
        };
        let result = match case {
            0 => {
                f.app
                    .group_metadata(
                        thread,
                        Some((
                            String::new(),
                            crate::chat_flags::group_metadata::Change::Title("title".into()),
                        )),
                    )
                    .await
            }
            1 => {
                f.app
                    .group_member_ban(thread, "invalid-user".into(), None)
                    .await
            }
            2 => {
                f.app
                    .group_slow_mode(thread, Some((String::new(), 30)))
                    .await
            }
            3 => {
                f.app
                    .pinned
                    .terminate_account_sessions("owner".into(), String::new(), None)
                    .await
            }
            4 => {
                f.app
                    .pinned
                    .lookup_contact("owner".into(), String::new(), false)
                    .await
            }
            5 => {
                f.app
                    .pinned
                    .set_user_blocked("owner".into(), "invalid-user".into(), String::new(), true)
                    .await
            }
            _ => {
                f.app
                    .review_folder_rules(
                        "owner".into(),
                        "invalid-folder".into(),
                        CancellationToken::new(),
                        crate::RequestAdmission::new(),
                    )
                    .await
            }
        };
        assert!(result.is_err());
        assert_eq!(
            f.trace().len(),
            rpc,
            "direct refused operation sends no extra Native read/mutation"
        );
        assert!(
            !f.app
                .chat_flags
                .state()
                .account_sign_out_reviews
                .contains_key(view["context"].as_str().unwrap())
        );
        assert_eq!(
            f.call(
                "signOutAccount",
                json!({"accountId":"owner","context":view["context"]})
            )
            .await["ok"],
            false
        );
        assert_eq!(f.count("account.sign_out"), 0);
        f.app.shutdown().await;
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn direct_failed_group_validation_revokes_held_original_read_before_publication() {
    let f = Fixture::new("hold_reads").await;
    let app = f.app.clone();
    let call = tokio::spawn(async move {
        app.request_raw(
            json!({"method":"reviewAccountSignOut","params":{"accountId":"owner"}}).to_string(),
        )
        .await
    });
    until(|| f.count("account.preview_sign_out") == 1).await;
    let thread = crate::wire::Thread {
        account_id: "owner".into(),
        chat_id: "-42".into(),
        topic_id: None,
    };
    assert!(
        f.app
            .group_member_ban(thread, "invalid-user".into(), None)
            .await
            .is_err()
    );
    let reply = call.await.unwrap();
    assert_eq!(reply["ok"], false);
    assert_eq!(
        f.app.chat_flags.slots.available_permits(),
        3,
        "failed direct admission does not release the original held reader"
    );
    f.control("account.preview_sign_out", "valid").await;
    until(|| f.app.chat_flags.slots.available_permits() == 4).await;
    assert!(f.app.chat_flags.state().account_sign_out_reviews.is_empty());
    assert_eq!(f.count("account.preview_sign_out"), 1);
    assert_eq!(f.count("account.sign_out"), 0);
    f.app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn direct_pure_old_profile_cleanup_and_status_keep_original_new_review_and_pending_signout() {
    let f = Fixture::new("valid").await;
    let view = f.review().await;
    let mut events = f.app.subscribe();
    let before = f.trace().len();
    let _ = f.app.pinned.own_profile_update_status("d".repeat(32));
    let _ = f
        .app
        .pinned
        .discard_own_profile_update("owner".into(), "d".repeat(32));
    no_admission(&mut events, &["owner"]);
    assert_eq!(f.trace().len(), before);
    assert!(
        f.app
            .chat_flags
            .state()
            .account_sign_out_reviews
            .contains_key(view["context"].as_str().unwrap())
    );
    let pending = f.final_for(&view).await;
    f.final_published(&pending, 1, "pure profile control original final").await;
    one_final_admission(&mut events, "owner");
    let before = f.trace().len();
    let _ = f.app.pinned.own_profile_update_status("d".repeat(32));
    let _ = f
        .app
        .pinned
        .discard_own_profile_update("owner".into(), "d".repeat(32));
    no_admission(&mut events, &["owner"]);
    assert_eq!(f.status(&pending["attempt"]).await["status"], "pending");
    assert_eq!(f.trace().len(), before);
    f.control("account.sign_out", "complete").await;
    assert_eq!(
        f.settled(&pending["attempt"]).await["status"],
        "acknowledged"
    );
    f.app.shutdown().await;
}

#[test]
fn exact_local_notification_only_exemption_cannot_hide_ambiguous_remote_ancestors() {
    use crate::wire::{account_sign_out_raw_scope, local_chat_notification_raw};
    for (method, params) in local_notification_requests("owner") {
        let request = json!({"method":method,"params":params});
        let socket = json!({"id":"local","request":request});
        assert!(local_chat_notification_raw(&request.to_string()));
        assert!(local_chat_notification_raw(&socket.to_string()));
        assert_eq!(account_sign_out_raw_scope(&request.to_string()), None);
        assert_eq!(account_sign_out_raw_scope(&socket.to_string()), None);
    }
    for raw in [
        r#"{"method":"getOwnProfile","meth\u006fd":"getChatNotificationMode","params":{"thread":{"accountId":"owner","chatId":"-42","topicId":null}}}"#,
        r#"{"id":"local","request":{"method":"getOwnProfile","params":{"accountId":"other"}},"requ\u0065st":{"method":"listChatNotificationExceptions","params":{}}}"#,
        r#"{"id":"local","request":{"method":"getChatNotificationMode","params":{"thread":{"accountId":"owner","account\u0049d":"other","chatId":"-42","topicId":null}}}}"#,
        r#"{"method":"setChatNotificationMode","params":{"thread":{"accountId":"owner","chatId":"-42","topicId":null},"mode":"never","expectedMode":"default"}}"#,
        r#"{"method":"getChatNotificationMode","params":{"thread":{"accountId":"owner","chatId":"-42","topicId":"topic"}}}"#,
    ] {
        assert!(!local_chat_notification_raw(raw));
        assert!(account_sign_out_raw_scope(raw).is_some());
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn actual_raw_and_socket_local_notification_calls_preserve_signout_review_and_pending_watch()
{
    let f = Fixture::new("valid").await;
    f.account("pending-owner").await;
    let review = f.review().await;
    let pending = f.final_for(&f.review_for("pending-owner").await).await;
    f.final_published(&pending, 1, "original final before local notifications")
        .await;
    let mut events = f.app.subscribe();
    let (mut client, server, operations) = socket(&f).await;
    let before = f.trace().len();
    for (method, params) in local_notification_requests("owner")
        .into_iter()
        .chain(local_notification_requests("pending-owner"))
    {
        let direct = f.call(method, params.clone()).await;
        let over_socket = socket_call(&mut client, "local", method, params).await;
        if method == "listChatNotificationExceptions" {
            assert_eq!(direct, json!({"ok":true,"value":{"items":[]}}));
            assert_eq!(over_socket, direct);
        } else {
            // The synthetic sign-out plugin deliberately has no Telegram/MAX
            // identity. Both valid local requests reach that cached-app gate.
            assert_eq!(direct["ok"], false);
            assert_eq!(over_socket, direct);
        }
        no_admission(&mut events, &["owner", "pending-owner"]);
        assert!(
            f.app
                .chat_flags
                .state()
                .account_sign_out_reviews
                .contains_key(review["context"].as_str().unwrap())
        );
        assert_eq!(f.status(&pending["attempt"]).await["status"], "pending");
        assert_eq!(f.trace().len(), before);
    }
    let _ = f.call("getOwnProfile", json!({"accountId":"owner"})).await;
    assert!(
        !f.app
            .chat_flags
            .state()
            .account_sign_out_reviews
            .contains_key(review["context"].as_str().unwrap())
    );
    assert_eq!(f.status(&pending["attempt"]).await["status"], "pending");
    f.control("account.sign_out", "complete").await;
    assert_eq!(
        f.settled(&pending["attempt"]).await["status"],
        "acknowledged"
    );
    client.close(None).await.unwrap();
    server.await.unwrap();
    operations.drain().await;
    f.app.shutdown().await;
}
