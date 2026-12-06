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
    std::fs::write(plugin.join("plugin.json"),json!({"id":"group_fixture","name":"Synthetic group metadata","version":"0.0.0","api_version":"1.6.0","entry":["python3","-B","-s",script,mode],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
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
        "readGroupMemberAdmin",
        json!({"thread":thread,"userId":"200"}),
    )
    .await
}
async fn change(app: &App, thread: &Thread, context: &Value, id: &str, admin: bool) -> Value {
    call(
        app,
        "setGroupMemberAdmin",
        json!({"thread":thread,"context":context,"userId":id,"admin":admin,"rights":if admin {draft(false)} else {Value::Null}}),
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
#[tokio::test]
async fn same_shared_budget_preserves_live_proofs_and_original_read_admission_expiry() {
    let (app, t) = fixture("member-admin-good").await;
    control(&app, "hold").await;
    let request = tokio::spawn({
        let app = app.clone();
        let t = t.clone();
        async move { preview(&app, &t).await }
    });
    wait(|| calls(&app, "members.preview_admin") == 1).await;
    let lower = Instant::now() + TTL;
    control(&app, "release").await;
    let view = request.await.unwrap();
    assert_eq!(view["ok"], true, "{view}");
    let seed =
        app.chat_flags.state().member_admins[view["value"]["context"].as_str().unwrap()].clone();
    assert!(seed.expires <= lower);
    {
        let mut state = app.chat_flags.state();
        state.member_admins.clear();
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
            state.member_admins.insert(format!("proof-{n}"), p);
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
    let (app, thread) = fixture("member-admin-good").await;
    let view = preview(&app, &thread).await;
    control(&app, "hold").await;
    let owner = app.clone();
    let original = thread.clone();
    let context = view["value"]["context"].clone();
    let caller =
        tokio::spawn(async move { change(&owner, &original, &context, "200", true).await });
    wait(|| calls(&app, "members.set_admin") == 1).await;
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
    assert_eq!(calls(&app, "members.set_admin"), 1);
    assert!(app.chat_flags.state().member_admins.is_empty());
    app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn shutdown_drains_real_admin_write_after_losing_both_callers() {
    let (app, thread) = fixture("member-admin-hold-shutdown").await;
    let view = preview(&app, &thread).await;
    control(&app, "hold").await;
    let owner = app.clone();
    let original = thread.clone();
    let context = view["value"]["context"].clone();
    let caller =
        tokio::spawn(async move { change(&owner, &original, &context, "200", true).await });
    wait(|| calls(&app, "members.set_admin") == 1).await;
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
            .filter(|row| row["settledMethod"] == "members.set_admin")
            .count(),
        1
    );
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn four_actual_jobs_across_accounts_remain_held_after_caller_cancellation() {
    let (app, thread) = fixture("member-admin-good").await;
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
    wait(|| calls(&app, "members.set_admin") == 4).await;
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
    assert_eq!(calls(&app, "members.preview_admin"), 4);
    control(&app, "release").await;
    wait(|| app.chat_flags.slots.available_permits() == 4).await;
    assert_eq!(calls(&app, "members.set_admin"), 4);
    for thread in &threads {
        assert!(app.action_lock(thread).await.is_ok());
    }
    app.shutdown().await;
}
#[tokio::test]
async fn all_shared_readers_revoke_admin_proofs_and_admin_reads_revoke_every_sibling() {
    let (app, t) = fixture("member-admin-good").await;
    for reader in [
        "refreshChatFlags",
        "readGroupMetadata",
        "readGroupSlowMode",
        "readGroupInviteLink",
        "readGroupPermissions",
        "readGroupInviteChoices",
        "readGroupMemberBan",
    ] {
        let ban = preview(&app, &t).await;
        let mut params = json!({"thread":t});
        if reader == "readGroupMemberBan" {
            params["userId"] = json!("200");
        }
        let result = call(&app, reader, params).await;
        assert_eq!(result["ok"], true, "{reader}: {result}");
        assert!(app.chat_flags.state().member_admins.is_empty());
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
                && state.member_bans.is_empty()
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
    assert_eq!(calls(&app, "members.set_admin"), 0);
    app.shutdown().await;
}
#[tokio::test]
async fn original_self_and_original_row_cannot_be_replaced_before_dispatch() {
    for command in ["new-self", "new-self-hash"] {
        let (app, t) = fixture("member-admin-good").await;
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
        assert_eq!(calls(&app, "members.set_admin"), 0);
        app.shutdown().await;
    }
    let (app, t) = fixture("member-admin-good").await;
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
    assert_eq!(calls(&app, "members.set_admin"), 0);
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn row_replacement_after_dispatch_is_unknown_and_shared_writers_revoke_seventh_family() {
    let (app, thread) = fixture("member-admin-good").await;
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
        let proof = app.chat_flags.state().member_admins
            [view["value"]["context"].as_str().unwrap()]
        .clone();
        let authority = call(&app, reader, json!({"thread":thread})).await;
        assert_eq!(authority["ok"], true);
        app.chat_flags
            .state()
            .member_admins
            .insert("sibling-pair".into(), proof);
        let mut params = patch;
        params["thread"] = json!(thread);
        params["context"] = authority["value"]["context"].clone();
        assert_eq!(call(&app, writer, params).await["ok"], true);
        assert!(app.chat_flags.state().member_admins.is_empty());
    }
    let view = preview(&app, &thread).await;
    let proof =
        app.chat_flags.state().member_admins[view["value"]["context"].as_str().unwrap()].clone();
    let flags = call(&app, "refreshChatFlags", json!({"thread":thread})).await;
    app.chat_flags
        .state()
        .member_admins
        .insert("sibling-pair".into(), proof);
    assert_eq!(call(&app,"setChatFlag",json!({"thread":thread,"sessionId":flags["value"]["sessionId"],"contextToken":flags["value"]["contextToken"],"flag":"pinned","value":true})).await["ok"],true);
    assert!(app.chat_flags.state().member_admins.is_empty());
    let view = preview(&app, &thread).await;
    control(&app, "hold").await;
    let owner = app.clone();
    let original = thread.clone();
    let context = view["value"]["context"].clone();
    let caller =
        tokio::spawn(async move { change(&owner, &original, &context, "200", true).await });
    wait(|| calls(&app, "members.set_admin") == 1).await;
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
    assert_eq!(calls(&app, "members.set_admin"), 1);
    app.shutdown().await;
}

fn draft(value: bool) -> Value {
    json!({"change_info":value,"delete_messages":value,"ban_users":value,"invite_users":value,
        "pin_messages":value,"add_admins":value,"manage_call":value,"manage_topics":value})
}
fn observed(state: &str) -> Value {
    json!({"chat_id":"g","user_id":"200","title":"Fresh group","user_label":"Fresh person",
        "kind":"supergroup","state":state,"rights":if state == "admin" {draft(false)} else {Value::Null},
        "grantable":draft(true),"rank":null,"can_set":true,"can_demote":state == "admin"})
}
fn thread() -> Thread {
    serde_json::from_value(json!({"accountId":"a","chatId":"g","topicId":null})).unwrap()
}
#[test]
fn exact_required_closed_requests_and_nullable_observation() {
    let t = thread();
    for (method, params) in [
        ("readGroupMemberAdmin", json!({"thread":t,"userId":"200"})),
        (
            "setGroupMemberAdmin",
            json!({"thread":t,"userId":"200","context":"c","admin":true,"rights":draft(false)}),
        ),
        (
            "setGroupMemberAdmin",
            json!({"thread":t,"userId":"200","context":"c","admin":false,"rights":null}),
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
                    .is_err(),
                "{method}:{key}"
            );
        }
        for key in ["rank", "extra"] {
            let mut extra = params.clone();
            extra[key] = Value::Null;
            assert!(
                serde_json::from_value::<Request>(json!({"method":method,"params":extra})).is_err()
            );
        }
        let mut missing = params.clone();
        missing["thread"].as_object_mut().unwrap().remove("topicId");
        assert!(
            serde_json::from_value::<Request>(json!({"method":method,"params":missing})).is_err()
        );
    }
    for admin in [Value::Null, json!(1), json!("true")] {
        assert!(serde_json::from_value::<Request>(json!({"method":"setGroupMemberAdmin","params":{"thread":t,"userId":"200","context":"c","admin":admin,"rights":null}})).is_err());
    }
    for rank in [Value::Null, json!(""), json!("rank")] {
        assert!(serde_json::from_value::<Request>(json!({"method":"setGroupMemberAdmin","params":{"thread":t,"userId":"200","context":"c","admin":true,"rights":draft(false),"rank":rank}})).is_err());
    }
    let raw = observed("member");
    assert!(Observation::decode(raw.clone(), &t, "200").is_ok());
    for key in raw.as_object().unwrap().keys() {
        let mut missing = raw.clone();
        missing.as_object_mut().unwrap().remove(key);
        assert!(Observation::decode(missing, &t, "200").is_err(), "{key}");
    }
    for (key, value) in [
        ("extra", json!(true)),
        ("can_set", json!(1)),
        ("can_demote", json!(true)),
        ("rights", draft(false)),
        ("grantable", Value::Null),
        ("title", Value::Null),
        ("user_label", json!(" ")),
        ("kind", json!("basicGroup")),
        ("rank", json!("tag")),
        ("state", json!("creator")),
        ("user_id", json!("201")),
    ] {
        let mut bad = raw.clone();
        bad[key] = value;
        assert!(Observation::decode(bad, &t, "200").is_err(), "{key}");
    }
    for key in ["title", "user_label", "rank"] {
        let mut bad = observed("admin");
        bad[key] = json!("\u{0001}");
        assert!(Observation::decode(bad, &t, "200").is_err());
    }
    let mut readonly = observed("unavailable");
    readonly["can_set"] = json!(false);
    readonly["grantable"] = Value::Null;
    for value in [Value::Null, json!(""), json!("   ")] {
        readonly["title"] = value.clone();
        readonly["user_label"] = value;
        assert!(Observation::decode(readonly.clone(), &t, "200").is_ok());
    }
}
#[test]
fn eight_literal_rights_promotion_patch_ceilings_rank_and_demotion() {
    let rights: AdminRights = serde_json::from_value(draft(false)).unwrap();
    let t = thread();
    let member = Observation::decode(observed("member"), &t, "200").unwrap();
    let promotion = member.change(true, Some(&rights)).unwrap();
    let mut expected = draft(false);
    expected["other"] = json!(true);
    assert_eq!(promotion.rights.unwrap(), expected);
    assert!(member.change(true, None).is_err());
    assert!(member.change(false, None).is_err());
    let admin = Observation::decode(observed("admin"), &t, "200").unwrap();
    assert!(admin.change(true, Some(&rights)).is_err());
    for (key, _) in rights.values() {
        let mut changed = draft(false);
        changed[key] = json!(true);
        let changed: AdminRights = serde_json::from_value(changed).unwrap();
        let write = admin.change(true, Some(&changed)).unwrap();
        assert_eq!(write.rights.unwrap(), json!({key:true}));
    }
    let demotion = admin.change(false, None).unwrap();
    assert!(!demotion.admin);
    assert!(demotion.rights.is_none());
    assert!(admin.change(false, Some(&rights)).is_err());
    for rank in ["", "Literal <rank>"] {
        let mut raw = observed("admin");
        raw["rank"] = json!(rank);
        raw["can_demote"] = json!(false);
        let admin = Observation::decode(raw, &t, "200").unwrap();
        assert_eq!(admin.rank.as_deref(), Some(rank));
        assert!(admin.change(false, None).is_err());
        assert!(
            admin
                .change(true, Some(&serde_json::from_value(draft(true)).unwrap()))
                .is_ok()
        );
    }
    let mut raw = observed("member");
    raw["grantable"]["manage_topics"] = json!(false);
    let limited = Observation::decode(raw, &t, "200").unwrap();
    assert!(
        limited
            .change(true, Some(&serde_json::from_value(draft(true)).unwrap()))
            .is_err()
    );
    for key in draft(false).as_object().unwrap().keys() {
        let mut missing = draft(false);
        missing.as_object_mut().unwrap().remove(key);
        assert!(serde_json::from_value::<AdminRights>(missing).is_err());
        for value in [Value::Null, json!(0), json!("false")] {
            let mut malformed = draft(false);
            malformed[key] = value;
            assert!(serde_json::from_value::<AdminRights>(malformed).is_err());
        }
    }
    for key in ["other", "anonymous", "manage_ranks", "unknown"] {
        let mut extra = draft(false);
        extra[key] = json!(false);
        assert!(serde_json::from_value::<AdminRights>(extra).is_err());
    }
}
#[tokio::test]
async fn exact_promotion_edit_and_demotion_wire_are_one_use_null_only_without_cache_events() {
    for (mode, admin) in [
        ("member-admin-good", true),
        ("member-admin-edit", true),
        ("member-admin-edit", false),
    ] {
        let (app, t) = fixture(mode).await;
        let before = cached(&app, &t).await;
        let mut events = app.subscribe();
        let mut core_events = app.core.subscribe();
        let view = preview(&app, &t).await;
        assert_eq!(view["ok"], true, "{view}");
        // JSON object order is not part of this exact-field contract; workspace
        // feature unification may enable serde_json's preserve_order feature.
        let mut keys: Vec<_> = view["value"].as_object().unwrap().keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, vec!["canDemote","canSet","context","grantable","kind","rank","rights","state","thread","title","userId","userLabel"]);
        let context = &view["value"]["context"];
        let reply = change(&app, &t, context, "200", admin).await;
        assert_eq!(reply, json!({"ok":true,"value":null}));
        refused(&change(&app, &t, context, "200", admin).await);
        let writes: Vec<_> = trace(&app)
            .into_iter()
            .filter(|v| v["method"] == "members.set_admin")
            .collect();
        assert_eq!(writes.len(), 1);
        let mut expected =
            json!({"account_id":"owner","chat_id":"group","user_id":"200","admin":admin});
        if admin {
            expected["rights"] = if mode == "member-admin-good" {
                let mut r = draft(false);
                r["other"] = json!(true);
                r
            } else {
                json!({"delete_messages":false})
            };
        }
        assert_eq!(writes[0]["params"], expected);
        assert_eq!(calls(&app, "members.preview_admin"), 1);
        assert_eq!(calls(&app, "chats.get"), 0);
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
async fn readonly_observations_and_bad_previews_issue_no_authority() {
    for mode in [
        "member-admin-blank-readonly",
        "member-admin-null-readonly",
        "member-admin-unsupported",
        "member-admin-foreign-chat",
        "member-admin-foreign-user",
        "member-admin-missing-null",
        "member-admin-extra",
        "member-admin-bad-bool",
        "member-admin-bad-kind",
        "member-admin-bad-state",
        "member-admin-missing-label",
        "member-admin-oversized",
    ] {
        let (app, t) = fixture(mode).await;
        let reply = preview(&app, &t).await;
        if mode.ends_with("readonly") || mode.ends_with("unsupported") {
            assert_eq!(reply["ok"], true, "{mode}: {reply}");
            assert!(reply["value"]["context"].is_null());
            assert!(reply["value"]["grantable"].is_null());
            assert_eq!(reply["value"]["canSet"], false);
            assert_eq!(reply["value"]["canDemote"], false);
        } else {
            refused(&reply);
        }
        assert!(app.chat_flags.state().member_admins.is_empty());
        app.shutdown().await;
    }
}
#[tokio::test]
async fn actual_api16_three_literal_boolean_caps_and_pair_preview_need_no_chat_get() {
    for mode in [
        "member-admin-old-api",
        "member-admin-no-members",
        "member-admin-no-members.admin",
        "member-admin-no-members.admin.preview",
        "member-admin-bad-members",
        "member-admin-bad-members.admin",
        "member-admin-bad-members.admin.preview",
    ] {
        let (app, t) = fixture(mode).await;
        refused(&preview(&app, &t).await);
        assert_eq!(calls(&app, "members.preview_admin"), 0);
        app.shutdown().await;
    }
    let (app, t) = fixture("member-admin-only-caps").await;
    let target = app.chat_settings_target(t.clone()).await.unwrap();
    assert_eq!(target.caps.0.len(), 3);
    assert!(matches!(Original::capture(&app.core, target), Err(Failure::Unsupported)));
    let view = preview(&app, &t).await;
    assert_eq!(view["ok"], true, "{view}");
    assert_eq!(view["value"]["canSet"], true);
    assert_eq!(
        change(&app, &t, &view["value"]["context"], "200", true).await["ok"],
        true
    );
    for reader in ["readGroupMetadata", "refreshChatFlags"] {
        refused(&call(&app, reader, json!({"thread":t})).await);
    }
    assert_eq!(calls(&app, "chats.get"), 0);
    app.shutdown().await;
}
#[tokio::test]
async fn frozen_success_is_exact_empty_object_and_possible_effect_is_permanent_unknown() {
    for mode in [
        "member-admin-null-write",
        "member-admin-bool-write",
        "member-admin-false-write",
        "member-admin-array-write",
        "member-admin-rich-write",
        "member-admin-unknown",
        "member-admin-denied",
    ] {
        let (app, t) = fixture(mode).await;
        let view = preview(&app, &t).await;
        let reply = change(&app, &t, &view["value"]["context"], "200", true).await;
        if mode.ends_with("denied") {
            refused(&reply);
        } else {
            assert_eq!(reply["error"]["outcomeUnknown"], true, "{reply}");
            assert_eq!(reply["error"]["retrySafe"], false);
        }
        refused(&change(&app, &t, &view["value"]["context"], "200", true).await);
        assert_eq!(calls(&app, "members.set_admin"), 1);
        app.shutdown().await;
    }
}
#[tokio::test]
async fn wrong_pair_topic_state_expiry_and_present_rank_cannot_dispatch() {
    let (app, t) = fixture("member-admin-good").await;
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
        .member_admins
        .get_mut(c.as_str().unwrap())
        .unwrap()
        .expires = Instant::now() - Duration::from_secs(1);
    refused(&change(&app, &t, c, "200", true).await);
    assert_eq!(calls(&app, "members.set_admin"), 0);
    app.shutdown().await;
    for mode in ["member-admin-rank-empty", "member-admin-rank-text"] {
        let (app, t) = fixture(mode).await;
        let view = preview(&app, &t).await;
        assert_eq!(view["value"]["canSet"], true);
        assert_eq!(view["value"]["canDemote"], false);
        refused(&change(&app, &t, &view["value"]["context"], "200", false).await);
        assert_eq!(calls(&app, "members.set_admin"), 0);
        assert_eq!(
            change(&app, &t, &view["value"]["context"], "200", true).await["ok"],
            true
        );
        let write = trace(&app)
            .into_iter()
            .find(|row| row["method"] == "members.set_admin")
            .unwrap();
        assert!(write["params"].get("rank").is_none());
        assert_eq!(write["params"]["rights"], json!({"delete_messages":false}));
        app.shutdown().await;
    }
}

#[tokio::test]
async fn seven_group_families_plus_invitation_choices_share_exactly_sixty_four_without_eviction() {
    let (app, t) = fixture("member-admin-good").await;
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
    let ban = call(
        &app,
        "readGroupMemberBan",
        json!({"thread":t,"userId":"200"}),
    )
    .await;
    let ban = app.chat_flags.state().member_bans[ban["value"]["context"].as_str().unwrap()].clone();
    let admin = preview(&app, &t).await;
    let admin =
        app.chat_flags.state().member_admins[admin["value"]["context"].as_str().unwrap()].clone();
    {
        let mut state = app.chat_flags.state();
        state.metadata.insert("metadata".into(), metadata);
        state.slow_mode.insert("slow".into(), slow);
        state.invite.insert("link".into(), link);
        state.permissions.insert("permissions".into(), permissions);
        state.member_choices.insert("choices".into(), choice);
        state.member_invites.insert("invitation".into(), invite);
        state.member_bans.insert("ban".into(), ban);
        state.member_admins.clear();
        for n in 0..57 {
            state
                .member_admins
                .insert(format!("admin-{n}"), admin.clone());
        }
        assert_eq!(state.group_proof_count(), LIMIT);
        assert!(state.group_token_exists("admin-0"));
    }
    let job = Job {
        original: admin.original.clone(),
        user_id: "200".into(),
        write: None,
        expires: admin.expires,
        deadline: tokio::time::Instant::now() + TTL,
    };
    let view = app
        .chat_flags
        .member_admin_review(&app.core, &job, &CancellationToken::new(), admin.observed)
        .unwrap();
    assert!(view["context"].is_null());
    assert!(view["grantable"].is_null());
    assert_eq!(view["canSet"], false);
    assert_eq!(view["canDemote"], false);
    assert_eq!(view["state"], "member");
    assert_eq!(app.chat_flags.state().group_proof_count(), LIMIT);
    app.chat_flags.close();
    assert_eq!(app.chat_flags.state().group_proof_count(), 0);
    app.shutdown().await;
}
#[tokio::test]
async fn member_invite_and_ban_setters_revoke_admin_and_admin_setter_consumes_all_siblings() {
    let (app, t) = fixture("member-admin-good").await;
    let admin = preview(&app, &t).await;
    let proof =
        app.chat_flags.state().member_admins[admin["value"]["context"].as_str().unwrap()].clone();
    let choices = call(&app, "readGroupInviteChoices", json!({"thread":t})).await;
    app.chat_flags.state().member_admins.insert("before-preview".into(), proof.clone());
    let invite = call(
        &app,
        "readGroupMemberInvite",
        json!({"thread":t,"choiceContext":choices["value"]["choiceContext"],"userId":"200"}),
    )
    .await;
    assert!(app.chat_flags.state().member_admins.is_empty());
    app.chat_flags
        .state()
        .member_admins
        .insert("sibling".into(), proof.clone());
    assert_eq!(
        call(
            &app,
            "inviteGroupMember",
            json!({"thread":t,"context":invite["value"]["context"],"userId":"200"})
        )
        .await["ok"],
        true
    );
    assert!(app.chat_flags.state().member_admins.is_empty());
    let ban = call(
        &app,
        "readGroupMemberBan",
        json!({"thread":t,"userId":"200"}),
    )
    .await;
    let ban_proof =
        app.chat_flags.state().member_bans[ban["value"]["context"].as_str().unwrap()].clone();
    app.chat_flags
        .state()
        .member_admins
        .insert("sibling".into(), proof);
    assert_eq!(
        call(
            &app,
            "setGroupMemberBan",
            json!({"thread":t,"context":ban["value"]["context"],"userId":"200","banned":true})
        )
        .await["ok"],
        true
    );
    assert!(app.chat_flags.state().member_admins.is_empty());
    let admin = preview(&app, &t).await;
    app.chat_flags
        .state()
        .member_bans
        .insert("sibling".into(), ban_proof);
    assert_eq!(
        change(&app, &t, &admin["value"]["context"], "200", true).await["ok"],
        true
    );
    assert_eq!(app.chat_flags.state().group_proof_count(), 0);
    app.shutdown().await;
}

#[tokio::test]
async fn pair_only_admin_proofs_still_refuse_revocation_and_original_replacement() {
    for replacement in ["storage", "run", "caps", "row"] {
        let (app, t) = fixture("member-admin-only-caps").await;
        let view = preview(&app, &t).await;
        assert_eq!(view["ok"], true, "{view}");
        let context = view["value"]["context"].as_str().unwrap();
        let proof = app.chat_flags.state().member_admins[context].clone();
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
            .member_admins
            .insert(context.into(), proof);
        refused(&change(&app, &t, &json!(context), "200", true).await);
        assert_eq!(calls(&app, "members.set_admin"), 0, "{replacement}");
        assert_eq!(calls(&app, "chats.get"), 0);
        app.shutdown().await;
    }
}
