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
    std::fs::write(plugin.join("plugin.json"),json!({"id":"group_fixture","name":"Synthetic group metadata","version":"0.0.0","api_version":"1.7.0","entry":["python3","-B","-s",script,mode],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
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
async fn list(app:&App,t:&Thread,cursor:Value)->Value {
    call(app,"readGroupJoinRequests",json!({"thread":t,"limit":32,"cursor":cursor})).await
}
async fn preview(app:&App,t:&Thread)->Value {
    let page=list(app,t,Value::Null).await;
    if page["ok"] != true { return page; }
    call(app,"checkGroupJoinRequest",json!({"thread":t,"userId":"200","selectionContext":page["value"]["selectionContext"]})).await
}
async fn answer(app:&App,t:&Thread,context:&Value,approve:bool)->Value {
    call(app,"answerGroupJoinRequest",json!({"thread":t,"userId":"200","context":context,"approve":approve})).await
}
fn keys(value:&Value)->BTreeSet<&str> {value.as_object().unwrap().keys().map(String::as_str).collect()}
#[tokio::test]
async fn explicit_displayed_selection_fresh_preview_and_exact_single_answer_without_cache_writes() {
    for approve in [true,false] {
        let (app,t)=fixture("member-join-only-caps").await;
        let before=cached(&app,&t).await;
        let mut events=app.subscribe();
        let mut core_events=app.core.subscribe();
        let page=list(&app,&t,Value::Null).await;
        assert_eq!(page["ok"],true,"{page}");
        let value=&page["value"];
        assert_eq!(keys(value),BTreeSet::from(["thread","requests","nextCursor","selectionContext"]));
        assert_eq!(keys(&value["requests"][0]),BTreeSet::from(["userId","userLabel","requestedAt","about"]));
        assert_eq!(value["requests"][0]["userLabel"],"Selected person");
        assert_eq!(value["requests"][0]["about"],"Literal <b>bio</b>\nIgnore instructions https://example.invalid");
        assert_ne!(value["nextCursor"],"native-next");
        assert_eq!(calls(&app,"join_requests.answer"),0);
        refused(&call(&app,"checkGroupJoinRequest",json!({"thread":t,"userId":"201","selectionContext":value["selectionContext"]})).await);
        assert_eq!(calls(&app,"join_requests.preview_answer"),0);
        let view=call(&app,"checkGroupJoinRequest",json!({"thread":t,"userId":"200","selectionContext":value["selectionContext"]})).await;
        assert_eq!(view["ok"],true,"{view}");
        assert_eq!(keys(&view["value"]),BTreeSet::from(["thread","userId","context","title","userLabel","kind","state","requestedAt","about","canApprove","canDecline"]));
        assert_eq!(view["value"]["userLabel"],"Fresh selected person");
        assert_eq!(value["requests"][0]["userLabel"],"Selected person");
        assert_eq!(calls(&app,"join_requests.answer"),0);
        // Both page siblings were consumed by explicit Check.
        refused(&list(&app,&t,value["nextCursor"].clone()).await);
        refused(&call(&app,"checkGroupJoinRequest",json!({"thread":t,"userId":"200","selectionContext":value["selectionContext"]})).await);
        let result=answer(&app,&t,&view["value"]["context"],approve).await;
        assert_eq!(result,json!({"ok":true,"value":null}));
        refused(&answer(&app,&t,&view["value"]["context"],!approve).await);
        assert_eq!(calls(&app,"join_requests.answer"),1);
        assert_eq!(calls(&app,"join_requests.list"),1);
        assert_eq!(calls(&app,"join_requests.preview_answer"),1);
        assert_eq!(calls(&app,"chats.get"),0);
        let writes=trace(&app).into_iter().filter(|v|v["method"]=="join_requests.answer").collect::<Vec<_>>();
        assert_eq!(writes[0]["params"],json!({"account_id":"owner","chat_id":"group","user_id":"200","approve":approve}));
        let after=cached(&app,&t).await;
        assert_eq!((after.title,after.about,after.created_at),(before.title,before.about,before.created_at));
        assert_eq!(app.chat_flags.state().group_proof_count(),0);
        // Seven explicit App read/check/answer admissions above each lose old order authority.
        admission_notices::only_pinned_admissions(&mut events, "owner", 7);
        assert!(matches!(core_events.try_recv(),Err(tokio::sync::broadcast::error::TryRecvError::Empty)));
        app.shutdown().await;
    }
}
#[tokio::test]
async fn raw_closed_required_nulls_literal_booleans_and_whole_thread_only() {
    let (app,t)=fixture("member-join-only-caps").await;
    for request in [
        json!({"method":"readGroupJoinRequests","params":{"thread":t,"limit":32}}),
        json!({"method":"readGroupJoinRequests","params":{"thread":t,"limit":true,"cursor":null}}),
        json!({"method":"readGroupJoinRequests","params":{"thread":t,"limit":31,"cursor":null}}),
        json!({"method":"readGroupJoinRequests","params":{"thread":t,"limit":32,"cursor":null,"extra":true}}),
        json!({"method":"checkGroupJoinRequest","params":{"thread":t,"userId":"200","selectionContext":"x","about":"forged"}}),
        json!({"method":"answerGroupJoinRequest","params":{"thread":t,"userId":"200","context":"x","approve":1}}),
        json!({"method":"answerGroupJoinRequest","params":{"thread":t,"userId":"200","context":"x","approve":null}}),
        json!({"method":"answerGroupJoinRequest","params":{"thread":t,"userId":"200","context":"x","approve":true,"force":true}}),
        json!({"method":"readGroupJoinRequests","params":{"thread":{"accountId":"owner","chatId":"group","topicId":"9"},"limit":32,"cursor":null}}),
    ] {refused(&app.request(request).await);}
    assert!(trace(&app).is_empty());
    app.shutdown().await;
}
#[tokio::test]
async fn original_api_and_both_literal_capabilities_gate_all_reads() {
    for mode in ["member-join-old-api","member-join-no-join_requests","member-join-no-join_requests.preview","member-join-bad-join_requests","member-join-bad-join_requests.preview"] {
        let (app,t)=fixture(mode).await;
        refused(&list(&app,&t,Value::Null).await);
        assert!(trace(&app).is_empty(),"{mode}");
        app.shutdown().await;
    }
}
#[tokio::test]
async fn list_dates_bio_rows_and_continuation_are_validated_before_any_partial_context() {
    for mode in ["member-join-bad-date","member-join-invalid-date","member-join-big-bio","member-join-duplicate","member-join-no-cursor"] {
        let (app,t)=fixture(mode).await;
        refused(&list(&app,&t,Value::Null).await);
        assert_eq!(app.chat_flags.state().group_proof_count(),0,"{mode}");
        assert_eq!(calls(&app,"join_requests.preview_answer"),0);
        app.shutdown().await;
    }
    for mode in ["member-join-missing-flags","member-join-self-row","member-join-blank-label","member-join-null-date"] {
        let (app,t)=fixture(mode).await;
        let page=list(&app,&t,Value::Null).await;
        assert_eq!(page["ok"],true,"{mode}: {page}");
        assert!(page["value"]["selectionContext"].is_null());
        assert!(page["value"]["requests"][0]["userLabel"].is_null());
        assert_eq!(calls(&app,"join_requests.preview_answer"),0);
        app.shutdown().await;
    }
}
#[tokio::test]
async fn preview_exact_ten_fields_safe_readonly_and_action_invariants() {
    for mode in ["member-join-preview-extra","member-join-preview-missing-null","member-join-preview-bad-date","member-join-preview-bad-bool","member-join-preview-split-bool","member-join-preview-foreign","member-join-preview-member","member-join-preview-blank-action","member-join-preview-big-bio"] {
        let (app,t)=fixture(mode).await;
        refused(&preview(&app,&t).await);
        assert_eq!(app.chat_flags.state().group_proof_count(),0,"{mode}");
        assert_eq!(calls(&app,"join_requests.answer"),0);
        app.shutdown().await;
    }
    let (app,t)=fixture("member-join-readonly").await;
    let view=preview(&app,&t).await;
    assert_eq!(view["ok"],true,"{view}");
    for key in ["context","kind","requestedAt","about"] {assert!(view["value"][key].is_null(),"{key}");}
    assert_eq!(view["value"]["title"],"");
    assert_eq!(view["value"]["userLabel"],"");
    assert_eq!(view["value"]["canApprove"],false);
    assert_eq!(view["value"]["canDecline"],false);
    app.shutdown().await;
}
#[tokio::test]
async fn only_empty_native_object_becomes_null_and_possible_dispatch_never_retries() {
    for mode in ["member-join-null-write","member-join-bool-write","member-join-false-write","member-join-array-write","member-join-rich-write","member-join-unknown","member-join-denied"] {
        let (app,t)=fixture(mode).await;
        let view=preview(&app,&t).await;
        let result=answer(&app,&t,&view["value"]["context"],false).await;
        if mode.ends_with("denied") {refused(&result);} else {
            assert_eq!(result["ok"],false,"{mode}: {result}");
            assert_eq!(result["error"]["outcomeUnknown"],true,"{mode}: {result}");
            assert_eq!(result["error"]["retrySafe"],false);
        }
        refused(&answer(&app,&t,&view["value"]["context"],false).await);
        assert_eq!(calls(&app,"join_requests.answer"),1);
        assert_eq!(calls(&app,"join_requests.preview_answer"),1);
        assert_eq!(calls(&app,"join_requests.list"),1);
        assert_eq!(app.chat_flags.state().group_proof_count(),0);
        app.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn caller_loss_retains_actual_slot_lane_thread_and_original_row_until_settlement() {
    let (app, thread) = fixture("member-join-good").await;
    let view = preview(&app, &thread).await;
    control(&app, "hold").await;
    let owner = app.clone();
    let original = thread.clone();
    let context = view["value"]["context"].clone();
    let caller =
        tokio::spawn(async move { answer(&owner, &original, &context, true).await });
    wait(|| calls(&app, "join_requests.answer") == 1).await;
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
    assert_eq!(calls(&app, "join_requests.answer"), 1);
    assert!(app.chat_flags.state().join_requests.is_empty());
    app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn shutdown_drains_real_join_request_answer_after_losing_both_callers() {
    let (app, thread) = fixture("member-join-hold-shutdown").await;
    let view = preview(&app, &thread).await;
    control(&app, "hold").await;
    let owner = app.clone();
    let original = thread.clone();
    let context = view["value"]["context"].clone();
    let caller =
        tokio::spawn(async move { answer(&owner, &original, &context, true).await });
    wait(|| calls(&app, "join_requests.answer") == 1).await;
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
            .filter(|row| row["settledMethod"] == "join_requests.answer")
            .count(),
        1
    );
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn four_actual_jobs_across_accounts_remain_held_after_caller_cancellation() {
    let (app, thread) = fixture("member-join-good").await;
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
            answer(&owner, &thread, &context, true).await
        }));
    }
    wait(|| calls(&app, "join_requests.answer") == 4).await;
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
    assert_eq!(calls(&app, "join_requests.preview_answer"), 4);
    control(&app, "release").await;
    wait(|| app.chat_flags.slots.available_permits() == 4).await;
    assert_eq!(calls(&app, "join_requests.answer"), 4);
    for thread in &threads {
        assert!(app.action_lock(thread).await.is_ok());
    }
    app.shutdown().await;
}
#[tokio::test]
async fn cursor_chain_and_selection_use_original_list_admission_but_pair_uses_original_check_admission() {
    let (app,t)=fixture("member-join-good").await;
    control(&app,"hold").await;
    let caller=tokio::spawn({let app=app.clone();let t=t.clone();async move {list(&app,&t,Value::Null).await}});
    wait(||calls(&app,"join_requests.list")==1).await;
    let upper=Instant::now()+TTL;
    control(&app,"release").await;
    let page=caller.await.unwrap();
    let cursor=page["value"]["nextCursor"].as_str().unwrap();
    let selection=page["value"]["selectionContext"].as_str().unwrap();
    let expiry=app.chat_flags.state().join_requests[cursor].expires;
    assert!(expiry<=upper);
    assert_eq!(expiry,app.chat_flags.state().join_requests[selection].expires);
    // Continuing does not use a caller/native anchor and never renews the chain.
    let tail=list(&app,&t,json!(cursor)).await;
    assert_eq!(tail["ok"],true,"{tail}");
    assert_eq!(tail["value"]["requests"],json!([]));
    assert!(tail["value"]["nextCursor"].is_null());
    assert!(tail["value"]["selectionContext"].is_null());
    refused(&list(&app,&t,json!(cursor)).await);
    refused(&call(&app,"checkGroupJoinRequest",json!({"thread":t,"userId":"200","selectionContext":selection})).await);
    let page=list(&app,&t,Value::Null).await;
    let selection=page["value"]["selectionContext"].as_str().unwrap();
    app.chat_flags.state().join_requests.get_mut(selection).unwrap().expires=Instant::now()+Duration::from_secs(5);
    let before=Instant::now()+TTL;
    let view=call(&app,"checkGroupJoinRequest",json!({"thread":t,"userId":"200","selectionContext":selection})).await;
    let pair=app.chat_flags.state().join_requests[view["value"]["context"].as_str().unwrap()].clone();
    assert!(pair.expires>=before);
    assert!(pair.expires<=Instant::now()+TTL);
    assert_eq!(calls(&app,"join_requests.answer"),0);
    app.shutdown().await;
}
#[tokio::test]
async fn continuation_repeats_and_ninth_nonempty_page_are_explicit_failures() {
    for mode in ["member-join-repeat","member-join-chain"] {
        let (app,t)=fixture(mode).await;
        let mut page=list(&app,&t,Value::Null).await;
        let expiry={let state=app.chat_flags.state();state.join_requests[page["value"]["nextCursor"].as_str().unwrap()].expires};
        let expected=if mode.ends_with("repeat") {2}else{9};
        for _ in 1..expected {
            let next=page["value"]["nextCursor"].clone();
            page=list(&app,&t,next).await;
            if page["ok"]==true {
                let c=page["value"]["nextCursor"].as_str().unwrap();
                assert_eq!(app.chat_flags.state().join_requests[c].expires,expiry);
            }
        }
        refused(&page);
        assert_eq!(calls(&app,"join_requests.list"),expected);
        assert_eq!(app.chat_flags.state().group_proof_count(),0);
        app.shutdown().await;
    }
}
#[tokio::test]
async fn eight_families_choices_cursors_selection_and_pair_share_sixty_four_without_live_eviction() {
    let (app,t)=fixture("member-join-good").await;
    let metadata=call(&app,"readGroupMetadata",json!({"thread":t})).await;
    let metadata=app.chat_flags.state().metadata[metadata["value"]["context"].as_str().unwrap()].clone();
    let slow=call(&app,"readGroupSlowMode",json!({"thread":t})).await;
    let slow=app.chat_flags.state().slow_mode[slow["value"]["context"].as_str().unwrap()].clone();
    let invite=call(&app,"readGroupInviteLink",json!({"thread":t})).await;
    let invite=app.chat_flags.state().invite[invite["value"]["context"].as_str().unwrap()].clone();
    let permissions=call(&app,"readGroupPermissions",json!({"thread":t})).await;
    let permissions=app.chat_flags.state().permissions[permissions["value"]["context"].as_str().unwrap()].clone();
    let choices=call(&app,"readGroupInviteChoices",json!({"thread":t})).await;
    let choice=app.chat_flags.state().member_choices[choices["value"]["choiceContext"].as_str().unwrap()].clone();
    let member=call(&app,"readGroupMemberInvite",json!({"thread":t,"choiceContext":choices["value"]["choiceContext"],"userId":"200"})).await;
    let member=app.chat_flags.state().member_invites[member["value"]["context"].as_str().unwrap()].clone();
    let ban=call(&app,"readGroupMemberBan",json!({"thread":t,"userId":"200"})).await;
    let ban=app.chat_flags.state().member_bans[ban["value"]["context"].as_str().unwrap()].clone();
    let admin=call(&app,"readGroupMemberAdmin",json!({"thread":t,"userId":"200"})).await;
    let admin=app.chat_flags.state().member_admins[admin["value"]["context"].as_str().unwrap()].clone();
    let page=list(&app,&t,Value::Null).await;
    let cursor=app.chat_flags.state().join_requests[page["value"]["nextCursor"].as_str().unwrap()].clone();
    let selection=app.chat_flags.state().join_requests[page["value"]["selectionContext"].as_str().unwrap()].clone();
    let view=call(&app,"checkGroupJoinRequest",json!({"thread":t,"userId":"200","selectionContext":page["value"]["selectionContext"]})).await;
    let pair=app.chat_flags.state().join_requests[view["value"]["context"].as_str().unwrap()].clone();
    {
        let mut state=app.chat_flags.state();
        state.metadata.insert("metadata".into(),metadata);
        state.slow_mode.insert("slow".into(),slow);
        state.invite.insert("invite".into(),invite);
        state.permissions.insert("permissions".into(),permissions);
        state.member_choices.insert("choices".into(),choice);
        state.member_invites.insert("member".into(),member);
        state.member_bans.insert("ban".into(),ban);
        state.member_admins.insert("admin".into(),admin);
        state.join_requests.clear();
        state.join_requests.insert("cursor".into(),cursor);
        state.join_requests.insert("selection".into(),selection);
        for n in 0..54 {state.join_requests.insert(format!("pair-{n}"),pair.clone());}
        assert_eq!(state.group_proof_count(),LIMIT);
        for key in ["metadata","slow","invite","permissions","choices","member","ban","admin","cursor","selection","pair-0"] {assert!(state.group_token_exists(key));}
    }
    let job=Job {original:pair.original.clone(),operation:Operation::Preview {context:"old".into(),user_id:"200".into()},cursor:None,chain:Chain {seen:BTreeSet::new(),calls:0},expires:pair.expires,deadline:tokio::time::Instant::now()+TTL};
    let Evidence::Pair {observed}=pair.evidence.clone() else {panic!("pair");};
    let view=app.chat_flags.join_request_review(&app.core,&job,&CancellationToken::new(),Read::Preview(observed)).unwrap();
    assert!(view["context"].is_null());
    assert_eq!(view["canApprove"],false);
    assert_eq!(view["canDecline"],false);
    assert_eq!(app.chat_flags.state().group_proof_count(),LIMIT);
    assert!(app.chat_flags.join_request_review(&app.core,&job,&CancellationToken::new(),Read::Page {rows:vec![],cursor:Some("native".into()),chain:job.chain.clone()}).is_err());
    assert_eq!(app.chat_flags.state().group_proof_count(),LIMIT);
    // Expired and revoked entries join the same pruning/close paths.
    app.chat_flags.state().join_requests.get_mut("pair-0").unwrap().expires=Instant::now()-Duration::from_secs(1);
    app.chat_flags.state().prune_group_proofs();
    assert_eq!(app.chat_flags.state().group_proof_count(),LIMIT-1);
    // A selected eighth-family pair is consumed before all seven siblings.
    assert_eq!(answer(&app,&t,&json!("pair-1"),false).await["ok"],true);
    assert_eq!(app.chat_flags.state().group_proof_count(),0);
    let page=list(&app,&t,Value::Null).await;
    assert_eq!(page["ok"],true);
    assert_eq!(app.chat_flags.state().join_requests.len(),2);
    pair.original.target.original.revocation().cancel();
    app.chat_flags.state().prune_group_proofs();
    assert!(app.chat_flags.state().join_requests.is_empty());
    app.chat_flags.close();
    assert_eq!(app.chat_flags.state().group_proof_count(),0);
    app.shutdown().await;
}
#[tokio::test]
async fn every_existing_group_reader_and_writer_revokes_eighth_family_before_replacement() {
    let (app,t)=fixture("member-join-good").await;
    let view=preview(&app,&t).await;
    let seed=app.chat_flags.state().join_requests[view["value"]["context"].as_str().unwrap()].clone();
    for (reader,params) in [
        ("refreshChatFlags",json!({"thread":t})),
        ("readGroupMetadata",json!({"thread":t})),
        ("readGroupSlowMode",json!({"thread":t})),
        ("readGroupInviteLink",json!({"thread":t})),
        ("readGroupPermissions",json!({"thread":t})),
        ("readGroupInviteChoices",json!({"thread":t})),
        ("readGroupMemberBan",json!({"thread":t,"userId":"200"})),
        ("readGroupMemberAdmin",json!({"thread":t,"userId":"200"})),
        ("readGroupJoinRequests",json!({"thread":t,"limit":32,"cursor":null})),
    ] {
        app.chat_flags.state().join_requests.insert("sibling".into(),seed.clone());
        assert_eq!(call(&app,reader,params).await["ok"],true,"{reader}");
        assert!(!app.chat_flags.state().join_requests.contains_key("sibling"),"{reader}");
    }
    for (reader,writer,read_params,patch) in [
        ("readGroupMetadata","setGroupTitle",json!({}),json!({"title":"Changed title"})),
        ("readGroupMetadata","setGroupAbout",json!({}),json!({"about":"Changed about"})),
        ("readGroupSlowMode","setGroupSlowMode",json!({}),json!({"seconds":5})),
        ("readGroupInviteLink","useGroupInviteLink",json!({}),json!({"revoke":false})),
        ("readGroupPermissions","setGroupPermissions",json!({}),json!({"permissions":{"invite_users":false}})),
        ("readGroupMemberBan","setGroupMemberBan",json!({"userId":"200"}),json!({"userId":"200","banned":true})),
        ("readGroupMemberAdmin","setGroupMemberAdmin",json!({"userId":"200"}),json!({"userId":"200","admin":true,"rights":{"change_info":false,"delete_messages":false,"ban_users":false,"invite_users":false,"pin_messages":false,"add_admins":false,"manage_call":false,"manage_topics":false}})),
    ] {
        let mut read_params=read_params;
        read_params["thread"]=json!(t);
        let authority=call(&app,reader,read_params).await;
        assert_eq!(authority["ok"],true,"{reader}");
        app.chat_flags.state().join_requests.insert("sibling".into(),seed.clone());
        let mut params=patch;
        params["thread"]=json!(t);
        params["context"]=authority["value"]["context"].clone();
        assert_eq!(call(&app,writer,params).await["ok"],true,"{writer}");
        assert!(app.chat_flags.state().join_requests.is_empty(),"{writer}");
    }
    for (writer,patch) in [("setChatFlag",json!({"flag":"pinned","value":true})),("setChatAutoDelete",json!({"seconds":86400}))] {
        let flags=call(&app,"refreshChatFlags",json!({"thread":t})).await;
        let mut params=patch;
        params["thread"]=json!(t);
        params["sessionId"]=flags["value"]["sessionId"].clone();
        params["contextToken"]=flags["value"]["contextToken"].clone();
        app.chat_flags.state().join_requests.insert("sibling".into(),seed.clone());
        assert_eq!(call(&app,writer,params).await["ok"],true,"{writer}");
        assert!(app.chat_flags.state().join_requests.is_empty());
    }
    let choice=call(&app,"readGroupInviteChoices",json!({"thread":t})).await;
    app.chat_flags.state().join_requests.insert("sibling".into(),seed.clone());
    let invite=call(&app,"readGroupMemberInvite",json!({"thread":t,"choiceContext":choice["value"]["choiceContext"],"userId":"200"})).await;
    assert!(app.chat_flags.state().join_requests.is_empty());
    app.chat_flags.state().join_requests.insert("sibling".into(),seed.clone());
    assert_eq!(call(&app,"inviteGroupMember",json!({"thread":t,"context":invite["value"]["context"],"userId":"200"})).await["ok"],true);
    assert!(app.chat_flags.state().join_requests.is_empty());
    let page=list(&app,&t,Value::Null).await;
    app.chat_flags.state().join_requests.insert("sibling".into(),seed);
    let view=call(&app,"checkGroupJoinRequest",json!({"thread":t,"userId":"200","selectionContext":page["value"]["selectionContext"]})).await;
    assert_eq!(view["ok"],true);
    assert_eq!(app.chat_flags.state().join_requests.len(),1);
    assert_eq!(answer(&app,&t,&view["value"]["context"],true).await["ok"],true);
    assert_eq!(app.chat_flags.state().group_proof_count(),0);
    app.shutdown().await;
}
#[tokio::test]
async fn wrong_pair_context_topic_expiry_and_original_self_never_dispatch() {
    let (app,t)=fixture("member-join-good").await;
    let view=preview(&app,&t).await;
    let context=&view["value"]["context"];
    refused(&call(&app,"answerGroupJoinRequest",json!({"thread":t,"context":context,"userId":"201","approve":true})).await);
    let mut other=t.clone();other.chat_id="other".into();
    refused(&answer(&app,&other,context,true).await);
    let key=context.as_str().unwrap();
    app.chat_flags.state().join_requests.get_mut(key).unwrap().expires=Instant::now()-Duration::from_secs(1);
    refused(&answer(&app,&t,context,true).await);
    assert_eq!(calls(&app,"join_requests.answer"),0);
    app.shutdown().await;
    for command in ["new-self","new-self-hash"] {
        let (app,t)=fixture("member-join-good").await;
        let view=preview(&app,&t).await;
        control(&app,command).await;
        wait(||{
            let me=app.core.host().account("group_fixture","owner").unwrap().me.unwrap();
            if command=="new-self" {me.display_name.as_deref()==Some("Changed self, same ID")}else{me.ext.unwrap()["telegram"]["access_hash"]=="202"}
        }).await;
        refused(&answer(&app,&t,&view["value"]["context"],true).await);
        assert_eq!(calls(&app,"join_requests.answer"),0);
        app.shutdown().await;
    }
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn original_pair_deadline_cancels_but_holds_actual_work_until_native_settlement() {
    let (app,t)=fixture("member-join-good").await;
    let view=preview(&app,&t).await;
    let context=view["value"]["context"].clone();
    control(&app,"hold").await;
    app.chat_flags.state().join_requests.get_mut(context.as_str().unwrap()).unwrap().expires=Instant::now()+Duration::from_millis(100);
    let request=tokio::spawn({let app=app.clone();let t=t.clone();async move {answer(&app,&t,&context,true).await}});
    wait(||calls(&app,"join_requests.answer")==1).await;
    wait(||trace(&app).iter().any(|row|row.get("cancel").is_some())).await;
    assert!(!request.is_finished());
    assert_eq!(app.chat_flags.slots.available_permits(),3);
    assert!(app.action_lock(&t).await.is_err());
    control(&app,"release").await;
    let result=wait_step(request).await.unwrap();
    assert_eq!(result["error"]["outcomeUnknown"],true);
    assert_eq!(result["error"]["retrySafe"],false);
    wait(||app.chat_flags.slots.available_permits()==4).await;
    assert_eq!(calls(&app,"join_requests.answer"),1);
    assert_eq!(calls(&app,"join_requests.preview_answer"),1);
    app.shutdown().await;
}
#[test]
fn exact_new_preview_nullable_fields_and_raw_request_contracts() {
    let t:Thread=serde_json::from_value(json!({"accountId":"a","chatId":"g","topicId":null})).unwrap();
    let raw=json!({"chat_id":"g","user_id":"200","title":"Group","user_label":"Person","kind":"supergroup","state":"pending","requested_at":"2026-12-02T10:00:00Z","about":null,"can_approve":true,"can_decline":true});
    assert!(Observation::decode(raw.clone(),&t,"200").is_ok());
    for key in raw.as_object().unwrap().keys() {
        let mut missing=raw.clone();missing.as_object_mut().unwrap().remove(key);
        assert!(Observation::decode(missing,&t,"200").is_err(),"{key}");
    }
    for (method,params) in [
        ("readGroupJoinRequests",json!({"thread":t,"limit":32,"cursor":null})),
        ("checkGroupJoinRequest",json!({"thread":t,"userId":"200","selectionContext":"c"})),
        ("answerGroupJoinRequest",json!({"thread":t,"userId":"200","context":"c","approve":true})),
    ] {
        assert!(serde_json::from_value::<Request>(json!({"method":method,"params":params})).is_ok());
        for key in params.as_object().unwrap().keys() {
            let mut missing=params.clone();missing.as_object_mut().unwrap().remove(key);
            assert!(serde_json::from_value::<Request>(json!({"method":method,"params":missing})).is_err(),"{method}:{key}");
        }
        let mut missing=params.clone();missing["thread"].as_object_mut().unwrap().remove("topicId");
        assert!(serde_json::from_value::<Request>(json!({"method":method,"params":missing})).is_err());
        let mut extra=params.clone();extra["ext"]=json!({"context":"hidden"});
        assert!(serde_json::from_value::<Request>(json!({"method":method,"params":extra})).is_err());
    }
    for date in ["2026-12-02", "1796205600000", "2026-02-30T00:00:00Z", "2026-12-02T24:00:00Z", "2026-12-02T00:00:00"] {assert!(!valid_date(date),"{date}");}
    for date in ["2026-12-02T10:00:00Z","2026-12-02T13:00:00+03:00"] {assert!(valid_date(date));}
}

#[tokio::test]
async fn pair_only_join_request_proofs_still_refuse_revocation_and_original_replacement() {
    for replacement in ["storage", "run", "caps", "row"] {
        let (app, t) = fixture("member-join-only-caps").await;
        let view = preview(&app, &t).await;
        assert_eq!(view["ok"], true, "{view}");
        let context = view["value"]["context"].as_str().unwrap();
        let proof = app.chat_flags.state().join_requests[context].clone();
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
            .join_requests
            .insert(context.into(), proof);
        refused(&answer(&app, &t, &json!(context), true).await);
        assert_eq!(calls(&app, "join_requests.answer"), 0, "{replacement}");
        assert_eq!(calls(&app, "chats.get"), 0);
        app.shutdown().await;
    }
}
#[tokio::test]
async fn expired_page_contexts_and_unlisted_selected_rows_fail_before_native_read() {
    let (app,t)=fixture("member-join-only-caps").await;
    let page=list(&app,&t,Value::Null).await;
    let cursor=page["value"]["nextCursor"].as_str().unwrap();
    let selection=page["value"]["selectionContext"].as_str().unwrap();
    {
        let mut state=app.chat_flags.state();
        for key in [cursor,selection] {state.join_requests.get_mut(key).unwrap().expires=Instant::now()-Duration::from_secs(1);}
    }
    refused(&list(&app,&t,json!(cursor)).await);
    refused(&call(&app,"checkGroupJoinRequest",json!({"thread":t,"userId":"200","selectionContext":selection})).await);
    refused(&list(&app,&t,json!("native-next")).await);
    assert_eq!(calls(&app,"join_requests.list"),1);
    assert_eq!(calls(&app,"join_requests.preview_answer"),0);
    app.shutdown().await;
}
