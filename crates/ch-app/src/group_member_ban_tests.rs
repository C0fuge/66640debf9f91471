//! Actual synthetic process/Host requests in isolated storage; run in cloud only.
#[path = "pinned_admission_assertions.rs"]
mod admission_notices;
use super::*;
use crate::wire::Request;
use ch_core::{
    host::MemorySecretStore,
    runtime::{CoreConfig, NewAccount, SpecDefaults},
};
use std::path::Path;
async fn fixture(mode: &str) -> (Arc<App>, Thread) {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let plugin = root.join("plugins/group_fixture");
    std::fs::create_dir_all(&plugin).unwrap();
    let script =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/group_metadata_plugin.py");
    std::fs::write(plugin.join("plugin.json"),json!({"id":"group_fixture","name":"Synthetic group metadata","version":"0.0.0","api_version":"1.5.0","entry":["python3","-B","-s",script,mode],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
    let mut config = CoreConfig::new(root, Arc::new(MemorySecretStore::new()));
    config.host.env.insert(
        "CH_GROUP_TRACE".into(),
        root.join("trace.jsonl").to_string_lossy().into_owned(),
    );
    for key in [
        "CH_DATA_DIR",
        "HOME",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_STATE_HOME",
        "XDG_CACHE_HOME",
        "XDG_RUNTIME_DIR",
    ] {
        let path = root.join(key);
        std::fs::create_dir_all(&path).unwrap();
        config
            .host
            .env
            .insert(key.into(), path.to_string_lossy().into_owned());
    }
    let app = Arc::new(App::open(config, Some(temp)).await.unwrap());
    app.core.accounts().set_spec_defaults(SpecDefaults {
        ghost: true,
        ..Default::default()
    });
    let mut changes = app.core.subscribe();
    let mut startup_events = app.subscribe();
    app.core
        .accounts()
        .add(NewAccount::new("group_fixture").id("owner"))
        .await
        .unwrap();
    // The committed status event and the persisted Host account snapshot have
    // independent producers. Observing either on this Core receiver does not
    // mean the App event pump has delivered its startup invalidations yet.
    let startup_invalidations = wait_step(async {
        let mut ingested = false;
        let mut persisted = false;
        let mut notifications = 0;
        while !ingested || !persisted {
            match changes.recv().await.unwrap() {
                ch_core::runtime::CoreChange::Ingested { applied, .. }
                    if applied.account_id == "owner" =>
                {
                    assert_eq!(applied.event, "status");
                    notifications += 1;
                    ingested = applied.changes.iter().any(|change| {
                        matches!(change,
                            ch_core::ingest::Change::AccountStatus {state, me, ..}
                            if state == "connected" && me.as_deref() == Some("100"))
                    });
                }
                ch_core::runtime::CoreChange::Host(ch_core::host::StateChange::Account(info))
                    if info.account_id == "owner" =>
                {
                    notifications += 1;
                    persisted = info.phase == ch_core::host::AccountPhase::Running
                        && info.state == ch_protocol::events::AccountState::Connected
                        && !info.reconnecting
                        && info.me.as_ref().is_some_and(|me| me.id == "100");
                }
                ch_core::runtime::CoreChange::Account(ch_core::runtime::AccountChange::Added {
                    account_id,
                    ..
                }) if account_id == "owner" => {
                    notifications += 1;
                }
                _ => {}
            }
        }
        notifications
    })
    .await;
    wait_step(async {
        let mut delivered = 0;
        while delivered < startup_invalidations {
            match startup_events.recv().await.unwrap() {
                crate::Invalidation::Account { account_id } if account_id == "owner" => {
                    delivered += 1;
                }
                crate::Invalidation::Inventory | crate::Invalidation::Reset => {}
                event => panic!("Unexpected fixture startup invalidation: {event:?}"),
            }
        }
    })
    .await;
    app.core
        .ingest()
        .with_ingest(|ingest| -> ch_db::Result<()> {
            let tx = ingest.db().transaction()?;
            for (chat, kind) in [
                ("group", "group"),
                ("other", "group"),
                ("channel", "channel"),
                ("dm", "dm"),
            ] {
                ch_db::insert_conversation(
                    &tx,
                    &ConversationRow {
                        account_id: "owner".into(),
                        chat_id: chat.into(),
                        kind: kind.into(),
                        title: Some("Cached title".into()),
                        about: Some("Cached about".into()),
                        created_at: 1,
                        ..Default::default()
                    },
                )?;
            }
            tx.commit()?;
            Ok(())
        })
        .await
        .unwrap()
        .unwrap();
    (
        app,
        Thread {
            account_id: "owner".into(),
            chat_id: "group".into(),
            topic_id: None,
        },
    )
}
async fn wait_step<T>(future: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(5), future)
        .await
        .unwrap()
}
async fn wait(mut condition: impl FnMut() -> bool) {
    wait_step(async {
        while !condition() {
            tokio::task::yield_now().await;
        }
    })
    .await;
}
async fn call(app: &App, method: &str, params: Value) -> Value {
    app.request(json!({"method":method,"params":params})).await
}
async fn preview(app: &App, thread: &Thread) -> Value {
    call(
        app,
        "readGroupMemberBan",
        json!({"thread":thread,"userId":"200"}),
    )
    .await
}
async fn change(app: &App, thread: &Thread, context: &Value, id: &str, banned: bool) -> Value {
    call(
        app,
        "setGroupMemberBan",
        json!({"thread":thread,"context":context,"userId":id,"banned":banned}),
    )
    .await
}
fn trace(app: &App) -> Vec<Value> {
    std::fs::read_to_string(app.core.data_dir().join("trace.jsonl"))
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}
fn calls(app: &App, method: &str) -> usize {
    trace(app)
        .iter()
        .filter(|row| row["method"] == method)
        .count()
}
async fn control(app: &App, command: &str) {
    let _: Value = app
        .core
        .host()
        .call(
            "group_fixture",
            "messages.fetch_recent",
            &json!({"account_id":"owner","chat_id":command,"limit":1}),
        )
        .await
        .unwrap();
}
async fn cached(app: &App, thread: &Thread) -> ConversationRow {
    let thread = thread.clone();
    app.read(move |db| {
        Ok(ch_db::get_conversation(db.conn(), &thread.account_id, &thread.chat_id)?.unwrap())
    })
    .await
    .unwrap()
}
fn refused(reply: &Value) {
    assert_eq!(reply["ok"], false, "{reply}");
    assert!(reply["error"].get("outcomeUnknown").is_none(), "{reply}");
}
#[test]
fn exact_required_wire_pair_and_nullable_observation() {
    let thread = json!({"accountId":"a","chatId":"g","topicId":null});
    for (method, params) in [
        (
            "readGroupMemberBan",
            json!({"thread":thread,"userId":"200"}),
        ),
        (
            "setGroupMemberBan",
            json!({"thread":thread,"context":"c","userId":"200","banned":true}),
        ),
    ] {
        assert!(
            serde_json::from_value::<Request>(json!({"method":method,"params":params})).is_ok()
        );
        for key in params.as_object().unwrap().keys() {
            let mut missing = params.clone();
            missing.as_object_mut().unwrap().remove(key);
            assert!(
                serde_json::from_value::<Request>(json!({"method":method,"params":missing}))
                    .is_err()
            );
        }
        let mut extra = params.clone();
        extra["until"] = Value::Null;
        assert!(
            serde_json::from_value::<Request>(json!({"method":method,"params":extra})).is_err()
        );
        let mut missing = params.clone();
        missing["thread"].as_object_mut().unwrap().remove("topicId");
        assert!(
            serde_json::from_value::<Request>(json!({"method":method,"params":missing})).is_err()
        );
    }
    let t: Thread = serde_json::from_value(thread).unwrap();
    let raw = json!({"chat_id":"g","user_id":"200","title":null,"user_label":null,"kind":null,"state":"member","can_set":false});
    assert!(Observation::decode(raw.clone(), &t, "200").is_ok());
    for key in raw.as_object().unwrap().keys() {
        let mut missing = raw.clone();
        missing.as_object_mut().unwrap().remove(key);
        assert!(Observation::decode(missing, &t, "200").is_err(), "{key}");
    }
    for field in ["title", "user_label", "kind"] {
        let mut actionable = raw.clone();
        actionable["can_set"] = json!(true);
        actionable["title"] = json!("Group");
        actionable["user_label"] = json!("Person");
        actionable["kind"] = json!("supergroup");
        actionable[field] = Value::Null;
        assert!(Observation::decode(actionable, &t, "200").is_err());
    }
    for value in [Value::Null, json!("true"), json!(1)] {
        assert!(serde_json::from_value::<Request>(json!({"method":"setGroupMemberBan","params":{"thread":t,"context":"c","userId":"200","banned":value}})).is_err());
    }
}
#[tokio::test]
async fn exact_ban_and_unban_are_one_use_null_only_and_emit_no_events_or_cache_writes() {
    for (mode, banned, state) in [
        ("member-ban-good", true, "member"),
        ("member-ban-banned", false, "permanently_banned"),
    ] {
        let (app, t) = fixture(mode).await;
        let before = cached(&app, &t).await;
        let mut events = app.subscribe();
        let mut core_events = app.core.subscribe();
        let view = preview(&app, &t).await;
        assert_eq!(view["ok"], true, "{view}");
        assert_eq!(view["value"]["state"], state);
        assert_eq!(view["value"]["userLabel"], "Fresh selected person");
        assert_eq!(view["value"]["canSet"], true);
        let context = &view["value"]["context"];
        let result = change(&app, &t, context, "200", banned).await;
        assert_eq!(result["ok"], true, "{result}");
        assert!(result["value"].is_null());
        refused(&change(&app, &t, context, "200", banned).await);
        let writes: Vec<_> = trace(&app)
            .into_iter()
            .filter(|row| row["method"] == "members.ban")
            .collect();
        assert_eq!(writes.len(), 1);
        assert_eq!(
            writes[0]["params"],
            json!({"account_id":"owner","chat_id":"group","user_id":"200","banned":banned})
        );
        assert_eq!(cached(&app, &t).await, before);
        // The original preview, setter and refused replay are three App admissions.
        admission_notices::only_pinned_admissions(&mut events, "owner", 3);
        assert!(matches!(
            core_events.try_recv(),
            Err(tokio::sync::broadcast::error::TryRecvError::Empty)
        ));
        app.shutdown().await;
    }
}
#[tokio::test]
async fn pair_only_capabilities_allow_ban_but_keep_existing_chat_get_gates() {
    let (app, t) = fixture("member-ban-only-caps").await;
    let target = app.chat_settings_target(t.clone()).await.unwrap();
    assert_eq!(target.caps.0.len(), 3);
    assert!(!target.caps.has("chat.get"));
    assert!(matches!(
        app.core.host().plugin_state("group_fixture"),
        Some(ch_core::host::PluginState::Running { api_version, .. }) if api_version == "1.5.0"
    ));
    assert!(matches!(
        Original::capture(&app.core, target),
        Err(Failure::Unsupported)
    ));
    for reader in ["readGroupMetadata", "refreshChatFlags"] {
        let reply = call(&app, reader, json!({"thread":t})).await;
        refused(&reply);
        assert_eq!(reply["error"]["code"], "unsupported", "{reply}");
    }
    let view = preview(&app, &t).await;
    assert_eq!(view["ok"], true, "{view}");
    assert_eq!(view["value"]["canSet"], true);
    let context = &view["value"]["context"];
    assert!(context.is_string());
    assert_eq!(
        change(&app, &t, context, "200", true).await,
        json!({"ok":true,"value":null})
    );
    refused(&change(&app, &t, context, "200", true).await);
    assert_eq!(calls(&app, "members.preview_ban"), 1);
    assert_eq!(calls(&app, "members.ban"), 1);
    assert_eq!(calls(&app, "chats.get"), 0);
    assert_eq!(calls(&app, "contacts.list"), 0);
    app.shutdown().await;
}
#[tokio::test]
async fn pair_only_ban_proofs_still_refuse_revocation_and_original_replacement() {
    for replacement in ["storage", "run", "caps", "row"] {
        let (app, t) = fixture("member-ban-only-caps").await;
        let view = preview(&app, &t).await;
        assert_eq!(view["ok"], true, "{view}");
        let context = view["value"]["context"].as_str().unwrap();
        let proof = app.chat_flags.state().member_bans[context].clone();
        assert!(proof.original.live(&app.core).is_ok());
        match replacement {
            "storage" => proof.original.target.original.revocation().cancel(),
            "run" => proof.original.target.run.cancel(),
            "caps" => {
                app.core
                    .host()
                    .restart_plugin("group_fixture")
                    .await
                    .unwrap();
                wait(|| {
                    app.core
                        .host()
                        .plugin_state("group_fixture")
                        .and_then(|state| state.capabilities().cloned())
                        .is_some_and(|caps| !Arc::ptr_eq(&proof.original.target.caps, &caps))
                })
                .await;
            }
            "row" => {
                app.core
                    .ingest()
                    .with_ingest(|ingest| {
                        ingest.db().conn().execute(
                            "UPDATE conversation SET created_at=created_at+1 WHERE chat_id='group'",
                            [],
                        )
                    })
                    .await
                    .unwrap()
                    .unwrap();
            }
            _ => unreachable!(),
        }
        // Retaining the old proof cannot bypass the original lifetime/row fence.
        app.chat_flags
            .state()
            .member_bans
            .insert(context.into(), proof);
        refused(&change(&app, &t, &json!(context), "200", true).await);
        assert_eq!(calls(&app, "members.ban"), 0, "{replacement}");
        assert_eq!(calls(&app, "chats.get"), 0);
        app.shutdown().await;
    }
}
#[tokio::test]
async fn no_fallback_for_bad_negotiation_or_malformed_pair_reads() {
    for mode in [
        "member-ban-old-api",
        "member-ban-no-cap",
        "member-ban-no-preview-cap",
        "member-ban-no-members-cap",
        "member-ban-bad-cap",
        "member-ban-foreign-chat",
        "member-ban-foreign-user",
        "member-ban-missing-null",
        "member-ban-extra",
        "member-ban-bad-bool",
        "member-ban-bad-kind",
        "member-ban-bad-state",
        "member-ban-missing-label",
        "member-ban-oversized",
    ] {
        let (app, t) = fixture(mode).await;
        refused(&preview(&app, &t).await);
        assert!(app.chat_flags.state().member_bans.is_empty());
        assert_eq!(calls(&app, "members.ban"), 0);
        assert_eq!(calls(&app, "chats.get"), 0);
        assert_eq!(calls(&app, "contacts.list"), 0);
        app.shutdown().await;
    }
}
#[tokio::test]
async fn readonly_observations_keep_safe_state_and_labels_without_authority() {
    for mode in [
        "member-ban-readonly",
        "member-ban-unavailable",
        "member-ban-null-readonly",
        "member-ban-blank-readonly",
    ] {
        let (app, t) = fixture(mode).await;
        let view = preview(&app, &t).await;
        assert_eq!(view["ok"], true, "{view}");
        assert_eq!(view["value"]["canSet"], false);
        assert!(view["value"]["context"].is_null());
        if mode == "member-ban-blank-readonly" {
            assert_eq!(view["value"]["title"], "");
            assert_eq!(view["value"]["userLabel"], "");
            assert_eq!(view["value"]["state"], "member");
        }
        if mode == "member-ban-readonly" {
            assert_eq!(view["value"]["state"], "member");
            assert_eq!(view["value"]["title"], "Fresh group");
        }
        assert!(app.chat_flags.state().member_bans.is_empty());
        app.shutdown().await;
    }
}
#[tokio::test]
async fn wrong_pair_operation_topic_and_expired_context_cannot_dispatch() {
    let (app, t) = fixture("member-ban-good").await;
    let view = preview(&app, &t).await;
    let c = &view["value"]["context"];
    refused(&change(&app, &t, c, "201", true).await);
    refused(&change(&app, &t, c, "200", false).await);
    let mut other = t.clone();
    other.chat_id = "other".into();
    refused(&change(&app, &other, c, "200", true).await);
    other = t.clone();
    other.topic_id = Some("1".into());
    refused(&preview(&app, &other).await);
    app.chat_flags
        .state()
        .member_bans
        .get_mut(c.as_str().unwrap())
        .unwrap()
        .expires = Instant::now() - Duration::from_secs(1);
    refused(&change(&app, &t, c, "200", true).await);
    assert_eq!(calls(&app, "members.ban"), 0);
    app.shutdown().await;
}
#[tokio::test]
async fn frozen_mutation_requires_empty_object_and_preserves_definite_or_unknown_failure() {
    for mode in [
        "member-ban-null-write",
        "member-ban-bool-write",
        "member-ban-rich-write",
        "member-ban-unknown",
        "member-ban-denied",
    ] {
        let (app, t) = fixture(mode).await;
        let view = preview(&app, &t).await;
        let reply = change(&app, &t, &view["value"]["context"], "200", true).await;
        if mode == "member-ban-denied" {
            refused(&reply);
        } else {
            assert_eq!(reply["error"]["outcomeUnknown"], true, "{reply}");
            assert_eq!(reply["error"]["retrySafe"], false);
        }
        refused(&change(&app, &t, &view["value"]["context"], "200", true).await);
        assert_eq!(calls(&app, "members.ban"), 1);
        app.shutdown().await;
    }
}
#[tokio::test]
async fn same_shared_budget_preserves_live_proofs_and_original_read_admission_expiry() {
    let (app, t) = fixture("member-ban-good").await;
    control(&app, "hold").await;
    let request = tokio::spawn({
        let app = app.clone();
        let t = t.clone();
        async move { preview(&app, &t).await }
    });
    wait(|| calls(&app, "members.preview_ban") == 1).await;
    let lower = Instant::now() + TTL;
    control(&app, "release").await;
    let view = request.await.unwrap();
    assert_eq!(view["ok"], true, "{view}");
    let seed =
        app.chat_flags.state().member_bans[view["value"]["context"].as_str().unwrap()].clone();
    assert!(seed.expires <= lower);
    {
        let mut state = app.chat_flags.state();
        state.member_bans.clear();
        for n in 0..LIMIT {
            let mut p = seed.clone();
            p.original.target = Arc::new(Target {
                thread: Thread {
                    account_id: format!("held-{n}"),
                    ..t.clone()
                },
                owner: p.original.target.owner.clone(),
                original: p.original.target.original.clone(),
                self_id: p.original.target.self_id.clone(),
                row: p.original.target.row.clone(),
                caps: p.original.target.caps.clone(),
                run: p.original.target.run.clone(),
            });
            state.member_bans.insert(format!("proof-{n}"), p);
        }
    }
    let full = preview(&app, &t).await;
    assert_eq!(full["ok"], true, "{full}");
    assert!(full["value"]["context"].is_null());
    assert_eq!(full["value"]["canSet"], false);
    assert_eq!(full["value"]["state"], "member");
    assert_eq!(app.chat_flags.state().group_proof_count(), LIMIT);
    app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn caller_loss_retains_actual_slot_lane_thread_and_original_row_until_settlement() {
    let (app, thread) = fixture("member-ban-good").await;
    let view = preview(&app, &thread).await;
    control(&app, "hold").await;
    let owner = app.clone();
    let original = thread.clone();
    let context = view["value"]["context"].clone();
    let caller =
        tokio::spawn(async move { change(&owner, &original, &context, "200", true).await });
    wait(|| calls(&app, "members.ban") == 1).await;
    caller.abort();
    let _ = caller.await;
    wait(|| trace(&app).iter().any(|row| row.get("cancel").is_some())).await;
    assert_eq!(app.chat_flags.slots.available_permits(), 3);
    assert!(app.action_lock(&thread).await.is_err());
    let other = Thread {
        chat_id: "other".into(),
        ..thread.clone()
    };
    refused(&preview(&app, &other).await);
    refused(&call(&app, "readGroupMetadata", json!({"thread":other})).await);
    app.core
        .ingest()
        .with_ingest(|ingest| {
            ingest.db().conn().execute(
                "UPDATE conversation SET created_at=created_at+1 WHERE chat_id='group'",
                [],
            )
        })
        .await
        .unwrap()
        .unwrap();
    control(&app, "release").await;
    wait(|| app.chat_flags.slots.available_permits() == 4).await;
    assert!(app.action_lock(&thread).await.is_ok());
    assert_eq!(calls(&app, "members.ban"), 1);
    assert!(app.chat_flags.state().member_bans.is_empty());
    app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn shutdown_drains_real_ban_after_losing_both_callers() {
    let (app, thread) = fixture("member-ban-hold-shutdown").await;
    let view = preview(&app, &thread).await;
    control(&app, "hold").await;
    let owner = app.clone();
    let original = thread.clone();
    let context = view["value"]["context"].clone();
    let caller =
        tokio::spawn(async move { change(&owner, &original, &context, "200", true).await });
    wait(|| calls(&app, "members.ban") == 1).await;
    caller.abort();
    let _ = caller.await;
    let closing = {
        let app = app.clone();
        tokio::spawn(async move { app.shutdown().await })
    };
    wait(|| trace(&app).iter().any(|row| row["shutdownWaiting"] == true)).await;
    assert!(!closing.is_finished());
    closing.abort();
    let _ = closing.await;
    assert_eq!(app.chat_flags.slots.available_permits(), 3);
    assert!(app.action_lock(&thread).await.is_err());
    assert!(
        App::open(
            CoreConfig::new(app.core.data_dir(), Arc::new(MemorySecretStore::new())),
            None
        )
        .await
        .is_err()
    );
    std::fs::write(
        app.core.data_dir().join("release-group-shutdown"),
        b"release",
    )
    .unwrap();
    wait_step(app.shutdown()).await;
    assert_eq!(app.chat_flags.slots.available_permits(), 4);
    assert_eq!(
        trace(&app)
            .iter()
            .filter(|row| row["settledMethod"] == "members.ban")
            .count(),
        1
    );
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn four_actual_jobs_across_accounts_remain_held_after_caller_cancellation() {
    let (app, thread) = fixture("member-ban-good").await;
    let mut threads = vec![thread.clone()];
    for account in ["second", "third", "fourth"] {
        app.core
            .accounts()
            .add(NewAccount::new("group_fixture").id(account))
            .await
            .unwrap();
        wait(|| {
            app.core
                .host()
                .account("group_fixture", account)
                .is_some_and(|info| info.me.is_some())
        })
        .await;
        let owner = account.to_owned();
        app.core
            .ingest()
            .with_ingest(move |ingest| -> ch_db::Result<()> {
                let tx = ingest.db().transaction()?;
                ch_db::insert_conversation(
                    &tx,
                    &ConversationRow {
                        account_id: owner,
                        chat_id: "group".into(),
                        kind: "group".into(),
                        created_at: 1,
                        ..Default::default()
                    },
                )?;
                tx.commit()?;
                Ok(())
            })
            .await
            .unwrap()
            .unwrap();
        threads.push(Thread {
            account_id: account.into(),
            ..thread.clone()
        });
    }
    let mut reviews = Vec::new();
    for thread in &threads {
        let view = preview(&app, thread).await;
        assert_eq!(view["ok"], true, "{view}");
        reviews.push(view["value"]["context"].clone());
    }
    control(&app, "hold").await;
    let mut callers = Vec::new();
    for (thread, context) in threads.iter().cloned().zip(reviews) {
        let owner = app.clone();
        callers.push(tokio::spawn(async move {
            change(&owner, &thread, &context, "200", true).await
        }));
    }
    wait(|| calls(&app, "members.ban") == 4).await;
    for caller in callers {
        caller.abort();
        let _ = caller.await;
    }
    wait(|| {
        trace(&app)
            .iter()
            .filter(|row| row.get("cancel").is_some())
            .count()
            == 4
    })
    .await;
    assert_eq!(app.chat_flags.slots.available_permits(), 0);
    for thread in &threads {
        assert!(app.action_lock(thread).await.is_err());
    }
    let fifth = Thread {
        account_id: "fifth".into(),
        ..thread
    };
    refused(&preview(&app, &fifth).await);
    assert_eq!(calls(&app, "members.preview_ban"), 4);
    control(&app, "release").await;
    wait(|| app.chat_flags.slots.available_permits() == 4).await;
    assert_eq!(calls(&app, "members.ban"), 4);
    for thread in &threads {
        assert!(app.action_lock(thread).await.is_ok());
    }
    app.shutdown().await;
}
#[tokio::test]
async fn all_shared_readers_revoke_ban_proofs_and_ban_reads_revoke_every_sibling() {
    let (app, t) = fixture("member-ban-good").await;
    for reader in [
        "refreshChatFlags",
        "readGroupMetadata",
        "readGroupSlowMode",
        "readGroupInviteLink",
        "readGroupPermissions",
        "readGroupInviteChoices",
    ] {
        let ban = preview(&app, &t).await;
        let result = call(&app, reader, json!({"thread":t})).await;
        assert_eq!(result["ok"], true, "{reader}: {result}");
        assert!(app.chat_flags.state().member_bans.is_empty());
        refused(&change(&app, &t, &ban["value"]["context"], "200", true).await);
        assert_eq!(preview(&app, &t).await["ok"], true);
        let state = app.chat_flags.state();
        assert!(
            state.metadata.is_empty()
                && state.slow_mode.is_empty()
                && state.invite.is_empty()
                && state.permissions.is_empty()
                && state.member_choices.is_empty()
                && state.member_invites.is_empty()
        );
    }
    let choices = call(&app, "readGroupInviteChoices", json!({"thread":t})).await;
    let ban = preview(&app, &t).await;
    refused(
        &call(
            &app,
            "readGroupMemberInvite",
            json!({"thread":t,"choiceContext":choices["value"]["choiceContext"],"userId":"200"}),
        )
        .await,
    );
    // Failed replacement on an existing unsupported row still invalidates the account's old proof.
    let other = Thread {
        chat_id: "dm".into(),
        ..t.clone()
    };
    refused(&preview(&app, &other).await);
    refused(&change(&app, &t, &ban["value"]["context"], "200", true).await);
    assert_eq!(calls(&app, "members.ban"), 0);
    app.shutdown().await;
}
#[tokio::test]
async fn all_six_group_families_plus_invitation_choices_count_toward_one_capacity() {
    let (app, t) = fixture("member-ban-good").await;
    let metadata = call(&app, "readGroupMetadata", json!({"thread":t})).await;
    let metadata =
        app.chat_flags.state().metadata[metadata["value"]["context"].as_str().unwrap()].clone();
    let slow = call(&app, "readGroupSlowMode", json!({"thread":t})).await;
    let slow = app.chat_flags.state().slow_mode[slow["value"]["context"].as_str().unwrap()].clone();
    let link = call(&app, "readGroupInviteLink", json!({"thread":t})).await;
    let link = app.chat_flags.state().invite[link["value"]["context"].as_str().unwrap()].clone();
    let permissions = call(&app, "readGroupPermissions", json!({"thread":t})).await;
    let permissions = app.chat_flags.state().permissions
        [permissions["value"]["context"].as_str().unwrap()]
    .clone();
    let choices = call(&app, "readGroupInviteChoices", json!({"thread":t})).await;
    let choice = app.chat_flags.state().member_choices
        [choices["value"]["choiceContext"].as_str().unwrap()]
    .clone();
    let invite = call(
        &app,
        "readGroupMemberInvite",
        json!({"thread":t,"choiceContext":choices["value"]["choiceContext"],"userId":"200"}),
    )
    .await;
    let invite =
        app.chat_flags.state().member_invites[invite["value"]["context"].as_str().unwrap()].clone();
    let ban = preview(&app, &t).await;
    let ban = app.chat_flags.state().member_bans[ban["value"]["context"].as_str().unwrap()].clone();
    {
        let mut s = app.chat_flags.state();
        s.metadata.insert("metadata".into(), metadata);
        s.slow_mode.insert("slow".into(), slow);
        s.invite.insert("link".into(), link);
        s.permissions.insert("permissions".into(), permissions);
        s.member_choices.insert("choices".into(), choice);
        s.member_invites.insert("invitation".into(), invite);
        s.member_bans.clear();
        for n in 0..58 {
            s.member_bans.insert(format!("ban-{n}"), ban.clone());
        }
        assert_eq!(s.group_proof_count(), LIMIT);
    }
    let job = Job {
        original: ban.original.clone(),
        user_id: "200".into(),
        write: None,
        expires: ban.expires,
        deadline: tokio::time::Instant::now() + TTL,
    };
    let view = app
        .chat_flags
        .member_ban_review(&app.core, &job, &CancellationToken::new(), ban.observed)
        .unwrap();
    assert!(view["context"].is_null());
    assert_eq!(view["canSet"], false);
    assert_eq!(view["state"], "member");
    assert_eq!(app.chat_flags.state().group_proof_count(), LIMIT);
    app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn row_replacement_after_dispatch_is_unknown_and_shared_writers_revoke_sixth_family() {
    let (app, thread) = fixture("member-ban-good").await;
    for (reader, writer, patch) in [
        (
            "readGroupMetadata",
            "setGroupTitle",
            json!({"title":"Changed title"}),
        ),
        (
            "readGroupMetadata",
            "setGroupAbout",
            json!({"about":"Changed about"}),
        ),
        (
            "readGroupSlowMode",
            "setGroupSlowMode",
            json!({"seconds":5}),
        ),
        (
            "readGroupInviteLink",
            "useGroupInviteLink",
            json!({"revoke":false}),
        ),
        (
            "readGroupPermissions",
            "setGroupPermissions",
            json!({"permissions":{"invite_users":false}}),
        ),
    ] {
        let view = preview(&app, &thread).await;
        let proof =
            app.chat_flags.state().member_bans[view["value"]["context"].as_str().unwrap()].clone();
        let authority = call(&app, reader, json!({"thread":thread})).await;
        assert_eq!(authority["ok"], true);
        app.chat_flags
            .state()
            .member_bans
            .insert("sibling-pair".into(), proof);
        let mut params = patch;
        params["thread"] = json!(thread);
        params["context"] = authority["value"]["context"].clone();
        assert_eq!(call(&app, writer, params).await["ok"], true);
        assert!(app.chat_flags.state().member_bans.is_empty());
    }
    let view = preview(&app, &thread).await;
    let proof =
        app.chat_flags.state().member_bans[view["value"]["context"].as_str().unwrap()].clone();
    let flags = call(&app, "refreshChatFlags", json!({"thread":thread})).await;
    app.chat_flags
        .state()
        .member_bans
        .insert("sibling-pair".into(), proof);
    assert_eq!(call(&app,"setChatFlag",json!({"thread":thread,"sessionId":flags["value"]["sessionId"],"contextToken":flags["value"]["contextToken"],"flag":"pinned","value":true})).await["ok"],true);
    assert!(app.chat_flags.state().member_bans.is_empty());
    let view = preview(&app, &thread).await;
    control(&app, "hold").await;
    let owner = app.clone();
    let original = thread.clone();
    let context = view["value"]["context"].clone();
    let caller =
        tokio::spawn(async move { change(&owner, &original, &context, "200", true).await });
    wait(|| calls(&app, "members.ban") == 1).await;
    app.core
        .ingest()
        .with_ingest(|ingest| {
            ingest.db().conn().execute(
                "UPDATE conversation SET created_at=created_at+1 WHERE chat_id='group'",
                [],
            )
        })
        .await
        .unwrap()
        .unwrap();
    control(&app, "release").await;
    let reply = wait_step(caller).await.unwrap();
    assert_eq!(reply["error"]["outcomeUnknown"], true);
    assert_eq!(reply["error"]["retrySafe"], false);
    assert_eq!(calls(&app, "members.ban"), 1);
    app.shutdown().await;
}
#[tokio::test]
async fn original_self_and_original_row_cannot_be_replaced_before_dispatch() {
    for command in ["new-self", "new-self-hash"] {
        let (app, t) = fixture("member-ban-good").await;
        let view = preview(&app, &t).await;
        control(&app, command).await;
        wait(|| {
            let me = app
                .core
                .host()
                .account("group_fixture", "owner")
                .unwrap()
                .me
                .unwrap();
            if command == "new-self" {
                me.display_name.as_deref() == Some("Changed self, same ID")
            } else {
                me.ext.unwrap()["telegram"]["access_hash"] == "202"
            }
        })
        .await;
        refused(&change(&app, &t, &view["value"]["context"], "200", true).await);
        assert_eq!(calls(&app, "members.ban"), 0);
        app.shutdown().await;
    }
    let (app, t) = fixture("member-ban-good").await;
    let view = preview(&app, &t).await;
    app.core
        .ingest()
        .with_ingest(|ingest| {
            ingest.db().conn().execute(
                "UPDATE conversation SET created_at=created_at+1 WHERE chat_id='group'",
                [],
            )
        })
        .await
        .unwrap()
        .unwrap();
    refused(&change(&app, &t, &view["value"]["context"], "200", true).await);
    assert_eq!(calls(&app, "members.ban"), 0);
    app.shutdown().await;
}
