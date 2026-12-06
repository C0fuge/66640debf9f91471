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
    std::fs::write(plugin.join("plugin.json"),json!({"id":"group_fixture","name":"Synthetic group metadata","version":"0.0.0","api_version":"1.4.0","entry":["python3","-B","-s",script,mode],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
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
async fn choices(app: &App, thread: &Thread) -> Value {
    call(app, "readGroupInviteChoices", json!({"thread":thread})).await
}
async fn preview(app: &App, thread: &Thread, context: &Value, id: &str) -> Value {
    call(
        app,
        "readGroupMemberInvite",
        json!({"thread":thread,"choiceContext":context,"userId":id}),
    )
    .await
}
async fn invite(app: &App, thread: &Thread, context: &Value, id: &str) -> Value {
    call(
        app,
        "inviteGroupMember",
        json!({"thread":thread,"context":context,"userId":id}),
    )
    .await
}
async fn review(app: &App, thread: &Thread) -> Value {
    let list = choices(app, thread).await;
    assert_eq!(list["ok"], true, "{list}");
    preview(app, thread, &list["value"]["choiceContext"], "200").await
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
fn exact_required_app_wire_and_native_result_decoders() {
    let thread = json!({"accountId":"a","chatId":"g","topicId":null});
    for (method, params) in [
        ("readGroupInviteChoices", json!({"thread":thread})),
        (
            "readGroupMemberInvite",
            json!({"thread":thread,"choiceContext":"c","userId":"200"}),
        ),
        (
            "inviteGroupMember",
            json!({"thread":thread,"context":"c","userId":"200"}),
        ),
    ] {
        assert!(
            serde_json::from_value::<Request>(json!({"method":method,"params":params})).is_ok()
        );
        for field in params.as_object().unwrap().keys() {
            let mut raw = params.clone();
            raw.as_object_mut().unwrap().remove(field);
            assert!(
                serde_json::from_value::<Request>(json!({"method":method,"params":raw})).is_err()
            );
        }
        let mut extra = params;
        extra["dryRun"] = json!(true);
        assert!(
            serde_json::from_value::<Request>(json!({"method":method,"params":extra})).is_err()
        );
    }
    assert_eq!(
        added(json!({"failed":[]}), "200").unwrap(),
        json!({"added":true})
    );
    assert_eq!(
        added(json!({"failed":["200"]}), "200").unwrap(),
        json!({"added":false})
    );
    for raw in [
        Value::Null,
        json!(true),
        json!({}),
        json!({"failed":null}),
        json!({"failed":[200]}),
        json!({"failed":["999"]}),
        json!({"failed":["200","200"]}),
        json!({"failed":[],"extra":null}),
    ] {
        assert!(matches!(added(raw, "200"), Err(Failure::OutcomeUnknown)));
    }
    for id in [
        "0",
        "-1",
        "+1",
        "01",
        " 1",
        "1 ",
        "local:1",
        "9223372036854775808",
    ] {
        assert!(!positive_id(id));
    }
}
#[test]
fn choices_require_literal_flags_and_safe_concrete_names_without_private_projection() {
    let good = json!({"id":"200","display_name":"Chosen","username":"chosen","is_contact":true,"is_bot":false,"is_deleted":false,"phone":"private","bio":"private","ext":{"secret":true}});
    let mut rows = vec![good.clone()];
    for (key, value) in [
        ("is_contact", Value::Null),
        ("is_bot", Value::Null),
        ("is_deleted", Value::Null),
        ("is_bot", json!(true)),
        ("is_deleted", json!(true)),
        ("is_contact", json!(false)),
        ("display_name", json!("200")),
        ("display_name", json!("\nBad")),
        ("display_name", json!("  ")),
    ] {
        let mut row = good.clone();
        row[key] = value;
        assert!(
            candidates(json!({"contacts":[row]}), "100")
                .unwrap()
                .is_empty()
        );
    }
    for key in ["is_contact", "is_bot", "is_deleted"] {
        let mut row = good.clone();
        row.as_object_mut().unwrap().remove(key);
        assert!(
            candidates(json!({"contacts":[row]}), "100")
                .unwrap()
                .is_empty()
        );
    }
    for id in [
        json!("local:3"),
        json!("003"),
        json!("-3"),
        json!(3),
        Value::Null,
    ] {
        let mut row = good.clone();
        row["id"] = id;
        assert!(candidates(json!({"contacts":[row.clone()]}), "100").is_err());
        assert!(candidates(json!({"contacts":[good.clone(), row]}), "100").is_err());
    }
    for key in ["display_name", "first_name", "last_name", "username"] {
        let mut row = good.clone();
        row["id"] = json!("203");
        row[key] = json!("x".repeat(32 * 1024 + 1));
        assert!(candidates(json!({"contacts":[good.clone(), row]}), "100").is_err());
    }
    let projected =
        serde_json::to_value(candidates(json!({"contacts":rows}), "100").unwrap()).unwrap();
    assert_eq!(
        projected,
        json!([{"userId":"200","label":"Chosen","username":"chosen"}])
    );
    assert!(
        candidates(json!({"contacts":[good.clone()]}), "200")
            .unwrap()
            .is_empty()
    );
    rows = vec![good.clone(), good.clone()];
    assert!(candidates(json!({"contacts":rows}), "100").is_err());
    assert!(
        candidates(
            json!({"contacts":[good.clone()],"next_cursor":"more"}),
            "100"
        )
        .is_err()
    );
    assert!(candidates(json!({"contacts":vec![good;257]}), "100").is_err());
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn original_choice_exact_pair_single_mutation_and_no_db_cache_or_event_updates() {
    for mode in ["member-good", "member-refused"] {
        let (app, thread) = fixture(mode).await;
        let before = cached(&app, &thread).await;
        let mut events = app.subscribe();
        let list = choices(&app, &thread).await;
        assert_eq!(list["ok"], true);
        let value = &list["value"];
        assert_eq!(value.as_object().unwrap().len(), 3);
        assert_eq!(
            value["items"],
            json!([{"userId":"200","label":"Contact choice","username":"choice_user"},{"userId":"201","label":"Second Person","username":null}])
        );
        assert_eq!(calls(&app, "members.invite"), 0);
        assert_eq!(calls(&app, "members.preview_invite"), 0);
        for id in ["999", "100"] {
            refused(&preview(&app, &thread, &value["choiceContext"], id).await);
        }
        assert_eq!(calls(&app, "members.preview_invite"), 0);
        let other = Thread {
            chat_id: "other".into(),
            ..thread.clone()
        };
        refused(&preview(&app, &other, &value["choiceContext"], "200").await);
        let checked = preview(&app, &thread, &value["choiceContext"], "200").await;
        assert_eq!(checked["ok"], true, "{checked}");
        let view = &checked["value"];
        assert_eq!(view.as_object().unwrap().len(), 8);
        assert_eq!(view["userLabel"], "Fresh selected person");
        assert_eq!(view["title"], "Fresh group");
        assert_eq!(view["canInvite"], true);
        refused(&preview(&app, &thread, &value["choiceContext"], "201").await);
        refused(&invite(&app, &thread, &view["context"], "201").await);
        assert_eq!(calls(&app, "members.invite"), 0);
        assert_eq!(
            invite(&app, &thread, &view["context"], "200").await,
            json!({"ok":true,"value":{"added":mode=="member-good"}})
        );
        refused(&invite(&app, &thread, &view["context"], "200").await);
        assert_eq!(calls(&app, "members.invite"), 1);
        assert_eq!(
            trace(&app)
                .into_iter()
                .find(|row| row["method"] == "members.invite")
                .unwrap()["params"],
            json!({"account_id":"owner","chat_id":"group","user_ids":["200"]})
        );
        assert_eq!(cached(&app, &thread).await, before);
        // One choices read, five preview attempts and three invitations are nine App admissions.
        admission_notices::only_pinned_admissions(&mut events, "owner", 9);
        assert!(app.chat_flags.state().member_choices.is_empty());
        assert!(app.chat_flags.state().member_invites.is_empty());
        app.shutdown().await;
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn old_missing_malformed_seams_and_incomplete_contacts_never_call_preview_or_invite() {
    for mode in [
        "member-old-api",
        "member-no-preview-cap",
        "member-bad-preview-cap",
        "member-no-members-cap",
        "member-no-invite-cap",
        "member-no-contacts-cap",
        "member-cursor",
        "member-duplicate",
        "member-oversized-contacts",
        "member-local-contacts",
        "member-oversized-name",
    ] {
        let (app, thread) = fixture(mode).await;
        refused(&choices(&app, &thread).await);
        assert_eq!(calls(&app, "members.preview_invite"), 0);
        assert_eq!(calls(&app, "members.invite"), 0);
        assert!(app.chat_flags.state().member_choices.is_empty());
        app.shutdown().await;
    }
    for mode in [
        "member-foreign-preview",
        "member-missing-preview",
        "member-extra-preview",
        "member-string-bool-preview",
        "member-no-label-preview",
        "member-wrong-kind-preview",
    ] {
        let (app, thread) = fixture(mode).await;
        refused(&review(&app, &thread).await);
        assert_eq!(calls(&app, "members.preview_invite"), 1);
        assert_eq!(calls(&app, "members.invite"), 0);
        assert!(app.chat_flags.state().member_choices.is_empty());
        assert!(app.chat_flags.state().member_invites.is_empty());
        app.shutdown().await;
    }
    for mode in [
        "member-already",
        "member-unavailable",
        "member-null-readonly",
    ] {
        let (app, thread) = fixture(mode).await;
        let view = review(&app, &thread).await;
        assert_eq!(view["ok"], true);
        assert_eq!(view["value"]["canInvite"], false);
        assert!(view["value"]["context"].is_null());
        assert!(app.chat_flags.state().member_invites.is_empty());
        assert_eq!(calls(&app, "members.invite"), 0);
        app.shutdown().await;
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn malformed_possible_dispatch_is_unknown_nonreplayable_without_optimism() {
    for mode in [
        "member-missing-result",
        "member-extra-result",
        "member-null-result",
        "member-foreign-result",
        "member-multiple-result",
    ] {
        let (app, thread) = fixture(mode).await;
        let before = cached(&app, &thread).await;
        let view = review(&app, &thread).await;
        let result = invite(&app, &thread, &view["value"]["context"], "200").await;
        assert_eq!(result["error"]["outcomeUnknown"], true, "{mode}: {result}");
        assert_eq!(result["error"]["retrySafe"], false);
        refused(&invite(&app, &thread, &view["value"]["context"], "200").await);
        assert_eq!(calls(&app, "members.invite"), 1);
        assert_eq!(cached(&app, &thread).await, before);
        app.shutdown().await;
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn all_shared_readers_revoke_choices_and_pairs_before_failed_replacement() {
    let (app, thread) = fixture("member-good").await;
    for method in [
        "refreshChatFlags",
        "readGroupMetadata",
        "readGroupSlowMode",
        "readGroupInviteLink",
        "readGroupPermissions",
        "readGroupInviteChoices",
    ] {
        let list = choices(&app, &thread).await;
        let replacement = call(&app, method, json!({"thread":thread})).await;
        assert_eq!(replacement["ok"], true);
        refused(&preview(&app, &thread, &list["value"]["choiceContext"], "200").await);
        let view = review(&app, &thread).await;
        assert_eq!(
            call(&app, method, json!({"thread":thread})).await["ok"],
            true
        );
        refused(&invite(&app, &thread, &view["value"]["context"], "200").await);
    }
    let view = review(&app, &thread).await;
    let missing = Thread {
        chat_id: "missing".into(),
        ..thread.clone()
    };
    refused(&choices(&app, &missing).await);
    refused(&invite(&app, &thread, &view["value"]["context"], "200").await);
    assert_eq!(calls(&app, "members.invite"), 0);
    app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn original_row_self_hash_expiry_scope_and_read_start_deadlines() {
    let (app, thread) = fixture("member-good").await;
    for invalid in [
        Thread {
            topic_id: Some("2".into()),
            ..thread.clone()
        },
        Thread {
            chat_id: "local:1".into(),
            ..thread.clone()
        },
        Thread {
            chat_id: "dm".into(),
            ..thread.clone()
        },
        Thread {
            chat_id: "channel".into(),
            ..thread.clone()
        },
    ] {
        refused(&choices(&app, &invalid).await);
    }
    assert_eq!(calls(&app, "contacts.list"), 0);
    let list = choices(&app, &thread).await;
    let choice = list["value"]["choiceContext"].as_str().unwrap();
    app.chat_flags
        .state()
        .member_choices
        .get_mut(choice)
        .unwrap()
        .expires = Instant::now() - Duration::from_secs(1);
    refused(&preview(&app, &thread, &json!(choice), "200").await);
    let view = review(&app, &thread).await;
    let context = view["value"]["context"].as_str().unwrap();
    app.chat_flags
        .state()
        .member_invites
        .get_mut(context)
        .unwrap()
        .expires = Instant::now() - Duration::from_secs(1);
    refused(&invite(&app, &thread, &json!(context), "200").await);
    let view = review(&app, &thread).await;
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
    refused(&invite(&app, &thread, &view["value"]["context"], "200").await);
    for pair in [false, true] {
        let list = choices(&app, &thread).await;
        control(&app, "hold").await;
        let admitted = Instant::now();
        let owner = app.clone();
        let original = thread.clone();
        let context = list["value"]["choiceContext"].clone();
        let previous = calls(
            &app,
            if pair {
                "members.preview_invite"
            } else {
                "contacts.list"
            },
        );
        let caller = tokio::spawn(async move {
            if pair {
                preview(&owner, &original, &context, "200").await
            } else {
                choices(&owner, &original).await
            }
        });
        wait(|| {
            calls(
                &app,
                if pair {
                    "members.preview_invite"
                } else {
                    "contacts.list"
                },
            ) > previous
        })
        .await;
        let before_release = Instant::now();
        control(&app, "release").await;
        let view = wait_step(caller).await.unwrap();
        let expires = {
            let state = app.chat_flags.state();
            if pair {
                state.member_invites[view["value"]["context"].as_str().unwrap()].expires
            } else {
                state.member_choices[view["value"]["choiceContext"].as_str().unwrap()].expires
            }
        };
        assert!(expires >= admitted + TTL && expires <= before_release + TTL);
    }
    let view = review(&app, &thread).await;
    control(&app, "new-self-hash").await;
    wait(|| {
        app.core
            .host()
            .account("group_fixture", "owner")
            .unwrap()
            .me
            .unwrap()
            .ext
            .unwrap()["telegram"]["access_hash"]
            == "202"
    })
    .await;
    refused(&invite(&app, &thread, &view["value"]["context"], "200").await);
    assert_eq!(calls(&app, "members.invite"), 0);
    app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn combined_five_family_capacity_counts_choices_and_pairs_without_live_eviction() {
    let (app, thread) = fixture("member-good").await;
    let meta = call(&app, "readGroupMetadata", json!({"thread":thread})).await;
    let metadata =
        app.chat_flags.state().metadata[meta["value"]["context"].as_str().unwrap()].clone();
    let slow = call(&app, "readGroupSlowMode", json!({"thread":thread})).await;
    let slow = app.chat_flags.state().slow_mode[slow["value"]["context"].as_str().unwrap()].clone();
    let link = call(&app, "readGroupInviteLink", json!({"thread":thread})).await;
    let link = app.chat_flags.state().invite[link["value"]["context"].as_str().unwrap()].clone();
    let permissions = call(&app, "readGroupPermissions", json!({"thread":thread})).await;
    let permissions = app.chat_flags.state().permissions
        [permissions["value"]["context"].as_str().unwrap()]
    .clone();
    let list = choices(&app, &thread).await;
    let choice = app.chat_flags.state().member_choices
        [list["value"]["choiceContext"].as_str().unwrap()]
    .clone();
    let view = preview(&app, &thread, &list["value"]["choiceContext"], "200").await;
    let proof =
        app.chat_flags.state().member_invites[view["value"]["context"].as_str().unwrap()].clone();
    {
        let mut state = app.chat_flags.state();
        state.metadata.insert("metadata".into(), metadata);
        state.slow_mode.insert("slow".into(), slow);
        state.invite.insert("link".into(), link);
        state.permissions.insert("permissions".into(), permissions);
        state.member_choices.insert("choice".into(), choice.clone());
        for index in 0..58 {
            state
                .member_invites
                .insert(format!("pair-{index}"), proof.clone());
        }
        assert_eq!(state.group_proof_count(), LIMIT);
    }
    let job = Job {
        original: proof.original.clone(),
        selected: Some(proof.selected.clone()),
        operation: Operation::Choices,
        expires: proof.expires,
        deadline: tokio::time::Instant::now() + TTL,
    };
    let cancel = CancellationToken::new();
    let saturated = app
        .chat_flags
        .member_review(
            &app.core,
            &job,
            &cancel,
            Some((*choice.items).clone()),
            None,
        )
        .unwrap();
    assert!(saturated["choiceContext"].is_null());
    let saturated = app
        .chat_flags
        .member_review(&app.core, &job, &cancel, None, Some(proof.observed))
        .unwrap();
    assert!(saturated["context"].is_null());
    assert_eq!(saturated["canInvite"], false);
    assert_eq!(app.chat_flags.state().group_proof_count(), LIMIT);
    assert!(app.chat_flags.state().member_choices.contains_key("choice"));
    app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn caller_loss_retains_actual_slot_lane_thread_and_original_row_until_settlement() {
    let (app, thread) = fixture("member-good").await;
    let view = review(&app, &thread).await;
    control(&app, "hold").await;
    let owner = app.clone();
    let original = thread.clone();
    let context = view["value"]["context"].clone();
    let caller = tokio::spawn(async move { invite(&owner, &original, &context, "200").await });
    wait(|| calls(&app, "members.invite") == 1).await;
    caller.abort();
    let _ = caller.await;
    wait(|| trace(&app).iter().any(|row| row.get("cancel").is_some())).await;
    assert_eq!(app.chat_flags.slots.available_permits(), 3);
    assert!(app.action_lock(&thread).await.is_err());
    let other = Thread {
        chat_id: "other".into(),
        ..thread.clone()
    };
    refused(&choices(&app, &other).await);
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
    assert_eq!(calls(&app, "members.invite"), 1);
    assert!(app.chat_flags.state().member_invites.is_empty());
    app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn shutdown_drains_real_invitation_after_losing_both_callers() {
    let (app, thread) = fixture("member-hold-shutdown").await;
    let view = review(&app, &thread).await;
    control(&app, "hold").await;
    let owner = app.clone();
    let original = thread.clone();
    let context = view["value"]["context"].clone();
    let caller = tokio::spawn(async move { invite(&owner, &original, &context, "200").await });
    wait(|| calls(&app, "members.invite") == 1).await;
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
            .filter(|row| row["settledMethod"] == "members.invite")
            .count(),
        1
    );
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn four_actual_jobs_across_accounts_remain_held_after_caller_cancellation() {
    let (app, thread) = fixture("member-good").await;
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
        let view = review(&app, thread).await;
        assert_eq!(view["ok"], true, "{view}");
        reviews.push(view["value"]["context"].clone());
    }
    control(&app, "hold").await;
    let mut callers = Vec::new();
    for (thread, context) in threads.iter().cloned().zip(reviews) {
        let owner = app.clone();
        callers.push(tokio::spawn(async move {
            invite(&owner, &thread, &context, "200").await
        }));
    }
    wait(|| calls(&app, "members.invite") == 4).await;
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
    refused(&choices(&app, &fifth).await);
    assert_eq!(calls(&app, "contacts.list"), 4);
    control(&app, "release").await;
    wait(|| app.chat_flags.slots.available_permits() == 4).await;
    assert_eq!(calls(&app, "members.invite"), 4);
    for thread in &threads {
        assert!(app.action_lock(thread).await.is_ok());
    }
    app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn row_replacement_after_dispatch_is_unknown_and_shared_writers_revoke_fifth_family() {
    let (app, thread) = fixture("member-good").await;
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
        let view = review(&app, &thread).await;
        let proof = app.chat_flags.state().member_invites
            [view["value"]["context"].as_str().unwrap()]
        .clone();
        let authority = call(&app, reader, json!({"thread":thread})).await;
        assert_eq!(authority["ok"], true);
        app.chat_flags
            .state()
            .member_invites
            .insert("sibling-pair".into(), proof);
        let mut params = patch;
        params["thread"] = json!(thread);
        params["context"] = authority["value"]["context"].clone();
        assert_eq!(call(&app, writer, params).await["ok"], true);
        assert!(app.chat_flags.state().member_invites.is_empty());
    }
    let list = choices(&app, &thread).await;
    let choice = app.chat_flags.state().member_choices
        [list["value"]["choiceContext"].as_str().unwrap()]
    .clone();
    let flags = call(&app, "refreshChatFlags", json!({"thread":thread})).await;
    app.chat_flags
        .state()
        .member_choices
        .insert("sibling-choice".into(), choice);
    assert_eq!(call(&app,"setChatFlag",json!({"thread":thread,"sessionId":flags["value"]["sessionId"],"contextToken":flags["value"]["contextToken"],"flag":"pinned","value":true})).await["ok"],true);
    assert!(app.chat_flags.state().member_choices.is_empty());
    let view = review(&app, &thread).await;
    control(&app, "hold").await;
    let owner = app.clone();
    let original = thread.clone();
    let context = view["value"]["context"].clone();
    let caller = tokio::spawn(async move { invite(&owner, &original, &context, "200").await });
    wait(|| calls(&app, "members.invite") == 1).await;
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
    assert_eq!(calls(&app, "members.invite"), 1);
    app.shutdown().await;
}
