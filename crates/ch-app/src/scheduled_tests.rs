use super::*;
use crate::{App,wire::Request};
use ch_core::{host::MemorySecretStore,runtime::{CoreConfig,NewAccount,SpecDefaults}};
use std::path::{Path,PathBuf};

fn config(root:&Path)->CoreConfig {
    let mut config=CoreConfig::new(root,Arc::new(MemorySecretStore::new()));
    config.host.env.insert("CH_SCHEDULED_TRACE".into(),root.join("trace.jsonl").to_string_lossy().into_owned());
    for key in ["HOME","XDG_CONFIG_HOME","XDG_DATA_HOME","XDG_STATE_HOME","XDG_CACHE_HOME","XDG_RUNTIME_DIR"] {
        let path=root.join(key);std::fs::create_dir_all(&path).unwrap();config.host.env.insert(key.into(),path.to_string_lossy().into_owned());
    }config
}
async fn fixture(mode:&str)->(PathBuf,Arc<App>,Thread) {
    fixture_plugin(mode, "scheduled_fixture", "1.0.0", "1.0.0").await
}
async fn fixture_plugin(mode:&str, plugin:&str, manifest_api:&str, api:&str)->(PathBuf,Arc<App>,Thread) {
    let temp=tempfile::tempdir().unwrap();let root=temp.path().to_owned();let folder=root.join("plugins").join(plugin);std::fs::create_dir_all(&folder).unwrap();
    let script=Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/scheduled_plugin.py");
    std::fs::write(folder.join("plugin.json"),json!({"id":plugin,"name":"Scheduled fixture","version":"0.0.1","api_version":manifest_api,
        "entry":["python3","-B","-s",script,mode,api],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
    let app=Arc::new(App::open(config(&root),Some(temp)).await.unwrap());app.core.accounts().set_spec_defaults(SpecDefaults {ghost:true,..Default::default()});
    app.core.accounts().add(NewAccount::new(plugin).id("owner")).await.unwrap();
    let online_dm = mode == "online" || mode == "online-self";
    let chat_id = if mode == "online-self" { "100" } else if online_dm { "120" } else { "-100123" };
    let thread=Thread {account_id:"owner".into(),chat_id:chat_id.into(),topic_id:(!online_dm).then(||"2".into())};
    // Seed through the canonical writer: app.read only locks the separate
    // projection connection and cannot serialize writes with startup ingestion.
    // One immediate transaction reserves the WAL writer before any seed reads.
    // Keep stage/SQLite errors intact instead of App's public Internal mapping.
    let seeded=app.core.ingest().with_ingest(move |ingest|->std::result::Result<(),(&'static str,ch_db::Error)> {
        let tx=ingest.db().transaction().map_err(|error|("transaction",error))?;
        let chat=ch_db::insert_conversation(&tx,&ConversationRow {account_id:"owner".into(),chat_id:chat_id.into(),
            kind:(if online_dm {"dm"} else {"group"}).into(),is_forum:Some(!online_dm),created_at:1,..Default::default()})
            .map_err(|error|("conversation",error))?;
        if !online_dm {
            ch_db::insert_topic(&tx,&TopicRow {conversation_id:chat,topic_id:"2".into(),title:"Origin".into(),created_at:1,..Default::default()})
                .map_err(|error|("topic",error))?;
        }
        ch_db::insert_message(&tx,&ch_db::MessageRow {conversation_id:chat,message_id:"7".into(),direction:"in".into(),sent_at:1,text:Some("Independent History".into()),created_at:1,..Default::default()})
            .map_err(|error|("message",error))?;
        tx.commit().map_err(ch_db::Error::from).map_err(|error|("commit",error))
    }).await.expect("scheduled fixture seed worker failed");
    seeded.expect("scheduled fixture database seed failed");(root,app,thread)
}
async fn call(app:&App,method:&str,params:Value)->Value {app.request(json!({"method":method,"params":params})).await}
async fn list(app:&App,thread:&Thread)->Value {call(app,"listScheduledMessages",json!({"thread":thread})).await}
fn selection(view:&Value)->Value {select_row(view,"7")}
fn select_row(view:&Value,id:&str)->Value {json!({"scheduledId":id,"actionContext":view["value"]["actionContext"]})}
async fn delete(app:&App,thread:&Thread,selection:&Value)->Value {call(app,"deleteScheduledMessage",json!({"thread":thread,"selection":selection})).await}
fn trace(app:&App)->Vec<Value> {std::fs::read_to_string(app.core.data_dir().join("trace.jsonl")).unwrap_or_default().lines().map(|line|serde_json::from_str(line).unwrap()).collect()}
fn calls(app:&App,method:&str)->usize {trace(app).iter().filter(|row|row["method"]==method).count()}
async fn control(app:&App,chat:&str) {let _:Value=app.core.host().call("scheduled_fixture","messages.fetch_recent",&json!({"account_id":"owner","chat_id":chat,"limit":1})).await.unwrap();}
async fn wait_for(mut condition:impl FnMut()->bool) {tokio::time::timeout(Duration::from_secs(5),async {while !condition() {tokio::time::sleep(Duration::from_millis(5)).await;}}).await.unwrap();}

#[test]
fn exact_wire_and_queue_scalar_validation() {
    let thread=json!({"accountId":"owner","chatId":"-100123","topicId":null});let selected=json!({"scheduledId":"7","actionContext":"opaque"});
    let good=json!({"thread":thread,"selection":selected,"text":"new","scheduleAt":null});
    assert!(serde_json::from_value::<Request>(json!({"method":"editScheduledMessage","params":good})).is_ok());
    for field in ["text","scheduleAt"] {let mut missing=good.clone();missing.as_object_mut().unwrap().remove(field);assert!(serde_json::from_value::<Request>(json!({"method":"editScheduledMessage","params":missing})).is_err());}
    let mut extra=good.clone();extra["entities"]=json!([]);assert!(serde_json::from_value::<Request>(json!({"method":"editScheduledMessage","params":extra})).is_err());
    let mut extra=selected.clone();extra["rowKey"]=json!("7");assert!(serde_json::from_value::<Selection>(extra).is_err());
    for bad in ["0","01","+1","-1","2147483648","local:7"] {assert!(!scheduled_id(bad));}
    for bad in ["1893456000001","01893456000000","2147483646000","2147483648000","-1000"] {assert!(parse_time(bad).is_err());}
    assert!(parse_time("1893456000000").is_ok());assert!(valid_text(&"😀".repeat(2048)));assert!(!valid_text(&"😀".repeat(2049)));
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn chat_wide_exact_rows_edit_shapes_and_history_id_collision() {
    let (_root,app,thread)=fixture("good").await;let view=list(&app,&thread).await;assert_eq!(view["ok"],true,"{view}");
    assert_eq!(view["value"].as_object().unwrap().len(),4);assert_eq!(view["value"]["thread"],json!(thread));assert_eq!(view["value"]["coverage"],"complete");
    let row=&view["value"]["items"][0];assert_eq!(row.as_object().unwrap().len(),7);assert_eq!(row["scheduledAt"],"1893456000000");assert_eq!(row["text"],"Literal <queue>");assert_eq!(row["canManage"],true);assert_eq!(row["canEdit"],true);
    let edit=call(&app,"editScheduledMessage",json!({"thread":thread,"selection":selection(&view),"text":"Changed","scheduleAt":null})).await;assert_eq!(edit,json!({"ok":true,"value":null}));
    let first=trace(&app).into_iter().find(|row|row["method"]=="scheduled.edit").unwrap();assert_eq!(first["params"]["schedule_at"],"2030-01-01T00:00:00.000Z");assert!(first["params"].get("entities").is_none());
    let view=list(&app,&thread).await;let edit=call(&app,"editScheduledMessage",json!({"thread":thread,"selection":selection(&view),"text":null,"scheduleAt":"1893456060000"})).await;assert_eq!(edit["ok"],true,"{edit}");
    let last=trace(&app).into_iter().rev().find(|row|row["method"]=="scheduled.edit").unwrap();assert_eq!(last["params"]["schedule_at"],"2030-01-01T00:01:00.000Z");assert!(last["params"].get("text").is_none());
    let view=list(&app,&thread).await;let sent=call(&app,"sendScheduledMessageNow",json!({"thread":thread,"selection":selection(&view)})).await;assert_eq!(sent,json!({"ok":true,"value":null}));
    let sent=trace(&app).into_iter().find(|row|row["method"]=="scheduled.send_now").unwrap();assert_eq!(sent["params"],json!({"account_id":"owner","chat_id":"-100123","message_ids":["7"]}));
    for row in trace(&app).into_iter().filter(|row|row["method"]=="scheduled.list") {assert_eq!(row["params"],json!({"account_id":"owner","chat_id":"-100123"}));}
    app.read(|db| {let chat=ch_db::conversation_rowid(db.conn(),"owner","-100123")?.unwrap();let row=ch_db::get_message(db.conn(),chat,"7")?.unwrap();assert_eq!(row.text.as_deref(),Some("Independent History"));
        for table in ["outbox","message_version"] {let count:i64=db.conn().query_row(&format!("SELECT count(*) FROM {table}"),[],|row|row.get(0)).map_err(ch_db::Error::from)?;assert_eq!(count,0);}Ok(())}).await.unwrap();app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn scheduled_album_review_manages_only_the_exact_member_and_preserves_history() {
    let (_root, app, thread) = fixture_plugin("grouped", "telegram", "1.20.0", "1.20.0").await;
    let view = list(&app, &thread).await;
    assert_eq!(view["ok"], true, "{view}");
    for (id, kind) in [("7", "photo"), ("8", "document")] {
        let row = listed_row(&view, id);
        assert_eq!(row["mediaKind"], kind);
        assert_eq!(row["canManage"], true);
        assert_eq!(row["canEdit"], false);
        let result = call(&app, "editScheduledMessage", json!({
            "thread":thread, "selection":select_row(&view,id), "text":"New caption", "scheduleAt":null
        })).await;
        assert_eq!(result["ok"], false, "{result}");
    }
    for id in ["9", "10", "11", "12", "13", "14", "15", "16", "17", "18", "19"] {
        let row = listed_row(&view, id);
        assert_eq!(row["canManage"], false, "row {id}: {row}");
        assert_eq!(row["canEdit"], false, "row {id}: {row}");
        assert_eq!(delete(&app, &thread, &select_row(&view, id)).await["ok"], false);
    }
    assert_eq!(delete(&app, &thread, &select_row(&view, "999")).await["ok"], false);
    let mut invalid_token = select_row(&view, "7");
    invalid_token["actionContext"] = json!("foreign-queue-review");
    assert_eq!(delete(&app, &thread, &invalid_token).await["ok"], false);
    let current = list(&app, &thread).await;
    assert_eq!(delete(&app, &thread, &select_row(&view, "7")).await["ok"], false);
    assert_eq!(calls(&app, "scheduled.delete"), 0);
    assert_eq!(calls(&app, "scheduled.edit"), 0);
    let mut wrong_view_origin = thread.clone();
    wrong_view_origin.topic_id = None;
    assert_eq!(delete(&app, &wrong_view_origin, &select_row(&current, "7")).await["ok"], false);
    assert_eq!(delete(&app, &thread, &select_row(&current, "7")).await["ok"], true);
    let refreshed = list(&app, &thread).await;
    let rows = refreshed["value"]["items"].as_array().unwrap();
    assert!(rows.iter().all(|row| row["scheduledId"] != "7"));
    assert_eq!(listed_row(&refreshed, "8")["canManage"], true);
    assert_eq!(call(&app, "sendScheduledMessageNow", json!({
        "thread":thread, "selection":select_row(&refreshed,"8")
    })).await["ok"], true);
    assert_eq!(call(&app, "sendScheduledMessageNow", json!({
        "thread":thread, "selection":select_row(&refreshed,"8")
    })).await["ok"], false);
    let actions: Vec<_> = trace(&app).into_iter().filter(|row| matches!(row["method"].as_str(),
        Some("scheduled.edit" | "scheduled.delete" | "scheduled.send_now"))).collect();
    assert_eq!(actions, [
        json!({"method":"scheduled.delete","params":{"account_id":"owner","chat_id":"-100123","message_ids":["7"]}}),
        json!({"method":"scheduled.send_now","params":{"account_id":"owner","chat_id":"-100123","message_ids":["8"]}})
    ]);
    app.read(|db| {
        let chat = ch_db::conversation_rowid(db.conn(), "owner", "-100123")?.unwrap();
        let hist = ch_db::get_message(db.conn(), chat, "7")?.unwrap();
        assert_eq!(hist.text.as_deref(), Some("Independent History"));
        assert!(ch_db::get_message(db.conn(), chat, "8")?.is_none());
        Ok(())
    }).await.unwrap();
    app.shutdown().await;
}

fn listed_row<'a>(view: &'a Value, id: &str) -> &'a Value {
    view["value"]["items"].as_array().unwrap().iter().find(|row| row["scheduledId"] == id).unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn when_online_rows_use_exact_original_dm_selection_and_leave_history_alone() {
    let (_root, app, thread) = fixture_plugin("online", "telegram", "1.20.0", "1.20.0").await;
    let view = list(&app, &thread).await;
    assert_eq!(view["ok"], true, "{view}");
    for id in ["7", "8"] {
        let row = listed_row(&view, id);
        assert_eq!(row["scheduledAt"], "2147483646000");
        assert_eq!(row["canManage"], true);
        assert_eq!(row["canEdit"], false);
    }
    for id in ["9", "10", "11", "12", "13", "14"] {
        assert_eq!(listed_row(&view, id)["canManage"], false);
        assert_eq!(delete(&app, &thread, &select_row(&view, id)).await["ok"], false);
    }
    for schedule in [Value::Null, json!("2147483646000")] {
        assert_eq!(call(&app, "editScheduledMessage", json!({
            "thread":thread,"selection":select_row(&view,"7"),"text":"replacement","scheduleAt":schedule
        })).await["ok"], false);
    }
    assert_eq!(delete(&app, &thread, &selection(&view)).await["ok"], true);
    assert_eq!(delete(&app, &thread, &selection(&view)).await["ok"], false);
    let refreshed = list(&app, &thread).await;
    assert_eq!(call(&app, "sendScheduledMessageNow", json!({
        "thread": thread, "selection": select_row(&refreshed,"8")
    })).await["ok"], true);
    let writes: Vec<_> = trace(&app).into_iter().filter(|row| matches!(row["method"].as_str(),
        Some("scheduled.edit" | "scheduled.delete" | "scheduled.send_now"))).collect();
    assert_eq!(writes, [
        json!({"method":"scheduled.delete","params":{"account_id":"owner","chat_id":"120","message_ids":["7"]}}),
        json!({"method":"scheduled.send_now","params":{"account_id":"owner","chat_id":"120","message_ids":["8"]}}),
    ]);
    app.read(|db| {
        let chat = ch_db::conversation_rowid(db.conn(), "owner", "120")?.unwrap();
        let history = ch_db::get_message(db.conn(), chat, "7")?.unwrap();
        assert_eq!(history.text.as_deref(), Some("Independent History"));
        assert!(ch_db::get_message(db.conn(), chat, "8")?.is_none());
        Ok(())
    }).await.unwrap();
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn when_online_rows_reject_group_self_foreign_and_legacy_review_origins() {
    for (mode, plugin, version) in [
        ("online-group", "telegram", "1.20.0"), ("online-self", "telegram", "1.20.0"),
        ("online", "scheduled_fixture", "1.20.0"), ("online", "telegram", "1.19.0"),
    ] {
        let (_root, app, thread) = fixture_plugin(mode, plugin, version, version).await;
        let view = list(&app, &thread).await;
        assert_eq!(view["ok"], true, "{mode}, {plugin}, {version}: {view}");
        let row = listed_row(&view, "7");
        assert!(row["scheduledAt"].is_null());
        assert_eq!(row["canManage"], false);
        assert_eq!(row["canEdit"], false);
        assert!(view["value"]["actionContext"].is_null());
        assert_eq!(delete(&app, &thread, &selection(&view)).await["ok"], false);
        assert_eq!(calls(&app, "scheduled.delete"), 0);
        app.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn scheduled_album_review_requires_the_stable_original_telegram_api() {
    for (plugin, manifest, api) in [
        ("scheduled_fixture", "1.20.0", "1.20.0"),
        ("telegram", "1.19.0", "1.19.0"),
        ("telegram", "1.20.0-rc.1", "1.20.0-rc.1"),
        ("telegram", "1.19.0", "1.20.0"),
    ] {
        let (_root, app, thread) = fixture_plugin("grouped", plugin, manifest, api).await;
        let view = list(&app, &thread).await;
        assert_eq!(view["ok"], true, "{plugin} {api}: {view}");
        assert_eq!(listed_row(&view, "7")["canManage"], false);
        assert!(view["value"]["actionContext"].is_null());
        assert_eq!(delete(&app, &thread, &select_row(&view, "7")).await["ok"], false);
        assert_eq!(calls(&app, "scheduled.delete"), 0);
        app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn media_management_and_formatted_text_edit_use_distinct_original_permissions() {
    let (_root,app,thread)=fixture("independent").await;
    let view=list(&app,&thread).await;
    assert_eq!(view["ok"],true,"{view}");
    let items=view["value"]["items"].as_array().unwrap();
    let photo=items.iter().find(|row|row["scheduledId"]=="8").unwrap();
    assert_eq!(photo["mediaKind"],"photo");
    assert!(photo["text"].is_null());
    assert_eq!(photo["canManage"],true);
    assert_eq!(photo["canEdit"],false);
    let online=items.iter().find(|row|row["scheduledId"]=="10").unwrap();
    assert!(online["scheduledAt"].is_null());
    assert_eq!(online["canManage"],false);
    assert_eq!(online["canEdit"],false);
    assert_eq!(delete(&app,&thread,&select_row(&view,"10")).await["ok"],false);

    let photo_selection=select_row(&view,"8");
    let denied=call(&app,"editScheduledMessage",json!({"thread":thread,"selection":photo_selection,"text":"New caption","scheduleAt":null})).await;
    assert_eq!(denied["ok"],false);
    assert_eq!(calls(&app,"scheduled.edit"),0);
    assert_eq!(delete(&app,&thread,&photo_selection).await["ok"],true);
    let view=list(&app,&thread).await;
    assert_eq!(call(&app,"sendScheduledMessageNow",json!({"thread":thread,"selection":select_row(&view,"9")})).await["ok"],true);

    let view=list(&app,&thread).await;
    let formatted=view["value"]["items"].as_array().unwrap().iter().find(|row|row["scheduledId"]=="7").unwrap();
    assert_eq!(formatted["canEdit"],true);
    assert_eq!(formatted["canManage"],true);
    let move_time=call(&app,"editScheduledMessage",json!({"thread":thread,"selection":selection(&view),
        "text":formatted["text"],"scheduleAt":"1893456060000"})).await;
    assert_eq!(move_time,json!({"ok":true,"value":null}));
    let view=list(&app,&thread).await;
    let replace_text=call(&app,"editScheduledMessage",json!({"thread":thread,"selection":selection(&view),
        "text":"Plain replacement","scheduleAt":null})).await;
    assert_eq!(replace_text,json!({"ok":true,"value":null}));
    let edits=trace(&app).into_iter().filter(|row|row["method"]=="scheduled.edit").collect::<Vec<_>>();
    assert_eq!(edits[0]["params"],json!({"account_id":"owner","chat_id":"-100123","message_id":"7","schedule_at":"2030-01-01T00:01:00.000Z"}));
    assert_eq!(edits[1]["params"],json!({"account_id":"owner","chat_id":"-100123","message_id":"7","schedule_at":"2030-01-01T00:01:00.000Z","text":"Plain replacement"}));
    app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn missing_projected_link_preview_cannot_confirm_a_date_only_edit() {
    let (_root,app,thread)=fixture("lost-preview").await;
    let view=list(&app,&thread).await;
    let result=call(&app,"editScheduledMessage",json!({"thread":thread,"selection":selection(&view),
        "text":null,"scheduleAt":"1893456060000"})).await;
    assert_eq!(result["error"]["outcomeUnknown"],true,"{result}");
    assert_eq!(calls(&app,"scheduled.edit"),1);
    app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn whole_queue_refuses_overflow_foreign_duplicate_or_missing_observations() {
    for mode in ["duplicate","foreign","overflow","big-projection","missing-time"] {let (_root,app,thread)=fixture(mode).await;let result=list(&app,&thread).await;assert_eq!(result["ok"],false,"{mode}: {result}");assert!(lock(&app.pinned.scheduled).entries.is_empty());app.shutdown().await;}
    let (_root,app,thread)=fixture("read-only").await;let view=list(&app,&thread).await;assert_eq!(view["ok"],true);assert_eq!(view["value"]["items"][0]["canManage"],false);assert!(view["value"]["actionContext"].is_null());app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn replacement_and_failed_refresh_revoke_all_prior_account_authority() {
    for mode in ["good","failed-refresh"] {let (_root,app,thread)=fixture(mode).await;let first=list(&app,&thread).await;let second=list(&app,&thread).await;
        assert_eq!(second["ok"],mode=="good");let refused=delete(&app,&thread,&selection(&first)).await;assert_eq!(refused["ok"],false);assert_eq!(calls(&app,"scheduled.delete"),0);
        if mode=="good" {let mut foreign=thread.clone();foreign.topic_id=None;assert_eq!(delete(&app,&foreign,&selection(&second)).await["ok"],false);assert_eq!(delete(&app,&thread,&selection(&second)).await["ok"],true);assert_eq!(delete(&app,&thread,&selection(&second)).await["ok"],false);assert_eq!(calls(&app,"scheduled.delete"),1);}app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn independent_context_cap_never_evicts_or_renews_a_live_view() {
    let (_root,app,thread)=fixture("good").await;let view=list(&app,&thread).await;
    let proof=lock(&app.pinned.scheduled).entries.get(view["value"]["actionContext"].as_str().unwrap()).unwrap().clone();
    let expires=proof.expires;let mut contexts=Controls::default();
    // Capacity mechanics use isolated immutable observations, without creating
    // 128 real accounts or touching the independent History/sticker registries.
    for index in 0..CONTEXTS {contexts.entries.insert(format!("proof-{index}"),proof.clone());}
    assert!(contexts.issue(proof).is_none());assert_eq!(contexts.entries.len(),CONTEXTS);
    assert_eq!(contexts.entries.get("proof-0").unwrap().expires,expires);app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn full_self_ttl_and_run_change_refuse_original_proof_before_native_mutation() {
    for change in ["self","ttl","run"] {let (_root,app,thread)=fixture("good").await;let view=list(&app,&thread).await;
        match change {"self"=>{control(&app,"fixture-self").await;wait_for(||app.core.host().account("scheduled_fixture","owner").and_then(|row|row.me).is_some_and(|me|me.display_name.as_deref()==Some("Changed self, same ID"))).await;},
            "ttl"=>lock(&app.pinned.scheduled).entries.get_mut(view["value"]["actionContext"].as_str().unwrap()).unwrap().expires=Instant::now()-Duration::from_secs(1),
            _=>{app.core.host().stop_account("scheduled_fixture","owner").await.unwrap();app.core.accounts().start("owner").await.unwrap();}}
        let result=delete(&app,&thread,&selection(&view)).await;assert_eq!(result["ok"],false,"{change}");assert_ne!(result["error"]["outcomeUnknown"],true);assert_eq!(calls(&app,"scheduled.delete"),0);app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn ambiguous_reply_and_definite_refusal_both_consume_without_replay() {
    for mode in ["unknown","bad-reply","denied"] {let (_root,app,thread)=fixture(mode).await;let view=list(&app,&thread).await;let selected=selection(&view);let result=delete(&app,&thread,&selected).await;
        assert_eq!(result["ok"],false);assert_eq!(result["error"]["outcomeUnknown"]==true,mode!="denied","{mode}: {result}");assert_eq!(delete(&app,&thread,&selected).await["ok"],false);assert_eq!(calls(&app,"scheduled.delete"),1);app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn lost_caller_and_shutdown_keep_actual_account_lane_slot_and_directory_until_reply() {
    let (root,app,thread)=fixture("good").await;let demo=app._demo.clone();let view=list(&app,&thread).await;control(&app,"fixture-hold").await;
    let selected=selection(&view);let pending={let app=app.clone();let thread=thread.clone();tokio::spawn(async move{delete(&app,&thread,&selected).await})};wait_for(||calls(&app,"scheduled.delete")==1).await;pending.abort();let _=pending.await;
    assert_eq!(list(&app,&thread).await["ok"],false);assert_eq!(app.pinned.slots.available_permits(),3);assert!(lock(&app.pinned.scheduled).busy.contains("owner"));
    let closing={let app=app.clone();tokio::spawn(async move{app.shutdown().await})};wait_for(||trace(&app).iter().any(|row|row.get("cancel").is_some())).await;assert!(!closing.is_finished());closing.abort();let _=closing.await;
    assert!(App::open(config(&root),None).await.is_err());control(&app,"fixture-release").await;tokio::time::timeout(Duration::from_secs(5),app.shutdown()).await.unwrap();
    assert_eq!(app.pinned.slots.available_permits(),4);assert!(lock(&app.pinned.scheduled).busy.is_empty());drop(app);
    let reopened=App::open(config(&root),None).await.unwrap();assert!(lock(&reopened.pinned.scheduled).entries.is_empty());reopened.shutdown().await;drop(reopened);drop(demo);
}
