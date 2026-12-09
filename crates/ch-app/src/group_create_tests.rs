//! Cloud-only real isolated App/Core/NDJSON/account/settings/thread/DB regressions.
//! No SDK/native imports, accounts/network or local execution are needed to read.
use super::*;
use crate::wire::Request;
use ch_core::{
    host::MemorySecretStore,
    runtime::{CoreConfig, NewAccount, SpecDefaults},
};
use std::{fs, sync::atomic::Ordering};

struct Fixture {
    app: Arc<App>,
}
impl Fixture {
    async fn new(mode: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let (plugin_id, api) = if mode.starts_with("max_") {
            ("max", "1.18.0")
        } else {
            ("fixture", "1.9.0")
        };
        let plugin = dir.path().join("plugins").join(plugin_id);
        fs::create_dir_all(&plugin).unwrap();
        // Reuse the reviewed stdlib-only raw peer, not the Native SDK or Telethon.
        let peer=include_str!("../../ch-core/tests/fixtures/group_creation.py").replace(
            r#"if MODE == "hold_preview":"#,
            r#"if MODE == "preview_null":
            send(rid, {"title": params["title"], "user_id": params["user_id"], "user_label": None, "kind": None, "auto_delete_seconds": None, "can_create": False})
        elif MODE == "hold_preview":"#);
        // Late genuine ACK and targeted conversation branches exercise the real
        // socket-loss veto, rather than relying only on a generic late failure.
        let peer=peer.replace(r#"elif action == "generic":"#,r#"elif action == "ack":
                send(parent, {"chat_id": "-42"})
                held = None
            elif action == "created_get":
                send(parent, {"conversation": {"id": "-42", "kind": "group", "title": "Synthetic", "is_forum": False, "member_count": 2, "auto_delete_seconds": 0}})
                held = None
            elif action == "generic":"#);
        fs::write(plugin.join("peer.py"), peer).unwrap();
        fs::write(plugin.join("plugin.json"),json!({"id":plugin_id,"name":"Synthetic","version":"0.0.1","api_version":api,"entry":["python3","-I","./peer.py"],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
        let mut config = CoreConfig::new(dir.path(), Arc::new(MemorySecretStore::new()));
        config.autostart = false;
        config.host.plugin_log_dir = None;
        config.host.timeout_scale = 0.1;
        config.host.shutdown_grace = Duration::from_millis(100);
        config.host.exit_grace = Duration::from_millis(100);
        config
            .host
            .env
            .insert("CH_TEST_CREATE_MODE".into(), mode.into());
        config.host.env.insert(
            "CH_TEST_CREATE_LOG".into(),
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
        bounded(async {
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
        .await;
        Self { app }
    }
    async fn call(&self, method: &str, params: Value) -> Value {
        self.app
            .request(json!({"method":method,"params":params}))
            .await
    }
    async fn choices(&self) -> Value {
        let reply = self
            .call("readGroupCreateChoices", json!({"accountId":"owner"}))
            .await;
        assert_eq!(reply["ok"], true, "{reply}");
        reply["value"].clone()
    }
    async fn review(&self) -> Value {
        let choices = self.choices().await;
        let reply=self.call("reviewGroupCreate",json!({"accountId":"owner","choiceContext":choices["choiceContext"],"userId":"2","title":"Synthetic"})).await;
        assert_eq!(reply["ok"], true, "{reply}");
        reply["value"].clone()
    }
    async fn create(&self, review: &Value) -> Value {
        self.call(
            "createGroup",
            json!({"accountId":"owner","context":review["context"]}),
        )
        .await
    }
    async fn open(&self, result: &Value) -> Value {
        self.call(
            "openCreatedGroup",
            json!({"accountId":"owner","openContext":result["value"]["openContext"]}),
        )
        .await
    }
    fn count(&self, method: &str) -> usize {
        fs::read_to_string(self.app.core.data_dir().join("events.jsonl"))
            .unwrap_or_default()
            .lines()
            .filter_map(|s| serde_json::from_str::<Value>(s).ok())
            .filter(|v| v["method"] == method)
            .count()
    }
    async fn barrier(&self, action: &str) {
        self.app
            .core
            .host()
            .call_raw(
                "fixture",
                "chats.get",
                json!({"account_id":"owner","chat_id":"-42","fixture_response":action}),
                None,
            )
            .await
            .unwrap();
    }
    async fn no_messages(&self) {
        self.app
            .core
            .ingest()
            .with_ingest(|ing| {
                for table in ["message", "message_version", "outbox", "member", "draft"] {
                    let count: i64 = ing
                        .db()
                        .conn()
                        .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
                        .unwrap();
                    assert_eq!(count, 0, "{table}");
                }
            })
            .await
            .unwrap();
    }
    fn status(&self) -> String {
        self.app
            .chat_flags
            .state()
            .creation_receipts
            .values()
            .next()
            .unwrap()
            .status
            .into()
    }
    async fn stop(self) {
        self.app.shutdown().await;
    }
}
async fn bounded<T>(f: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(8), f)
        .await
        .unwrap()
}
async fn until(mut predicate: impl FnMut() -> bool) {
    bounded(async {
        while !predicate() {
            tokio::task::yield_now().await;
        }
    })
    .await;
}
fn unknown() -> Value {
    json!({"ok":false,"error":{"code":"unavailable","message":"A group may have been created. This action is not retried.","outcomeUnknown":true,"retrySafe":false}})
}
fn closed(value: &Value, keys: &[&str]) {
    let object = value.as_object().unwrap();
    assert_eq!(object.len(), keys.len(), "{value}");
    for key in keys {
        assert!(object.contains_key(*key), "{key}: {value}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn max_creation_uses_saved_contact_and_requires_exact_fresh_membership() {
    for mode in ["max_valid", "max_mismatch"] {
        let f = Fixture::new(mode).await;
        let choices = f.choices().await;
        assert_eq!(choices["items"], json!([{"userId":"2","label":"Saved Person","username":null}]));
        assert_eq!(f.count("contacts.list"), 0);
        let review = f.call("reviewGroupCreate", json!({
            "accountId": "owner", "choiceContext": choices["choiceContext"],
            "userId": "2", "title": "Synthetic",
        })).await;
        assert_eq!(review["ok"], true, "{review}");
        assert_eq!(review["value"]["userLabel"], "Synthetic Person");
        let result = f.create(&review["value"]).await;
        if mode == "max_valid" {
            assert_eq!(result["ok"], true, "{result}");
            assert_eq!(f.open(&result).await["value"]["thread"]["chatId"], "-42");
        } else {
            assert_eq!(result, unknown());
            assert!(
                f.app.core.ingest().with_ingest(|ing| {
                    ch_db::get_conversation(ing.db().conn(), "owner", "-42").unwrap().is_none()
                }).await.unwrap()
            );
        }
        assert_eq!(f.create(&review["value"]).await["ok"], false);
        assert_eq!(f.count("group.preview_create"), 1);
        assert_eq!(f.count("group.create"), 1);
        assert_eq!(f.count("chats.get"), 1);
        f.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn exact_choices_review_create_and_every_open_checks_original_row_without_native_recreation()
{
    let f = Fixture::new("valid").await;
    let choices = f.choices().await;
    closed(&choices, &["accountId", "choiceContext", "items"]);
    closed(&choices["items"][0], &["userId", "label", "username"]);
    assert!(choices["items"][0]["username"].is_null());
    let context = choices["choiceContext"].clone();
    let review = f
        .call(
            "reviewGroupCreate",
            json!({"accountId":"owner","choiceContext":context,"userId":"2","title":"Synthetic"}),
        )
        .await;
    let review = &review["value"];
    closed(
        review,
        &[
            "accountId",
            "context",
            "title",
            "userId",
            "userLabel",
            "kind",
            "autoDeleteSeconds",
            "canCreate",
        ],
    );
    assert_eq!(review["autoDeleteSeconds"], 0);
    assert_eq!(review["kind"], "basicGroup");
    assert!(f.app.chat_flags.state().accounts.is_empty());
    assert_eq!(
        f.app.chat_flags.slots.available_permits(),
        4,
        "human review has no Actual lease"
    );
    let result = f.create(review).await;
    assert_eq!(result["ok"], true, "{result}");
    closed(&result["value"], &["thread", "openContext"]);
    closed(
        &result["value"]["thread"],
        &["accountId", "chatId", "topicId"],
    );
    assert!(result["value"]["thread"]["topicId"].is_null());
    assert_ne!(result["value"]["openContext"], review["context"]);
    assert_eq!(f.status(), "acknowledged");
    assert_eq!(
        f.call(
            "createGroup",
            json!({"accountId":"owner","context":result["value"]["openContext"]})
        )
        .await["ok"],
        false
    );
    assert_eq!(
        f.call(
            "openCreatedGroup",
            json!({"accountId":"owner","openContext":review["context"]})
        )
        .await["ok"],
        false
    );
    assert_eq!(
        f.call(
            "openCreatedGroup",
            json!({"accountId":"foreign","openContext":result["value"]["openContext"]})
        )
        .await["ok"],
        false
    );
    for _ in 0..2 {
        let opened = f.open(&result).await;
        assert_eq!(opened["ok"], true);
        closed(&opened["value"], &["thread"]);
        assert_eq!(opened["value"]["thread"], result["value"]["thread"]);
    }
    assert_eq!(f.count("group.create"), 1);
    assert_eq!(f.count("chats.get"), 1);
    f.no_messages().await;
    let id = f
        .app
        .core
        .ingest()
        .with_ingest(|ing| {
            ch_db::get_conversation(ing.db().conn(), "owner", "-42")
                .unwrap()
                .unwrap()
                .id
        })
        .await
        .unwrap();
    f.app
        .core
        .ingest()
        .with_ingest(move |ing| {
            ing.db()
                .conn()
                .execute(
                    "UPDATE conversation SET created_at=created_at+1 WHERE id=?1",
                    [id],
                )
                .unwrap();
        })
        .await
        .unwrap();
    assert_eq!(f.open(&result).await["ok"], false);
    assert_eq!(f.status(), "acknowledged");
    assert_eq!(f.count("group.create"), 1);
    assert_eq!(f.count("chats.get"), 1);
    f.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn private_terminal_refusal_only_and_generic_or_postread_drift_always_unknown() {
    for (mode, basis) in [
        ("refusal", "not_dispatched"),
        ("rejected", "telegram_rejected"),
    ] {
        let f = Fixture::new(mode).await;
        let review = f.review().await;
        let result = f.create(&review).await;
        assert_eq!(
            result,
            json!({"ok":false,"error":{"code":"unavailable","message":"The group was not created.","retrySafe":false,"groupCreate":{"version":1,"outcome":"not_created","basis":basis,"retrySafe":false}}})
        );
        assert_eq!(f.status(), "refused");
        assert_eq!(f.count("group.create"), 1);
        assert_eq!(f.count("chats.get"), 0);
        assert!(f.app.chat_flags.state().accounts.is_empty());
        f.no_messages().await;
        f.stop().await;
    }
    for mode in [
        "generic_error",
        "wrong_title",
        "wrong_ttl",
        "wrong_members",
        "wrong_kind",
    ] {
        let f = Fixture::new(mode).await;
        let review = f.review().await;
        assert_eq!(f.create(&review).await, unknown(), "{mode}");
        assert_eq!(f.status(), "unknown");
        assert_eq!(f.create(&review).await["ok"], false);
        assert_eq!(f.count("group.create"), 1);
        f.no_messages().await;
        f.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn existing_row_collision_and_db_error_are_unknown_without_repair() {
    for fail_db in [false, true] {
        let f = Fixture::new("valid").await;
        let review = f.review().await;
        f.app.core.ingest().with_ingest(move|ing| {
            if fail_db {ing.db().conn().execute_batch("CREATE TRIGGER reject_created BEFORE INSERT ON conversation BEGIN SELECT RAISE(FAIL,'synthetic'); END;").unwrap();}
            else {let tx=ing.db().transaction().unwrap();ch_db::insert_conversation(&tx,&ConversationRow {account_id:"owner".into(),chat_id:"-42".into(),kind:"group".into(),title:Some("Independent".into()),created_at:1,..Default::default()}).unwrap();tx.commit().unwrap();}
        }).await.unwrap();
        assert_eq!(f.create(&review).await, unknown());
        assert_eq!(f.status(), "unknown");
        let row = f
            .app
            .core
            .ingest()
            .with_ingest(|ing| ch_db::get_conversation(ing.db().conn(), "owner", "-42").unwrap())
            .await
            .unwrap();
        if fail_db {
            assert!(row.is_none());
        } else {
            assert_eq!(row.unwrap().title.as_deref(), Some("Independent"));
        }
        f.no_messages().await;
        f.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn lost_callers_all_four_actual_phases_retain_shared_slots_and_lane_until_original_settles() {
    for (mode, method, release) in [
        ("hold_choices", "contacts.list", "valid"),
        ("hold_preview", "group.preview_create", "valid"),
        ("hold", "group.create", "valid"),
        ("hold_get", "chats.get", "created_get"),
    ] {
        let f = Fixture::new(mode).await;
        let request = match method {
            "contacts.list" => {
                json!({"method":"readGroupCreateChoices","params":{"accountId":"owner"}})
            }
            "group.preview_create" => {
                let c = f.choices().await;
                json!({"method":"reviewGroupCreate","params":{"accountId":"owner","choiceContext":c["choiceContext"],"userId":"2","title":"Synthetic"}})
            }
            _ => {
                let p = f.review().await;
                json!({"method":"createGroup","params":{"accountId":"owner","context":p["context"]}})
            }
        };
        let app = f.app.clone();
        let caller = tokio::spawn(async move { app.request(request).await });
        until(|| f.count(method) == 1).await;
        caller.abort();
        let _ = caller.await;
        until(|| {
            f.app
                .chat_flags
                .state()
                .tasks
                .iter()
                .all(|t| t.handle.is_finished())
        })
        .await;
        assert_eq!(f.app.chat_flags.slots.available_permits(), 3, "{mode}");
        assert!(f.app.chat_flags.state().accounts.contains("owner"));
        if method == "chats.get" {
            assert!(
                crate::actions::thread_lock(&f.app.action_locks, "owner", "-42", None).is_err()
            );
        }
        assert_eq!(
            f.call("readGroupCreateChoices", json!({"accountId":"owner"}))
                .await["ok"],
            false
        );
        if matches!(method, "group.create" | "chats.get") {
            assert_eq!(f.status(), "unknown");
        }
        // Settle the original phase: a group.create refusal is malformed for
        // chats.get and must keep its Actual/new-thread guards until drain.
        f.barrier(release).await;
        until(|| f.app.chat_flags.slots.available_permits() == 4).await;
        assert!(f.app.chat_flags.state().accounts.is_empty());
        if method == "chats.get" {
            until(|| {
                crate::actions::thread_lock(&f.app.action_locks, "owner", "-42", None).is_ok()
            })
            .await;
        }
        if matches!(method, "group.create" | "chats.get") {
            assert_eq!(f.status(), "unknown");
        }
        assert!(f.count("group.create") <= 1);
        f.no_messages().await;
        f.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn malformed_and_late_private_detail_never_upgrades_unknown_or_releases_actual() {
    let f = Fixture::new("malformed_duplicate").await;
    let p = f.review().await;
    let app = f.app.clone();
    let caller = tokio::spawn(async move {
        app.request(
            json!({"method":"createGroup","params":{"accountId":"owner","context":p["context"]}}),
        )
        .await
    });
    until(|| f.count("group.create") == 1).await;
    f.barrier("invalid").await;
    assert_eq!(bounded(caller).await.unwrap(), unknown());
    assert_eq!(f.status(), "unknown");
    assert_eq!(f.app.chat_flags.slots.available_permits(), 3);
    f.barrier("valid").await;
    until(|| f.app.chat_flags.slots.available_permits() == 4).await;
    assert_eq!(f.status(), "unknown");
    assert_eq!(f.count("group.create"), 1);
    f.no_messages().await;
    f.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn held_db_worker_retains_real_settings_account_and_new_thread_guards_on_caller_loss() {
    let f = Fixture::new("valid").await;
    let p = f.review().await;
    let (entered_tx, entered_rx) = oneshot::channel();
    let entered = Arc::new(Mutex::new(Some(entered_tx)));
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let release = Arc::new(Mutex::new(release_rx));
    let hits = std::sync::atomic::AtomicUsize::new(0);
    *f.app.chat_flags.creation_adopt.lock().unwrap() = Some(Arc::new(move || {
        if hits.fetch_add(1, Ordering::SeqCst) == 2 {
            if let Some(tx) = entered.lock().unwrap().take() {
                let _ = tx.send(());
            }
            release.lock().unwrap().recv().unwrap();
        }
        true
    }));
    let app = f.app.clone();
    let caller = tokio::spawn(async move {
        app.request(
            json!({"method":"createGroup","params":{"accountId":"owner","context":p["context"]}}),
        )
        .await
    });
    bounded(entered_rx).await.unwrap();
    caller.abort();
    let _ = caller.await;
    assert_eq!(f.app.chat_flags.slots.available_permits(), 3);
    assert!(f.app.chat_flags.state().accounts.contains("owner"));
    assert!(crate::actions::thread_lock(&f.app.action_locks, "owner", "-42", None).is_err());
    // Actual DB job is still running even when Native's original process exits.
    f.app.core.host().restart_plugin("fixture").await.unwrap();
    assert_eq!(f.app.chat_flags.slots.available_permits(), 3);
    release_tx.send(()).unwrap();
    until(|| f.app.chat_flags.slots.available_permits() == 4).await;
    until(|| f.status() == "unknown").await;
    f.no_messages().await;
    f.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn all_sibling_failed_admissions_and_expiry_revoke_choices_and_reviews() {
    let f = Fixture::new("valid").await;
    for method in [
        "refreshChatFlags",
        "setChatFlag",
        "setChatAutoDelete",
        "readGroupMetadata",
        "setGroupTitle",
        "setGroupAbout",
        "readGroupPhoto",
        "removeGroupPhoto",
        "previewGroupPhotoUpload",
        "uploadGroupPhoto",
        "readGroupSlowMode",
        "setGroupSlowMode",
        "readGroupInviteLink",
        "useGroupInviteLink",
        "readGroupPermissions",
        "setGroupPermissions",
        "readGroupInviteChoices",
        "readGroupMemberInvite",
        "inviteGroupMember",
        "readGroupMemberBan",
        "setGroupMemberBan",
        "readGroupMemberAdmin",
        "setGroupMemberAdmin",
        "readGroupJoinRequests",
        "checkGroupJoinRequest",
        "answerGroupJoinRequest",
    ] {
        let c = f.choices().await;
        let _ = f
            .call(
                method,
                json!({"thread":{"accountId":"owner","chatId":"missing","topicId":null}}),
            )
            .await;
        assert!(
            !f.app
                .chat_flags
                .state()
                .creation_choices
                .contains_key(c["choiceContext"].as_str().unwrap()),
            "{method}"
        );
        let p = f.review().await;
        let _ = f
            .call(
                method,
                json!({"thread":{"accountId":"owner","chatId":"missing","topicId":null}}),
            )
            .await;
        assert!(
            !f.app
                .chat_flags
                .state()
                .creation_reviews
                .contains_key(p["context"].as_str().unwrap()),
            "{method}"
        );
    }
    let p = f.review().await;
    f.app
        .chat_flags
        .state()
        .creation_reviews
        .get_mut(p["context"].as_str().unwrap())
        .unwrap()
        .expires = Instant::now() - Duration::from_secs(1);
    assert_eq!(f.create(&p).await["ok"], false);
    assert_eq!(f.count("group.create"), 0);
    f.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn creation_budget_counts_both_contexts_and_original_row_tokens_and_never_evicts_unknown() {
    let f = Fixture::new("valid").await;
    let p = f.review().await;
    let original = f.app.chat_flags.state().creation_reviews[p["context"].as_str().unwrap()]
        .original
        .clone();
    {
        let mut s = f.app.chat_flags.state();
        for n in 0..63 {
            s.creation_receipts.insert(
                format!("receipt-{n}"),
                Receipt {
                    original: original.clone(),
                    open_context: format!("open-{n}"),
                    status: "unknown",
                    row: None,
                    expires: Instant::now() - TTL,
                    _title: "Synthetic".into(),
                    _user_label: "Synthetic Person".into(),
                    _account_label: "Synthetic account".into(),
                },
            );
        }
        assert_eq!(s.group_proof_count(), 64);
        assert!(s.group_token_exists("open-62"));
        assert!(s.group_token_exists(p["context"].as_str().unwrap()));
    }
    // Its exact one-use proof becomes one charged attempted receipt at capacity.
    assert_eq!(f.create(&p).await["ok"], true);
    assert_eq!(f.app.chat_flags.state().group_proof_count(), 64);
    assert_eq!(
        f.call("readGroupCreateChoices", json!({"accountId":"owner"}))
            .await["ok"],
        false
    );
    {
        let mut s = f.app.chat_flags.state();
        for r in s.creation_receipts.values_mut() {
            r.status = "unknown";
            r.expires = Instant::now() - TTL;
        }
        s.prune_group_proofs();
        assert_eq!(s.group_proof_count(), 64);
    }
    let before = f.count("contacts.list");
    assert_eq!(
        f.call("readGroupCreateChoices", json!({"accountId":"owner"}))
            .await["ok"],
        false
    );
    assert_eq!(before, f.count("contacts.list"));
    f.stop().await;
}

#[test]
fn exact_closed_required_requests_and_original_duplicate_members() {
    for (method, params) in [
        ("readGroupCreateChoices", json!({"accountId":"owner"})),
        (
            "reviewGroupCreate",
            json!({"accountId":"owner","choiceContext":"a","userId":"2","title":"Synthetic"}),
        ),
        ("createGroup", json!({"accountId":"owner","context":"b"})),
        (
            "openCreatedGroup",
            json!({"accountId":"owner","openContext":"c"}),
        ),
    ] {
        let request = json!({"method":method,"params":params});
        assert!(serde_json::from_value::<Request>(request.clone()).is_ok());
        let frame = json!({"id":"synthetic","request":request});
        assert!(crate::valid_group_create_transport_frame(
            &frame.to_string()
        ));
        for key in params.as_object().unwrap().keys() {
            let mut bad = request.clone();
            bad["params"].as_object_mut().unwrap().remove(key);
            assert!(serde_json::from_value::<Request>(bad).is_err());
            let mut bad = request.clone();
            bad["params"][key] = Value::Null;
            assert!(serde_json::from_value::<Request>(bad).is_err());
        }
        for key in ["thread", "topicId", "about", "kind", "contextExtra"] {
            let mut bad = request.clone();
            bad["params"][key] = Value::Null;
            assert!(serde_json::from_value::<Request>(bad).is_err());
        }
        let raw = frame.to_string();
        for (from, to) in [
            (
                "\"accountId\":\"owner\"",
                "\"accountId\":\"owner\",\"accountId\":\"owner\"",
            ),
            (
                "\"id\":\"synthetic\"",
                "\"id\":\"synthetic\",\"id\":\"synthetic\"",
            ),
        ] {
            let bad = raw.replacen(from, to, 1);
            assert!(!crate::valid_group_create_transport_frame(&bad), "{bad}");
        }
    }
    assert!(!crate::valid_group_create_transport_frame(
        r#"{"id":"a","request":{"method":"createGroup","method":"inventory","params":{"accountId":"owner","context":"x"}}}"#
    ));
    // Unrelated generic optional/null decoding remains untouched.
    assert!(crate::valid_group_create_transport_frame(
        r#"{"id":"a","request":{"method":"inventory","params":{}}}"#
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn replaced_account_cannot_open_an_acknowledged_row_or_submit_old_review() {
    let f = Fixture::new("valid").await;
    let p = f.review().await;
    let result = f.create(&p).await;
    assert_eq!(result["ok"], true);
    f.app.core.accounts().remove("owner").await.unwrap();
    f.app
        .core
        .accounts()
        .add(
            NewAccount::new("fixture")
                .id("owner")
                .label("Replacement")
                .no_start(),
        )
        .await
        .unwrap();
    assert_eq!(f.open(&result).await["ok"], false);
    assert_eq!(f.status(), "acknowledged");
    assert_eq!(f.create(&p).await["ok"], false);
    assert_eq!(f.count("group.create"), 1);
    f.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn strict_title_and_unlisted_selection_never_preview_or_create() {
    let f = Fixture::new("valid").await;
    for title in [
        "".to_owned(),
        " ".into(),
        "x".repeat(129),
        "😀".repeat(65),
        "bad\nlabel".into(),
        "bad\u{202e}label".into(),
        "x".repeat(32769),
    ] {
        let c = f.choices().await;
        assert_eq!(f.call("reviewGroupCreate",json!({"accountId":"owner","choiceContext":c["choiceContext"],"userId":"2","title":title})).await["ok"],false);
    }
    let c = f.choices().await;
    assert_eq!(f.call("reviewGroupCreate",json!({"accountId":"owner","choiceContext":c["choiceContext"],"userId":"3","title":"Synthetic"})).await["ok"],false);
    assert_eq!(f.count("group.preview_create"), 0);
    assert_eq!(f.count("group.create"), 0);
    f.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn valid_unsupported_preview_keeps_all_required_nulls_and_cannot_create() {
    let f = Fixture::new("preview_null").await;
    let p = f.review().await;
    for key in ["context", "userLabel", "kind", "autoDeleteSeconds"] {
        assert!(p.as_object().unwrap().contains_key(key));
        assert!(p[key].is_null());
    }
    assert_eq!(p["canCreate"], false);
    assert!(f.app.chat_flags.state().creation_reviews.is_empty());
    assert_eq!(f.create(&p).await["ok"], false);
    assert_eq!(f.count("group.create"), 0);
    f.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn old_or_truthy_handshake_never_dispatches_choices_preview_or_create() {
    for mode in ["old", "truthy"] {
        let f = Fixture::new(mode).await;
        assert_eq!(
            f.call("readGroupCreateChoices", json!({"accountId":"owner"}))
                .await["ok"],
            false
        );
        assert_eq!(f.count("contacts.list"), 0);
        assert_eq!(f.count("group.preview_create"), 0);
        assert_eq!(f.count("group.create"), 0);
        f.stop().await;
    }
}

#[path = "group_create_socket_tests.rs"]
mod socket_tests;
