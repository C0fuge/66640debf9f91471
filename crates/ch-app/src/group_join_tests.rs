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
    mode: String,
    plugin_id: &'static str,
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn max_join_distinguishes_approval_from_fresh_membership_and_open() {
    for mode in ["barrier_max_pending", "barrier_max_active"] {
        let f = Fixture::new(mode).await;
        let review = f.review().await;
        assert_eq!(review["kind"], "broadcast");
        let gets = f.count("chats.get");
        let (reply, ()) = tokio::join!(f.join(&review), async {
            until(|| f.count("group.join_by_link") == 1).await;
            f.barrier("valid").await;
            if mode.ends_with("active") {
                until(|| f.count("chats.get") == gets + 2).await;
                f.barrier("valid").await;
            }
        });
        assert_eq!(reply["ok"], true, "{reply}");
        if mode.ends_with("pending") {
            assert_eq!(reply["value"], json!({"approvalRequested":true}));
            assert_eq!(f.status(), "approval_requested");
            assert_eq!(f.count("chats.get"), gets + 1);
        } else {
            assert_eq!(f.status(), "acknowledged");
            assert_eq!(f.open(&reply).await["value"]["thread"]["chatId"], "-42");
        }
        f.no_messages().await;
        f.stop().await;
    }
}
impl Fixture {
    async fn new(mode: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let (plugin_id, api)=if mode.contains("max_") {("max","1.17.0")}else{("fixture","1.10.0")};
        let plugin = dir.path().join("plugins").join(plugin_id);
        fs::create_dir_all(&plugin).unwrap();
        // Reuse the reviewed stdlib-only raw peer, not the Native SDK or Telethon.
        let peer=include_str!("../../ch-core/tests/fixtures/group_join.py")
            .replace(r#"    return result


def conversation"#,r#"    # The base peer normalizes every unavailable* mode to null ID/kind first.
    if MODE == "unavailable_id":
        result["chat_id"] = CHAT
    elif MODE == "unavailable_title":
        result["about"] = None
    elif MODE == "unavailable_about":
        result["title"] = None
    return result


def conversation"#)
            .replace(r#"if MODE == "truthy":"#,r#"if MODE == "dual":
            caps.update({name: True for name in ("contacts.list", "group.create", "group.create.preview")})
        if MODE == "truthy":"#)
            .replace(r#"elif method in ("group.preview_join_by_link", "group.join_by_link"):"#,r#"elif method == "contacts.list":
        send(rid, {"contacts": [{"id": "2", "display_name": "Synthetic Person", "is_contact": True, "is_bot": False, "is_deleted": False}]})
    elif method == "group.preview_create":
        send(rid, {"title": params["title"], "user_id": params["user_id"], "user_label": "Synthetic Person", "kind": "basicGroup", "auto_delete_seconds": 0, "can_create": True})
    elif method in ("group.preview_join_by_link", "group.join_by_link"):"#)
            .replace(r#"elif method == "group.join_by_link" and MODE == "refusal":"#,
                r#"elif method == "group.join_by_link" and MODE == "rejected":
            error = refusal(rid)
            error["error"]["data"]["group_join"]["basis"] = "telegram_rejected"
            print(json.dumps(error), flush=True)
        elif method == "group.join_by_link" and MODE == "refusal":"#)
            .replace(r#"elif action == "generic":"#,r#"elif action == "refusal":
                print(json.dumps(refusal(parent)), flush=True)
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
            .insert("CH_TEST_JOIN_MODE".into(), mode.into());
        config.host.env.insert(
            "CH_TEST_JOIN_LOG".into(),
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
        Self {
            app,
            mode: mode.into(),
            plugin_id,
        }
    }
    async fn call(&self, method: &str, params: Value) -> Value {
        self.app
            .request(json!({"method":method,"params":params}))
            .await
    }
    async fn review(&self) -> Value {
        self.review_for("reviewGroupJoin").await
    }
    async fn review_for(&self, operation: &str) -> Value {
        let before = self.count("group.preview_join_by_link");
        let link=if self.plugin_id=="max" {"https://max.ru/join/SyntheticPrivateBearer"}else{"https://t.me/+SyntheticPrivateBearer"};
        let request = self.call(
            "reviewGroupJoin",
            json!({"accountId":"owner","link":link}),
        );
        let reply = if self.mode.starts_with("barrier_") {
            let (reply, ()) = tokio::join!(request, async {
                until(|| self.count("group.preview_join_by_link") == before + 1).await;
                // The peer releases the held original only after this frame
                // traverses the same writer, past the original positive write
                // and flush. A peer read alone cannot prove Host publication.
                self.barrier("valid").await;
            });
            reply
        } else {
            request.await
        };
        assert_eq!(reply["ok"], true, "mode={} before {operation}: {reply}; previews={} slots={} account_busy={}",
            self.mode, self.count("group.preview_join_by_link"), self.app.chat_flags.slots.available_permits(),
            self.app.chat_flags.state().accounts.contains("owner"));
        reply["value"].clone()
    }
    async fn join(&self, review: &Value) -> Value {
        self.call(
            "joinGroupByLink",
            json!({"accountId":"owner","context":review["context"]}),
        )
        .await
    }
    async fn open(&self, result: &Value) -> Value {
        self.call(
            "openJoinedGroup",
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
                self.plugin_id,
                "chats.get",
                json!({"account_id":"owner","chat_id":"-1000000000042","fixture_response":action}),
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
            .join_receipts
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
    json!({"ok":false,"error":{"code":"unavailable","message":"Joining may have occurred or a request may have been sent. This action is not retried.","outcomeUnknown":true,"retrySafe":false}})
}
fn closed(value: &Value, keys: &[&str]) {
    let object = value.as_object().unwrap();
    assert_eq!(object.len(), keys.len(), "{value}");
    for key in keys {
        assert!(object.contains_key(*key), "{key}: {value}");
    }
}

fn retain_safe_cleanup_receipts(f: &Fixture, context: &str) {
    let mut state = f.app.chat_flags.state();
    let original = state.join_reviews[context].original.clone();
    for status in ["pending", "unknown"] {
        state.join_receipts.insert(
            format!("safe-{status}"),
            Receipt {
                original: original.clone(),
                open_context: format!("open-{status}"),
                status,
                row: None,
                expires: Instant::now() - TTL,
                _title: "Synthetic".into(),
                _account_label: "Synthetic account".into(),
            },
        );
    }
}
fn safe_cleanup_receipts_remain(f: &Fixture) {
    let state = f.app.chat_flags.state();
    assert_eq!(state.join_receipts.len(), 2);
    for status in ["pending", "unknown"] {
        assert_eq!(state.join_receipts[&format!("safe-{status}")].status, status);
        assert!(state.group_token_exists(&format!("open-{status}")));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn idle_review_drops_at_its_original_deadline_without_another_group_action() {
    let f = Fixture::new("hold_preview").await;
    let before_review = Instant::now();
    let app = f.app.clone();
    let call = tokio::spawn(async move {
        app.request(json!({"method":"reviewGroupJoin","params":{"accountId":"owner","link":"https://t.me/+SyntheticPrivateBearer"}})).await
    });
    until(|| f.count("group.preview_join_by_link") == 1).await;
    // Admission happened before this held original preview reached the peer.
    // Its response must not start a fresh TTL when we release it below.
    let preview_held = Instant::now();
    f.barrier("valid").await;
    let reply = bounded(call).await.unwrap();
    assert_eq!(reply["ok"], true, "{reply}");
    let p = &reply["value"];
    let context = p["context"].as_str().unwrap();
    let expires = {
        let state = f.app.chat_flags.state();
        let proof = &state.join_reviews[context];
        assert_eq!(proof.expires, proof.review.expires_at());
        proof.expires
    };
    assert!(before_review + TTL <= expires && expires <= preview_held + TTL);
    retain_safe_cleanup_receipts(&f, context);
    // Deliberately wait for the real, unchanged admission deadline. No test TTL
    // override, explicit wake, prune call or follow-up group API can hide APP-001.
    tokio::time::sleep_until(tokio::time::Instant::from_std(expires)).await;
    until(|| f.app.chat_flags.state().join_reviews.is_empty()).await;
    until(|| !f.app.chat_flags.state().invite_cleaner).await;
    safe_cleanup_receipts_remain(&f);
    assert_eq!(f.count("group.preview_join_by_link"), 1);
    assert_eq!(f.count("group.join_by_link"), 0);
    assert_eq!(f.app.chat_flags.slots.available_permits(), 4);
    assert!(f.app.chat_flags.state().accounts.is_empty());
    f.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn idle_review_drops_on_original_caller_run_or_storage_revocation_without_bus_or_action() {
    for revoke in ["caller", "run", "storage"] {
        let f = Fixture::new("valid").await;
        let caller = CancellationToken::new();
        let p = f.app.request_with_creation_liveness(
            json!({"method":"reviewGroupJoin","params":{"accountId":"owner","link":"https://t.me/+SyntheticPrivateBearer"}}),
            caller.clone(),
        ).await;
        assert_eq!(p["ok"], true, "{revoke}: {p}");
        let context = p["value"]["context"].as_str().unwrap();
        retain_safe_cleanup_receipts(&f, context);
        let (expires, tokens) = f.app.chat_flags.state().join_reviews[context].cleanup_watch();
        assert!(expires > Instant::now() + Duration::from_secs(8));
        // These are the exact trusted caller/original-run/storage tokens. Do not
        // send a Core bus event or issue Join to trigger opportunistic pruning.
        match revoke {
            "caller" => caller.cancel(),
            "run" => tokens[1].cancel(),
            "storage" => tokens[2].cancel(),
            _ => unreachable!(),
        }
        until(|| f.app.chat_flags.state().join_reviews.is_empty()).await;
        until(|| !f.app.chat_flags.state().invite_cleaner).await;
        assert!(Instant::now() < expires);
        safe_cleanup_receipts_remain(&f);
        assert_eq!(f.count("group.preview_join_by_link"), 1);
        assert_eq!(f.count("group.join_by_link"), 0);
        assert_eq!(f.app.chat_flags.slots.available_permits(), 4);
        assert!(f.app.chat_flags.state().accounts.is_empty());
        f.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn exact_review_join_and_every_open_checks_original_row_without_native_reimport() {
    let f = Fixture::new("valid").await;
    let before_review = Instant::now();
    let review = f.review().await;
    let after_review = Instant::now();
    let deadline =
        f.app.chat_flags.state().join_reviews[review["context"].as_str().unwrap()].expires;
    assert!(before_review + TTL <= deadline && deadline <= after_review + TTL);
    closed(
        &review,
        &[
            "accountId",
            "context",
            "chatId",
            "title",
            "about",
            "kind",
            "state",
            "canJoin",
        ],
    );
    assert_eq!(review["about"], "");
    assert_eq!(review["kind"], "supergroup");
    assert_eq!(review["state"], "eligible");
    assert!(f.app.chat_flags.state().accounts.is_empty());
    assert_eq!(
        f.app.chat_flags.slots.available_permits(),
        4,
        "human review has no Actual lease"
    );
    let result = f.join(&review).await;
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
            "joinGroupByLink",
            json!({"accountId":"owner","context":result["value"]["openContext"]})
        )
        .await["ok"],
        false
    );
    assert_eq!(
        f.call(
            "openJoinedGroup",
            json!({"accountId":"owner","openContext":review["context"]})
        )
        .await["ok"],
        false
    );
    assert_eq!(
        f.call(
            "openJoinedGroup",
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
    assert_eq!(f.count("group.join_by_link"), 1);
    assert_eq!(f.count("chats.get"), 1);
    f.no_messages().await;
    let id = f
        .app
        .core
        .ingest()
        .with_ingest(|ing| {
            ch_db::get_conversation(ing.db().conn(), "owner", "-1000000000042")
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
            let mut replacement = ch_db::get_conversation_by_id(ing.db().conn(), id)
                .unwrap()
                .unwrap();
            ing.db()
                .conn()
                .execute("DELETE FROM conversation WHERE id=?1", [id])
                .unwrap();
            replacement.id = 0;
            replacement.created_at += 1;
            ch_db::insert_conversation(ing.db().conn(), &replacement).unwrap();
        })
        .await
        .unwrap();
    assert_eq!(f.open(&result).await["ok"], false);
    assert_eq!(f.status(), "acknowledged");
    assert_eq!(f.count("group.join_by_link"), 1);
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
        let result = f.join(&review).await;
        assert_eq!(
            result,
            json!({"ok":false,"error":{"code":"unavailable","message":"This action did not join the group.","retrySafe":false,"groupJoin":{"version":1,"outcome":"not_performed","basis":basis,"retrySafe":false}}})
        );
        assert_eq!(f.status(), "refused");
        assert_eq!(f.count("group.join_by_link"), 1);
        assert_eq!(f.count("chats.get"), 0);
        assert!(f.app.chat_flags.state().accounts.is_empty());
        f.no_messages().await;
        f.stop().await;
    }
    for mode in [
        "generic_error",
        "wrong_title",
        "wrong_metadata",
        "wrong_kind",
    ] {
        let f = Fixture::new(mode).await;
        let review = f.review().await;
        assert_eq!(f.join(&review).await, unknown(), "{mode}");
        assert_eq!(f.status(), "unknown");
        assert_eq!(f.join(&review).await["ok"], false);
        assert_eq!(f.count("group.join_by_link"), 1);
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
            if fail_db {ing.db().conn().execute_batch("CREATE TRIGGER reject_joined BEFORE INSERT ON conversation BEGIN SELECT RAISE(FAIL,'synthetic'); END;").unwrap();}
            else {let tx=ing.db().transaction().unwrap();ch_db::insert_conversation(&tx,&ConversationRow {account_id:"owner".into(),chat_id:"-1000000000042".into(),kind:"group".into(),title:Some("Independent".into()),created_at:1,..Default::default()}).unwrap();tx.commit().unwrap();}
        }).await.unwrap();
        assert_eq!(f.join(&review).await, unknown());
        assert_eq!(f.status(), "unknown");
        let row = f
            .app
            .core
            .ingest()
            .with_ingest(|ing| {
                ch_db::get_conversation(ing.db().conn(), "owner", "-1000000000042").unwrap()
            })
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
async fn lost_callers_all_three_actual_phases_retain_shared_slots_and_lane_until_original_settles()
{
    for (mode, method, release) in [
        ("hold_preview", "group.preview_join_by_link", "valid"),
        ("hold", "group.join_by_link", "valid"),
        ("hold_get", "chats.get", "valid"),
    ] {
        let f = Fixture::new(mode).await;
        let request = match method {
            "group.preview_join_by_link" => {
                json!({"method":"reviewGroupJoin","params":{"accountId":"owner","link":"https://t.me/+SyntheticPrivateBearer"}})
            }
            _ => {
                let p = f.review().await;
                json!({"method":"joinGroupByLink","params":{"accountId":"owner","context":p["context"]}})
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
                crate::actions::thread_lock(&f.app.action_locks, "owner", "-1000000000042", None)
                    .is_err()
            );
        }
        assert_eq!(
            f.call(
                "reviewGroupJoin",
                json!({"accountId":"owner","link":"https://t.me/+SyntheticPrivateBearer"})
            )
            .await["ok"],
            false
        );
        if matches!(method, "group.join_by_link" | "chats.get") {
            assert_eq!(f.status(), "unknown");
        }
        // Settle the original phase: a group.join_by_link refusal is malformed for
        // chats.get and must keep its Actual/new-thread guards until drain.
        f.barrier(release).await;
        until(|| f.app.chat_flags.slots.available_permits() == 4).await;
        assert!(f.app.chat_flags.state().accounts.is_empty());
        if method == "chats.get" {
            until(|| {
                crate::actions::thread_lock(&f.app.action_locks, "owner", "-1000000000042", None)
                    .is_ok()
            })
            .await;
        }
        if matches!(method, "group.join_by_link" | "chats.get") {
            assert_eq!(f.status(), "unknown");
        }
        assert!(f.count("group.join_by_link") <= 1);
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
            json!({"method":"joinGroupByLink","params":{"accountId":"owner","context":p["context"]}}),
        )
        .await
    });
    until(|| f.count("group.join_by_link") == 1).await;
    f.barrier("invalid").await;
    assert_eq!(bounded(caller).await.unwrap(), unknown());
    assert_eq!(f.status(), "unknown");
    assert_eq!(f.app.chat_flags.slots.available_permits(), 3);
    f.barrier("valid").await;
    until(|| f.app.chat_flags.slots.available_permits() == 4).await;
    assert_eq!(f.status(), "unknown");
    assert_eq!(f.count("group.join_by_link"), 1);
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
    *f.app.chat_flags.join_adopt.lock().unwrap() = Some(Arc::new(move || {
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
            json!({"method":"joinGroupByLink","params":{"accountId":"owner","context":p["context"]}}),
        )
        .await
    });
    bounded(entered_rx).await.unwrap();
    caller.abort();
    let _ = caller.await;
    assert_eq!(f.app.chat_flags.slots.available_permits(), 3);
    assert!(f.app.chat_flags.state().accounts.contains("owner"));
    assert!(
        crate::actions::thread_lock(&f.app.action_locks, "owner", "-1000000000042", None).is_err()
    );
    // Actual DB job is still running even when Native's original process exits.
    f.app.core.host().restart_plugin("fixture").await.unwrap();
    assert_eq!(f.app.chat_flags.slots.available_permits(), 3);
    release_tx.send(()).unwrap();
    until(|| f.app.chat_flags.slots.available_permits() == 4).await;
    until(|| f.status() == "unknown").await;
    assert!(
        f.app
            .core
            .ingest()
            .with_ingest(
                |ing| ch_db::get_conversation(ing.db().conn(), "owner", "-1000000000042")
                    .unwrap()
                    .is_none()
            )
            .await
            .unwrap()
    );
    f.no_messages().await;
    f.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn all_sibling_failed_admissions_and_expiry_revoke_reviews() {
    let f = Fixture::new("barrier_valid").await;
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
        "readGroupCreateChoices",
        "reviewGroupCreate",
        "createGroup",
    ] {
        let p = f.review_for(method).await;
        let _ = f
            .call(
                method,
                json!({"accountId":"owner","thread":{"accountId":"owner","chatId":"missing","topicId":null}}),
            )
            .await;
        assert!(
            !f.app
                .chat_flags
                .state()
                .join_reviews
                .contains_key(p["context"].as_str().unwrap()),
            "{method}"
        );
    }
    let p = f.review().await;
    f.app
        .chat_flags
        .state()
        .join_reviews
        .get_mut(p["context"].as_str().unwrap())
        .unwrap()
        .expires = Instant::now() - Duration::from_secs(1);
    assert_eq!(f.join(&p).await["ok"], false);
    assert_eq!(f.count("group.join_by_link"), 0);
    f.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn join_budget_counts_both_contexts_and_original_row_tokens_and_never_evicts_unknown() {
    let f = Fixture::new("valid").await;
    let p = f.review().await;
    let original = f.app.chat_flags.state().join_reviews[p["context"].as_str().unwrap()]
        .original
        .clone();
    {
        let mut s = f.app.chat_flags.state();
        for n in 0..63 {
            s.join_receipts.insert(
                format!("receipt-{n}"),
                Receipt {
                    original: original.clone(),
                    open_context: format!("open-{n}"),
                    status: "unknown",
                    row: None,
                    expires: Instant::now() - TTL,
                    _title: "Synthetic".into(),
                    _account_label: "Synthetic account".into(),
                },
            );
        }
        assert_eq!(s.group_proof_count(), 64);
        assert!(s.group_token_exists("open-62"));
        assert!(s.group_token_exists(p["context"].as_str().unwrap()));
    }
    // Its exact one-use proof becomes one charged attempted receipt at capacity.
    assert_eq!(f.join(&p).await["ok"], true);
    assert_eq!(f.app.chat_flags.state().group_proof_count(), 64);
    assert_eq!(
        f.call(
            "reviewGroupJoin",
            json!({"accountId":"owner","link":"https://t.me/+SyntheticPrivateBearer"})
        )
        .await["ok"],
        false
    );
    {
        let mut s = f.app.chat_flags.state();
        for r in s.join_receipts.values_mut() {
            r.status = "unknown";
            r.expires = Instant::now() - TTL;
        }
        s.prune_group_proofs();
        assert_eq!(s.group_proof_count(), 64);
    }
    let before = f.count("group.preview_join_by_link");
    assert_eq!(
        f.call(
            "reviewGroupJoin",
            json!({"accountId":"owner","link":"https://t.me/+SyntheticPrivateBearer"})
        )
        .await["ok"],
        false
    );
    assert_eq!(before, f.count("group.preview_join_by_link"));
    f.stop().await;
}

#[test]
fn exact_closed_required_requests_and_original_duplicate_members() {
    for (method, params) in [
        (
            "reviewGroupJoin",
            json!({"accountId":"owner","link":"https://t.me/+SyntheticPrivateBearer"}),
        ),
        (
            "joinGroupByLink",
            json!({"accountId":"owner","context":"b"}),
        ),
        (
            "openJoinedGroup",
            json!({"accountId":"owner","openContext":"c"}),
        ),
    ] {
        let request = json!({"method":method,"params":params});
        assert!(serde_json::from_value::<Request>(request.clone()).is_ok());
        let frame = json!({"id":"synthetic","request":request});
        assert!(crate::valid_group_join_transport_frame(&frame.to_string()));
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
        for (key, value) in params.as_object().unwrap() {
            let member = format!("\"{key}\":{value}");
            let duplicate = raw.replacen(&member, &format!("{member},{member}"), 1);
            assert_ne!(duplicate, raw);
            assert!(!crate::valid_group_join_transport_frame(&duplicate));
        }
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
            assert!(!crate::valid_group_join_transport_frame(&bad), "{bad}");
        }
    }
    assert!(!crate::valid_group_join_transport_frame(
        r#"{"id":"a","request":{"method":"joinGroupByLink","method":"inventory","params":{"accountId":"owner","context":"x"}}}"#
    ));
    // Unrelated generic optional/null decoding remains untouched.
    assert!(crate::valid_group_join_transport_frame(
        r#"{"id":"a","request":{"method":"inventory","params":{}}}"#
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn replaced_account_cannot_open_an_acknowledged_row_or_submit_old_review() {
    let f = Fixture::new("valid").await;
    let p = f.review().await;
    let result = f.join(&p).await;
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
    assert_eq!(f.join(&p).await["ok"], false);
    assert_eq!(f.count("group.join_by_link"), 1);
    f.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn literal_input_and_strict_preview_matrix_never_manufacture_authority() {
    let f = Fixture::new("valid").await;
    for link in [
        "https://t.me/+",
        " https://t.me/+Synthetic",
        "https://t.me/+Synthetic?x",
        "https://t.me/+%41",
        "https://t.me/public",
        "tg://join?invite=Synthetic",
    ] {
        assert_eq!(
            f.call("reviewGroupJoin", json!({"accountId":"owner","link":link}))
                .await["ok"],
            false
        );
    }
    assert_eq!(f.count("group.preview_join_by_link"), 0);
    f.stop().await;
    for mode in [
        "false_eligible",
        "true_already",
        "missing_about",
        "unknown_state",
        "partial",
        "unavailable_id",
        "old",
        "truthy",
    ] {
        let f = Fixture::new(mode).await;
        assert_eq!(
            f.call(
                "reviewGroupJoin",
                json!({"accountId":"owner","link":"https://t.me/+SyntheticPrivateBearer"})
            )
            .await["ok"],
            false,
            "{mode}"
        );
        assert!(f.app.chat_flags.state().join_reviews.is_empty());
        assert_eq!(f.count("group.join_by_link"), 0);
        f.stop().await;
    }
    for (mode, state) in [
        ("already", "alreadyMember"),
        ("unavailable", "unavailable"),
        ("unavailable_null", "unavailable"),
        ("unavailable_title", "unavailable"),
        ("unavailable_about", "unavailable"),
    ] {
        let f = Fixture::new(mode).await;
        let p = f.review().await;
        closed(
            &p,
            &[
                "accountId",
                "context",
                "chatId",
                "title",
                "about",
                "kind",
                "state",
                "canJoin",
            ],
        );
        assert_eq!(p["state"], state);
        assert_eq!(p["canJoin"], false);
        assert!(p["context"].is_null());
        if state == "unavailable" {
            assert!(p["chatId"].is_null());
            assert!(p["kind"].is_null());
            assert_eq!(
                p["title"].is_null(),
                matches!(mode, "unavailable_null" | "unavailable_about")
            );
            assert_eq!(
                p["about"].is_null(),
                matches!(mode, "unavailable_null" | "unavailable_title")
            );
        } else {
            assert_eq!(p["chatId"], "-1000000000042");
            assert_eq!(p["about"], "");
        }
        assert!(f.app.chat_flags.state().join_reviews.is_empty());
        assert_eq!(f.join(&p).await["ok"], false);
        assert_eq!(f.count("group.join_by_link"), 0);
        f.stop().await;
    }
}

#[path = "group_join_socket_tests.rs"]
mod socket_tests;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn creation_and_join_invalidate_each_other_and_share_safe_receipts_and_four_jobs() {
    let f = Fixture::new("dual").await;
    let p = f.review().await;
    let original = f.app.chat_flags.state().join_reviews[p["context"].as_str().unwrap()]
        .original
        .clone();
    f.app.chat_flags.state().join_receipts.insert(
        "safe-attempt".into(),
        Receipt {
            original,
            open_context: "safe-open".into(),
            status: "unknown",
            row: None,
            expires: Instant::now() - TTL,
            _title: "Synthetic".into(),
            _account_label: "Synthetic account".into(),
        },
    );
    let c = f
        .call("readGroupCreateChoices", json!({"accountId":"owner"}))
        .await;
    assert_eq!(c["ok"], true, "{c}");
    assert!(f.app.chat_flags.state().join_reviews.is_empty());
    assert_eq!(f.app.chat_flags.state().group_proof_count(), 2);
    let p = f.review().await;
    assert!(f.app.chat_flags.state().creation_choices.is_empty());
    let c = f
        .call("readGroupCreateChoices", json!({"accountId":"owner"}))
        .await;
    let created=f.call("reviewGroupCreate",json!({"accountId":"owner","choiceContext":c["value"]["choiceContext"],"userId":"2","title":"Synthetic"})).await;
    assert_eq!(created["ok"], true, "{created}");
    assert_eq!(f.join(&p).await["ok"], false);
    let _ = f.review().await;
    assert!(f.app.chat_flags.state().creation_reviews.is_empty());
    assert!(f.app.chat_flags.state().group_token_exists("safe-open"));
    let held = f
        .app
        .chat_flags
        .slots
        .clone()
        .try_acquire_many_owned(4)
        .unwrap();
    let before = f.count("group.preview_join_by_link");
    assert_eq!(
        f.call(
            "reviewGroupJoin",
            json!({"accountId":"owner","link":"https://t.me/+SyntheticPrivateBearer"})
        )
        .await["ok"],
        false
    );
    assert_eq!(before, f.count("group.preview_join_by_link"));
    assert!(f.app.chat_flags.state().join_reviews.is_empty());
    assert_eq!(
        f.app.chat_flags.state().join_receipts["safe-attempt"].status,
        "unknown"
    );
    drop(held);
    f.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn known_collision_is_unavailable_without_import_and_bearer_never_enters_safe_storage() {
    let f = Fixture::new("valid").await;
    f.app
        .core
        .ingest()
        .with_ingest(|ing| {
            let tx = ing.db().transaction().unwrap();
            ch_db::insert_conversation(
                &tx,
                &ConversationRow {
                    account_id: "owner".into(),
                    chat_id: "-1000000000042".into(),
                    kind: "group".into(),
                    title: Some("Independent".into()),
                    created_at: 1,
                    ..Default::default()
                },
            )
            .unwrap();
            tx.commit().unwrap();
        })
        .await
        .unwrap();
    let p = f.review().await;
    assert_eq!(p["state"], "unavailable");
    assert_eq!(p["canJoin"], false);
    for key in ["context", "chatId", "kind"] {
        assert!(p[key].is_null());
    }
    assert_eq!(p["title"], "Synthetic");
    assert_eq!(p["about"], "");
    assert!(f.app.chat_flags.state().join_reviews.is_empty());
    assert_eq!(f.join(&p).await["ok"], false);
    assert_eq!(f.count("group.join_by_link"), 0);
    f.stop().await;
    let f = Fixture::new("valid").await;
    let p = f.review().await;
    let mut changes = f.app.core.bus().subscribe();
    let result = f.join(&p).await;
    let applied = bounded(async {
        loop {
            if let ch_core::runtime::CoreChange::Local {
                service: "group_join",
                applied,
            } = changes.recv().await.unwrap()
            {
                break applied;
            }
        }
    })
    .await;
    assert_eq!(applied.event, "local.group_joined");
    assert_eq!(applied.changes.len(), 1);
    assert!(!format!("{applied:?}").contains("SyntheticPrivateBearer"));
    assert_eq!(result["ok"], true);
    assert!(!p.to_string().contains("SyntheticPrivateBearer"));
    assert!(!result.to_string().contains("SyntheticPrivateBearer"));
    f.app
        .core
        .ingest()
        .with_ingest(|ing| {
            let row = ch_db::get_conversation(ing.db().conn(), "owner", "-1000000000042")
                .unwrap()
                .unwrap();
            assert!(!format!("{row:?}").contains("SyntheticPrivateBearer"));
            assert!(row.ext.is_none());
        })
        .await
        .unwrap();
    assert!(
        !fs::read_to_string(f.app.core.data_dir().join("events.jsonl"))
            .unwrap()
            .contains("SyntheticPrivateBearer")
    );
    {
        let state = f.app.chat_flags.state();
        let receipt = state.join_receipts.values().next().unwrap();
        assert_eq!(receipt._title, "Synthetic");
        assert_eq!(receipt._account_label, "Synthetic account");
    }
    f.no_messages().await;
    f.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn original_deadlines_and_account_self_run_drift_cannot_be_renewed_by_final() {
    for drift in ["expiry", "birth", "self", "disabled", "run"] {
        let f = Fixture::new("valid").await;
        let p = f.review().await;
        let id = p["context"].as_str().unwrap();
        match drift {
            "expiry" => {
                f.app
                    .chat_flags
                    .state()
                    .join_reviews
                    .get_mut(id)
                    .unwrap()
                    .expires = Instant::now() - TTL
            }
            "birth" => f
                .app
                .core
                .ingest()
                .with_ingest(|ing| {
                    ing.db()
                        .conn()
                        .execute(
                            "UPDATE account SET created_at=created_at+1 WHERE account_id='owner'",
                            [],
                        )
                        .unwrap();
                })
                .await
                .unwrap(),
            "self" => f
                .app
                .core
                .ingest()
                .with_ingest(|ing| {
                    ing.db()
                        .conn()
                        .execute(
                            "UPDATE account SET me_user_id='2' WHERE account_id='owner'",
                            [],
                        )
                        .unwrap();
                })
                .await
                .unwrap(),
            "disabled" => f
                .app
                .core
                .ingest()
                .with_ingest(|ing| {
                    ing.db()
                        .conn()
                        .execute("UPDATE account SET enabled=0 WHERE account_id='owner'", [])
                        .unwrap();
                })
                .await
                .unwrap(),
            "run" => f.app.core.host().restart_plugin("fixture").await.unwrap(),
            _ => unreachable!(),
        }
        assert_eq!(f.join(&p).await["ok"], false, "{drift}");
        assert_eq!(f.count("group.join_by_link"), 0);
        assert!(f.app.chat_flags.state().join_reviews.is_empty());
        f.no_messages().await;
        f.stop().await;
    }
    let f = Fixture::new("hold").await;
    let p = f.review().await;
    let cutoff = Instant::now() + Duration::from_millis(100);
    f.app
        .chat_flags
        .state()
        .join_reviews
        .get_mut(p["context"].as_str().unwrap())
        .unwrap()
        .expires = cutoff;
    let app = f.app.clone();
    let call = tokio::spawn(async move {
        app.request(json!({"method":"joinGroupByLink","params":{"accountId":"owner","context":p["context"]}})).await
    });
    until(|| f.count("group.join_by_link") == 1).await;
    assert_eq!(bounded(call).await.unwrap(), unknown());
    assert!(Instant::now() >= cutoff);
    assert_eq!(f.count("chats.get"), 0);
    assert_eq!(f.app.chat_flags.slots.available_permits(), 3);
    assert!(f.app.chat_flags.state().accounts.contains("owner"));
    f.barrier("valid").await;
    until(|| f.app.chat_flags.slots.available_permits() == 4).await;
    assert_eq!(f.status(), "unknown");
    assert_eq!(f.count("group.join_by_link"), 1);
    assert_eq!(
        f.count("chats.get"),
        1,
        "only the release barrier, no late postread"
    );
    f.no_messages().await;
    f.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn close_revokes_review_and_original_row_routing_but_keeps_safe_attempt() {
    let f = Fixture::new("valid").await;
    let p = f.review().await;
    let result = f.join(&p).await;
    assert_eq!(result["ok"], true);
    f.app.chat_flags.close();
    assert!(f.app.chat_flags.state().join_reviews.is_empty());
    {
        let state = f.app.chat_flags.state();
        let receipt = state.join_receipts.values().next().unwrap();
        assert_eq!(receipt.status, "acknowledged");
        assert!(receipt.row.is_none());
    }
    assert_eq!(f.open(&result).await["ok"], false);
    assert_eq!(f.status(), "acknowledged");
    assert_eq!(f.count("group.join_by_link"), 1);
    assert_eq!(f.count("chats.get"), 1);
    f.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn preview_uses_only_account_lane_and_ack_then_requires_exact_real_thread_coordination() {
    let f = Fixture::new("valid").await;
    let held =
        crate::actions::thread_lock(&f.app.action_locks, "owner", "-1000000000042", None).unwrap();
    let p = f.review().await;
    assert_eq!(p["canJoin"], true);
    assert_eq!(f.join(&p).await, unknown());
    assert_eq!(f.status(), "unknown");
    assert_eq!(f.count("group.join_by_link"), 1);
    assert_eq!(f.count("chats.get"), 0);
    drop(held);
    assert!(
        f.app
            .core
            .ingest()
            .with_ingest(
                |ing| ch_db::get_conversation(ing.db().conn(), "owner", "-1000000000042")
                    .unwrap()
                    .is_none()
            )
            .await
            .unwrap()
    );
    f.no_messages().await;
    f.stop().await;
}
