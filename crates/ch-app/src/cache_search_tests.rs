use super::*;
use crate::App;
use ch_core::{host::MemorySecretStore,runtime::{CoreConfig,NewAccount,SpecDefaults}};
use std::{path::{Path,PathBuf},sync::{Condvar,atomic::{AtomicUsize,Ordering}}};
use tokio::sync::Notify;

fn config(root:&Path)->CoreConfig {
    let mut config=CoreConfig::new(root,Arc::new(MemorySecretStore::new()));
    config.autostart=false;
    config.host.env.insert("CH_PINNED_TRACE".into(),root.join("trace.jsonl").to_string_lossy().into_owned());
    for key in ["HOME","XDG_CONFIG_HOME","XDG_DATA_HOME","XDG_STATE_HOME","XDG_CACHE_HOME","XDG_RUNTIME_DIR"] {
        let path=root.join(key);std::fs::create_dir_all(&path).unwrap();config.host.env.insert(key.into(),path.to_string_lossy().into_owned());
    }config
}
async fn fixture(count:u32)->(PathBuf,Arc<App>,Thread) {
    let temp=tempfile::tempdir().unwrap();let root=temp.path().to_owned();let folder=root.join("plugins/cache_fixture");std::fs::create_dir_all(&folder).unwrap();
    let script=Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/pinned_plugin.py");
    std::fs::write(folder.join("plugin.json"),json!({"id":"cache_fixture","name":"Cache fixture","version":"0.0.1","api_version":"1.0.0",
        "entry":["python3","-B","-s",script,"unsupported"],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
    let app=Arc::new(App::open(config(&root),Some(temp)).await.unwrap());app.core.accounts().set_spec_defaults(SpecDefaults {ghost:true,..Default::default()});
    app.core.accounts().add(NewAccount::new("cache_fixture").id("owner")).await.unwrap();
    let thread=Thread {account_id:"owner".into(),chat_id:"chat".into(),topic_id:None};seed(&app,&thread,count).await;(root,app,thread)
}
async fn seed(app:&App,thread:&Thread,count:u32) {
    let thread=thread.clone();app.read(move|db| {
        let chat=ch_db::insert_conversation(db.conn(),&ConversationRow {account_id:thread.account_id,chat_id:thread.chat_id,kind:"group".into(),created_at:1,..Default::default()})?;
        for topic in ["a","b"] {ch_db::insert_topic(db.conn(),&TopicRow {conversation_id:chat,topic_id:topic.into(),created_at:1,..Default::default()})?;}
        for index in 0..count {ch_db::insert_message(db.conn(),&MessageRow {conversation_id:chat,message_id:format!("m{index}"),
            topic_id:match index%3 {0=>Some("a".into()),1=>Some("b".into()),_=>None},direction:"in".into(),sent_at:i64::from(index),
            text:Some(format!("Literal <needle> 😀 {index}")),created_at:100+i64::from(index),..Default::default()})?;}Ok(())
    }).await.unwrap();
}
async fn search(app:&App,thread:&Thread,query:&str,offset:u32,context:Value)->Value {
    app.request(json!({"method":"search","params":{"thread":thread,"query":query,"offset":offset,"limit":32,"utcOffsetMinutes":0,"context":context}})).await
}
async fn open(app:&App,thread:&Thread,id:&str,context:Value)->Value {
    app.request(json!({"method":"openCachedMessage","params":{"thread":thread,"messageId":id,"limit":50,"context":context}})).await
}
async fn global(app: &App, account: Option<&str>, query: &str, offset: u32) -> Value {
    app.request(json!({"method":"searchAll","params":{
        "accountId":account,"query":query,"offset":offset,"utcOffsetMinutes":0
    }})).await
}
fn pending(app:Arc<App>,thread:Thread,offset:u32,context:Value)->JoinHandle<Value> {tokio::spawn(async move {search(&app,&thread,"needle",offset,context).await})}
async fn footprint(app:&App)->Vec<i64> {app.read(|db| {
    let mut values=Vec::new();for table in ["message","outbox","media_file","message_version","history_state","history_gap"] {
        values.push(db.conn().query_row(&format!("SELECT count(*) FROM {table}"),[],|row|row.get(0)).map_err(ch_db::Error::from)?);
    }values.push(db.conn().query_row("SELECT total_changes()",[],|row|row.get(0)).map_err(ch_db::Error::from)?);Ok(values)
}).await.unwrap()}
#[derive(Default)]
struct Gate {count:AtomicUsize,reached:Notify,open:Mutex<bool>,release:Condvar}
impl Gate {
    fn hold(&self) {self.count.fetch_add(1,Ordering::SeqCst);self.reached.notify_waiters();let mut open=self.open.lock().unwrap();while !*open {open=self.release.wait(open).unwrap();}}
    fn release(&self) {*self.open.lock().unwrap_or_else(|e|e.into_inner())=true;self.release.notify_all();}
    async fn reached(&self,count:usize) {tokio::time::timeout(Duration::from_secs(5),async {loop {let notify=self.reached.notified();if self.count.load(Ordering::SeqCst)>=count {break;}notify.await;}}).await.unwrap();}
}
struct Release(Arc<Gate>);
impl Drop for Release {fn drop(&mut self) {self.0.release();}}
fn hold(app:&App,phase:&'static str)->(Arc<Gate>,Release) {
    let gate=Arc::new(Gate::default());let captured=gate.clone();*app.pinned.checkpoint.lock().unwrap()=Some(Arc::new(move|at|if at==phase {captured.hold();}));
    (gate.clone(),Release(gate))
}
fn clear(app:&App) {*app.pinned.checkpoint.lock().unwrap()=None;}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn legacy_omission_keeps_numeric_semantics_while_explicit_null_starts_strict_owned_session() {
    let (_root,app,thread)=fixture(270).await;
    for (limit,count) in [(0,50),(999,200)] {
        let result=app.request(json!({"method":"search","params":{"thread":thread,"query":"needle","offset":0,"limit":limit,"utcOffsetMinutes":0}})).await;
        assert_eq!(result["ok"],true,"{result}");assert_eq!(result["value"]["hits"].as_array().unwrap().len(),count);
        assert!(result["value"]["context"].is_null());assert_eq!(result["value"]["nextOffset"],count);assert_eq!(result["value"]["invalidFilters"],json!([]));
    }
    assert!(app.pinned.cache_sessions.lock().unwrap().0.is_empty());
    let first=search(&app,&thread,"needle",0,Value::Null).await;assert_eq!(first["ok"],true,"{first}");assert!(first["value"]["context"].is_string());
    for (offset,limit,query,context) in [(1,32,"needle".to_owned(),Value::Null),(0,50,"needle".into(),Value::Null),
        (0,32,"é".repeat(2049),Value::Null),(0,32,"needle".into(),json!("")),(0,32,"needle".into(),json!(true))] {
        assert_eq!(app.request(json!({"method":"search","params":{"thread":thread,"query":query,"offset":offset,"limit":limit,"utcOffsetMinutes":0,"context":context}})).await["error"]["code"],"invalid_request");
    }app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn offline_ghost_search_and_exact_history_open_are_literal_scope_bound_and_read_only() {
    let (root,app,thread)=fixture(6).await;app.core.accounts().set_enabled("owner",false).await.unwrap();
    app.read(|db| {db.conn().execute("UPDATE message SET sent_at=-9007199254740993,text='😀 Literal <needle> 😀 0' WHERE message_id='m0'",[]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap();
    let before=footprint(&app).await;let trace=std::fs::read(root.join("trace.jsonl")).unwrap();let mut events=app.subscribe();
    let result=search(&app,&thread,"needle in:\"Family chat\" media:invalid before:nope",0,Value::Null).await;assert_eq!(result["ok"],true,"{result}");
    let value=&result["value"];assert_eq!(value["hits"].as_array().unwrap().len(),6);
    assert_eq!(value["invalidFilters"],json!(["media:invalid","before:nope","in:Family chat"]));
    let hit=value["hits"].as_array().unwrap().iter().find(|hit|hit["messageId"]=="m0").unwrap();
    assert_eq!(hit["sentAt"],"-9007199254740993");assert_eq!(hit["thread"]["topicId"],"a");assert_eq!(hit.as_object().unwrap().len(),5);
    assert!(hit["snippet"].as_str().unwrap().contains("<needle> 😀"));assert!(hit.get("rowKey").is_none());
    assert_eq!(hit["snippetHighlights"],json!([{"offset":12,"length":6}]));
    let opened=open(&app,&thread,"m0",value["context"].clone()).await;assert_eq!(opened["ok"],true,"{opened}");
    assert_eq!(opened["value"]["target"],"m0");assert!(opened["value"]["ownerContext"].is_object());
    assert_eq!(opened["value"]["items"].as_array().unwrap().iter().filter(|item|item["message"]["messageId"]=="m0").count(),1);
    let topic=Thread {topic_id:Some("a".into()),..thread.clone()};let scoped=search(&app,&topic,"needle",0,Value::Null).await;assert_eq!(scoped["ok"],true,"{scoped}");
    assert!(scoped["value"]["hits"].as_array().unwrap().iter().all(|hit|hit["thread"]["topicId"]=="a"));
    assert_eq!(open(&app,&topic,"m0",value["context"].clone()).await["error"]["code"],"conflict");
    assert_eq!(footprint(&app).await,before);assert_eq!(std::fs::read(root.join("trace.jsonl")).unwrap(),trace);
    while let Ok(event)=events.try_recv() {assert!(!matches!(event,crate::Invalidation::Topics {..}));}
    app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn sessions_validate_exact_query_zone_offset_budget_expiry_capacity_and_issued_target() {
    let (_root,app,thread)=fixture(270).await;let first=search(&app,&thread,"needle",0,Value::Null).await;let context=first["value"]["context"].clone();
    assert_eq!(search(&app,&thread,"needle ",32,context.clone()).await["error"]["code"],"conflict");
    assert_eq!(search(&app,&thread,"needle",0,context.clone()).await["error"]["code"],"conflict");
    assert_eq!(app.request(json!({"method":"search","params":{"thread":thread,"query":"needle","offset":32,"limit":32,"utcOffsetMinutes":60,"context":context}})).await["error"]["code"],"conflict");
    assert_eq!(open(&app,&thread,"m0",context.clone()).await["error"]["code"],"conflict");
    for page in 1..8 {let result=search(&app,&thread,"needle",page*32,context.clone()).await;assert_eq!(result["ok"],true,"{result}");
        assert_eq!(result["value"]["context"],context);if page==7 {assert!(result["value"]["nextOffset"].is_null());}else {assert_eq!(result["value"]["nextOffset"],(page+1)*32);}}
    assert_eq!(search(&app,&thread,"needle",256,context.clone()).await["error"]["code"],"conflict");
    assert_eq!(app.pinned.cache_sessions.lock().unwrap().0[context.as_str().unwrap()].search().issued.len(),256);
    for context in app.pinned.cache_sessions.lock().unwrap().0.values_mut() {let Context::Search(session)=context else {panic!("search fixture")};session.expires=Instant::now()-Duration::from_secs(1);}
    assert_eq!(open(&app,&thread,"m269",context).await["error"]["code"],"conflict");
    for _ in 0..128 {assert_eq!(search(&app,&thread,"needle",0,Value::Null).await["ok"],true);}
    assert_eq!(search(&app,&thread,"needle",0,Value::Null).await["error"]["code"],"conflict");app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn one_actual_page_per_session_and_lost_response_never_rebases_or_replays() {
    let (_root,app,thread)=fixture(100).await;let first=search(&app,&thread,"needle",0,Value::Null).await;let context=first["value"]["context"].clone();
    let (gate,_release)=hold(&app,"cache_search_sql");let request=pending(app.clone(),thread.clone(),32,context.clone());gate.reached(1).await;
    assert_eq!(search(&app,&thread,"needle",32,context.clone()).await["error"]["code"],"conflict");
    request.abort();assert!(request.await.unwrap_err().is_cancelled());assert_eq!(app.pinned.slots.available_permits(),JOBS as usize-1);
    gate.release();let settled=app.pinned.slots.clone().acquire_many_owned(JOBS).await.unwrap();drop(settled);clear(&app);
    {let stored=app.pinned.cache_sessions.lock().unwrap();let session=stored.0[context.as_str().unwrap()].search();assert_eq!(session.next,Some(64));assert_eq!(session.pages,2);assert!(!session.busy);}
    assert_eq!(search(&app,&thread,"needle",32,context.clone()).await["error"]["code"],"conflict");
    assert_eq!(search(&app,&thread,"needle",64,context).await["ok"],true);app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn original_owner_and_cached_destination_or_issued_row_replacement_refuse_old_context() {
    for change in ["owner","chat","topic","message"] {
        let (_root,app,whole)=fixture(6).await;let thread=Thread {topic_id:Some("a".into()),..whole.clone()};
        let first=search(&app,&thread,"needle",0,Value::Null).await;let context=first["value"]["context"].clone();assert!(context.is_string());
        match change {
            "owner"=>{let old=app.core.accounts().storage_observation_for("owner").await.unwrap();let birth=old.owner().created_at;
                app.core.accounts().remove("owner").await.unwrap();app.core.accounts().add(NewAccount::new("cache_fixture").id("owner").no_start()).await.unwrap();
                app.read(move|db| {db.conn().execute("UPDATE account SET created_at=?1 WHERE account_id='owner'",[birth]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap();seed(&app,&whole,6).await;
                let fresh=app.core.accounts().storage_observation_for("owner").await.unwrap();assert_ne!(old,fresh);assert_eq!(old.owner().created_at,fresh.owner().created_at);},
            "chat"=>app.read(|db| {db.conn().execute("UPDATE conversation SET created_at=2 WHERE chat_id='chat'",[]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap(),
            "topic"=>app.read(|db| {db.conn().execute("UPDATE topic SET created_at=2 WHERE topic_id='a'",[]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap(),
            _=>app.read(|db| {db.conn().execute("UPDATE message SET created_at=999 WHERE message_id='m3'",[]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap(),
        }
        assert_eq!(open(&app,&thread,"m3",context).await["ok"],false,"{change}");
        assert_eq!(open(&app,&thread,"m3",Value::Null).await["ok"],true,"fresh addressed read {change}");app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn issued_identity_is_from_the_actual_search_snapshot_not_a_later_row_lookup() {
    let (root,app,thread)=fixture(6).await;let (gate,_release)=hold(&app,"cache_search_projected");
    let request=pending(app.clone(),thread.clone(),0,Value::Null);gate.reached(1).await;
    // A genuine second WAL connection replaces identity while the search's own
    // snapshot still contains the old hit and its captured issued row.
    projection::blocking(move|| {let db=ch_db::Db::open(root.join("hub.db"))?;
        db.conn().execute("UPDATE message SET created_at=999 WHERE message_id='m5'",[]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap();
    gate.release();let result=request.await.unwrap();clear(&app);assert_eq!(result["ok"],true,"{result}");
    assert_eq!(result["value"]["hits"][0]["messageId"],"m5");
    assert_eq!(open(&app,&thread,"m5",result["value"]["context"].clone()).await["error"]["code"],"conflict");
    assert_eq!(open(&app,&thread,"m5",Value::Null).await["ok"],true);app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn original_owner_revocation_inside_final_search_or_history_projection_refuses_late_success() {
    for phase in ["cache_search_projected","cache_open_projected"] {
        let (_root,app,thread)=fixture(6).await;let owner=app.core.accounts().storage_observation_for("owner").await.unwrap();
        let (gate,_release)=hold(&app,phase);let request={let app=app.clone();let thread=thread.clone();tokio::spawn(async move {
            if phase=="cache_open_projected" {open(&app,&thread,"m3",Value::Null).await} else {search(&app,&thread,"needle",0,Value::Null).await}
        })};gate.reached(1).await;
        let removing={let app=app.clone();tokio::spawn(async move {app.core.accounts().remove("owner").await})};
        tokio::time::timeout(Duration::from_secs(5),owner.revocation().cancelled()).await.unwrap();assert!(!removing.is_finished());
        gate.release();assert_eq!(request.await.unwrap()["ok"],false);clear(&app);
        tokio::time::timeout(Duration::from_secs(5),removing).await.unwrap().unwrap().unwrap();app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn held_metadata_sql_and_final_projection_retain_four_actual_jobs_after_caller_loss_and_shutdown() {
    for phase in ["cache_search_metadata","cache_search_sql","cache_search_projected","cache_open_projection","cache_open_projected"] {
        let (root,app,thread)=fixture(6).await;let (gate,_release)=hold(&app,phase);let mut requests=Vec::new();
        for _ in 0..JOBS {let app=app.clone();let thread=thread.clone();requests.push(tokio::spawn(async move {
            if phase.starts_with("cache_open") {open(&app,&thread,"m3",Value::Null).await} else {search(&app,&thread,"needle",0,Value::Null).await}
        }));}
        // A post-query checkpoint owns the single App DB mutex, so only its first
        // callback can enter; the other real jobs still retain their owned slots.
        gate.reached(if phase.ends_with("projected") {1} else {JOBS as usize}).await;
        for request in requests {request.abort();assert!(request.await.unwrap_err().is_cancelled());}
        assert_eq!(app.pinned.slots.available_permits(),0);assert_eq!(search(&app,&thread,"needle",0,Value::Null).await["error"]["code"],"conflict");
        let closing={let app=app.clone();tokio::spawn(async move {app.shutdown().await})};
        tokio::time::timeout(Duration::from_secs(5),app.pinned.stop.cancelled()).await.unwrap();assert!(!closing.is_finished());
        closing.abort();assert!(closing.await.unwrap_err().is_cancelled());assert!(App::open(config(&root),None).await.is_err());
        gate.release();tokio::time::timeout(Duration::from_secs(5),app.shutdown()).await.unwrap();clear(&app);
        assert_eq!(app.pinned.slots.available_permits(),JOBS as usize);
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn exact_addressed_target_requires_real_scope_but_keeps_local_echo_and_deleted_states() {
    let (_root,app,thread)=fixture(6).await;app.read(|db| {
        let chat=ch_db::conversation_rowid(db.conn(),"owner","chat")?.unwrap();
        ch_db::insert_message(db.conn(),&MessageRow {conversation_id:chat,message_id:"local:echo".into(),direction:"out".into(),delivery:Some("sending".into()),text:Some("needle local".into()),sent_at:2,..Default::default()})?;
        db.conn().execute("UPDATE message SET deleted_at=1 WHERE message_id='m3'",[]).map_err(ch_db::Error::from)?;
        db.conn().execute("UPDATE message SET is_scheduled=1 WHERE message_id='m4'",[]).map_err(ch_db::Error::from)?;Ok(())
    }).await.unwrap();
    for id in ["local:echo","m3"] {let result=open(&app,&thread,id,Value::Null).await;assert_eq!(result["ok"],true,"{result}");assert_eq!(result["value"]["target"],id);
        let message=&result["value"]["items"].as_array().unwrap().iter().find(|item|item["message"]["messageId"]==id).unwrap()["message"];
        if id=="local:echo" {assert_eq!(message["delivery"],"sending");}else {assert_eq!(message["deleted"],true);}
    }
    assert_eq!(app.request(json!({"method":"openCachedMessage","params":{"thread":thread,"messageId":"m0","limit":1}})).await["value"]["target"],"m0");
    for limit in [0,101] {assert_eq!(app.request(json!({"method":"openCachedMessage","params":{"thread":thread,"messageId":"m0","limit":limit}})).await["error"]["code"],"invalid_request");}
    for id in ["missing","m4"] {assert_eq!(open(&app,&thread,id,Value::Null).await["ok"],false);}
    let topic=Thread {topic_id:Some("b".into()),..thread.clone()};assert_eq!(open(&app,&topic,"m3",Value::Null).await["ok"],false);
    let deleted=search(&app,&thread,"is:deleted",0,Value::Null).await;assert_eq!(deleted["value"]["hits"][0]["messageId"],"m3");
    assert_eq!(open(&app,&thread,"m3",deleted["value"]["context"].clone()).await["ok"],true);app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=4)]
async fn held_old_snapshot_search_and_navigation_are_rejected_after_clear_generation_commit() {
    let (_root,app,thread)=fixture(6).await;
    let first=search(&app,&thread,"needle",0,Value::Null).await;assert_eq!(first["ok"],true);let context=first["value"]["context"].clone();let old=first["value"]["historyGeneration"].clone();
    let (gate,_release)=hold(&app,"cache_search_projected");let delayed=pending(app.clone(),thread.clone(),0,Value::Null);gate.reached(1).await;
    // The real Core writer commits while the App reader holds its old WAL
    // snapshot. A token attached to that snapshot alone cannot reject it.
    let scope=thread.clone();app.core.ingest().with_ingest(move|ingest| {let chat=ch_db::get_conversation(ingest.db().conn(),&scope.account_id,&scope.chat_id).unwrap().unwrap();ingest.db().conn().execute("UPDATE conversation_clear_state SET generation=generation+1 WHERE conversation_id=?1",[chat.id]).unwrap();}).await.unwrap();
    gate.release();assert_eq!(delayed.await.unwrap()["ok"],false,"fresh actual projection lease must reject held older generation");clear(&app);
    assert_eq!(open(&app,&thread,"m0",context).await["ok"],false,"old navigation context cannot adopt a surviving equal row");
    let current=search(&app,&thread,"needle",0,Value::Null).await;assert_eq!(current["ok"],true);assert_ne!(current["value"]["historyGeneration"],old);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn held_history_page_is_checked_under_real_projection_lease_before_adoption() {
    let (_root,app,thread)=fixture(6).await;let owner=app.core.accounts().storage_observation_for(&thread.account_id).await.unwrap();
    let page=app.history.open_cached_message_owned(&thread.chat_key(),"m0",50,&owner).await.unwrap();assert!(page.history_generation().is_some());
    let scope=thread.clone();app.core.ingest().with_ingest(move|ingest| {let chat=ch_db::get_conversation(ingest.db().conn(),&scope.account_id,&scope.chat_id).unwrap().unwrap();ingest.db().conn().execute("UPDATE conversation_clear_state SET generation=generation+1 WHERE conversation_id=?1",[chat.id]).unwrap();}).await.unwrap();
    assert!(app.project_reaction_history(page).await.is_err(),"cached owner equality alone cannot adopt held old Page generation");app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn global_search_matches_chat_filters_and_opens_only_issued_original_topics() {
    let (_root, app, first) = fixture(12).await;
    app.core.accounts().add(NewAccount::new("cache_fixture").id("other").no_start()).await.unwrap();
    let second = Thread { account_id: "other".into(), ..first.clone() };
    seed(&app, &second, 12).await;
    app.read(|db| {
        db.conn().execute("UPDATE conversation SET title='First account' WHERE account_id='owner'", []).map_err(ch_db::Error::from)?;
        db.conn().execute("UPDATE conversation SET title='Second account' WHERE account_id='other'", []).map_err(ch_db::Error::from)?;
        Ok(())
    }).await.unwrap();
    let initial = global(&app, None, "needle", 0).await;
    assert_eq!(initial["ok"], true, "{initial}");
    let hits = initial["value"]["hits"].as_array().unwrap();
    assert_eq!(hits.len(), 16);
    assert!(hits.iter().any(|hit| hit["thread"]["accountId"] == "owner"));
    assert!(hits.iter().any(|hit| hit["thread"]["accountId"] == "other"));
    assert_eq!(initial["value"]["nextOffset"], 16);
    let later = global(&app, None, "needle", 16).await;
    assert_eq!(later["value"]["hits"].as_array().unwrap().len(), 8);
    assert_eq!(later["value"]["nextOffset"], Value::Null);
    assert_eq!(global(&app, None, "needle", 1).await["error"]["code"], "invalid_request");

    let filtered = global(&app, None, "needle in:\"Second account\"", 0).await;
    assert_eq!(filtered["ok"], true, "{filtered}");
    assert_eq!(filtered["value"]["invalidFilters"], json!([]));
    let hits = filtered["value"]["hits"].as_array().unwrap();
    assert_eq!(hits.len(), 12);
    assert!(hits.iter().all(|hit| hit["chatTitle"] == "Second account"));
    let context = filtered["value"]["context"].clone();
    let topic = Thread { topic_id: Some("a".into()), ..second };
    assert_eq!(open(&app, &topic, "m0", context.clone()).await["value"]["target"], "m0");
    let wrong = Thread { account_id: "owner".into(), ..topic.clone() };
    assert_eq!(open(&app, &wrong, "m0", context.clone()).await["error"]["code"], "conflict");
    assert_eq!(open(&app, &topic, "m1", context).await["error"]["code"], "conflict");
    let scoped = global(&app, Some("owner"), "needle", 0).await;
    assert!(scoped["value"]["hits"].as_array().unwrap().iter().all(|hit| hit["thread"]["accountId"] == "owner"));
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn global_results_and_existing_tokens_cannot_cross_a_committed_clear_generation() {
    let (_root, app, thread) = fixture(6).await;
    let first = global(&app, None, "needle", 0).await;
    let context = first["value"]["context"].clone();
    assert!(context.is_string(), "{first}");
    let (gate, _release) = hold(&app, "global_search_projected");
    let worker = app.clone();
    let delayed = tokio::spawn(async move { global(&worker, None, "needle", 0).await });
    gate.reached(1).await;
    let scope = thread.clone();
    app.core.ingest().with_ingest(move |ingest| {
        let db = ingest.db().conn();
        let chat = ch_db::get_conversation(db, &scope.account_id, &scope.chat_id).unwrap().unwrap();
        db.execute("UPDATE conversation_clear_state SET generation=generation+1 WHERE conversation_id=?1", [chat.id]).unwrap();
    }).await.unwrap();
    gate.release();
    assert_eq!(delayed.await.unwrap()["error"]["code"], "conflict");
    clear(&app);
    let topic = Thread { topic_id: Some("a".into()), ..thread };
    assert_eq!(open(&app, &topic, "m0", context).await["error"]["code"], "conflict");
    app.shutdown().await;
}
