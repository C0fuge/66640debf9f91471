use super::*;
use crate::App;
use ch_core::{host::MemorySecretStore,runtime::{CoreConfig,NewAccount,SpecDefaults}};
use std::{path::{Path,PathBuf},sync::{Condvar,atomic::{AtomicUsize,Ordering}},time::Duration};
use tokio::sync::Notify;

fn config(root:&Path)->CoreConfig {
    let mut config=CoreConfig::new(root,Arc::new(MemorySecretStore::new()));
    config.host.env.insert("CH_PINNED_TRACE".into(),root.join("trace.jsonl").to_string_lossy().into_owned());
    config.host.env.insert("CH_DATA_DIR".into(),root.to_string_lossy().into_owned());
    for key in ["HOME","XDG_CONFIG_HOME","XDG_DATA_HOME","XDG_STATE_HOME","XDG_CACHE_HOME","XDG_RUNTIME_DIR"] {
        let path=root.join(key);std::fs::create_dir_all(&path).unwrap();
        config.host.env.insert(key.into(),path.to_string_lossy().into_owned());
    }config
}
async fn fixture(mode:&str)->(PathBuf,Arc<App>,Thread) {
    let temp=tempfile::tempdir().unwrap();let root=temp.path().to_owned();let folder=root.join("plugins/pinned_fixture");
    std::fs::create_dir_all(&folder).unwrap();
    let script=Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/pinned_plugin.py");
    std::fs::write(folder.join("plugin.json"),json!({"id":"pinned_fixture","name":"Pinned fixture","version":"0.0.1","api_version":"1.0.0",
        "entry":["python3","-B","-s",script,mode],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
    let app=Arc::new(App::open(config(&root),Some(temp)).await.unwrap());
    app.core.accounts().set_spec_defaults(SpecDefaults {ghost:true,..Default::default()});
    app.core.accounts().add(NewAccount::new("pinned_fixture").id("owner")).await.unwrap();
    let thread=Thread {account_id:"owner".into(),chat_id:"chat".into(),topic_id:Some("topic".into())};seed(&app,&thread).await;
    (root,app,thread)
}
async fn seed(app:&App,thread:&Thread) {
    let thread=thread.clone();app.read(move|db| {
        let chat=ch_db::insert_conversation(db.conn(),&ConversationRow {account_id:thread.account_id,chat_id:thread.chat_id,
            kind:"group".into(),created_at:1,can_post:Some(false),..Default::default()})?;
        ch_db::insert_topic(db.conn(),&TopicRow {conversation_id:chat,topic_id:"topic".into(),title:"Closed topic".into(),closed:true,created_at:1,..Default::default()})?;
        Ok(())
    }).await.unwrap();
}
async fn list(app:&App,thread:&Thread)->Value {
    app.request(json!({"method":"listPinnedMessages","params":{"thread":thread,"limit":32,"cursor":null}})).await
}
fn pending(app:Arc<App>,thread:Thread)->JoinHandle<Value> {tokio::spawn(async move{list(&app,&thread).await})}
fn trace(app:&App)->Vec<Value> {
    std::fs::read_to_string(app.core.data_dir().join("trace.jsonl")).unwrap_or_default().lines()
        .map(|line|serde_json::from_str(line).unwrap()).collect()
}
fn calls(app:&App)->Vec<Value> {trace(app).into_iter().filter(|row|row["method"]=="pins.list").collect()}
async fn wait_calls(app:&App,count:usize) {
    tokio::time::timeout(Duration::from_secs(5),async {
        while calls(app).len()<count {tokio::time::sleep(Duration::from_millis(5)).await;}
    }).await.unwrap();
}
async fn release(app:&App,thread:&Thread) {
    let _:Value=app.core.host().call("pinned_fixture","messages.fetch_recent",
        &json!({"account_id":thread.account_id,"chat_id":"fixture-release","limit":1})).await.unwrap();
}
async fn footprint(app:&App)->Vec<i64> {
    app.read(|db| {
        let mut values=Vec::new();
        for table in ["message","outbox","media_file","message_version"] {
            values.push(db.conn().query_row(&format!("SELECT count(*) FROM {table}"),[],|row|row.get(0)).map_err(ch_db::Error::from)?);
        }
        values.push(db.conn().query_row("SELECT total_changes()",[],|row|row.get(0)).map_err(ch_db::Error::from)?);Ok(values)
    }).await.unwrap()
}
#[derive(Default)]
struct Gate {reached:Notify,count:AtomicUsize,open:Mutex<bool>,release:Condvar}
impl Gate {
    fn hold(&self) {
        self.count.fetch_add(1,Ordering::SeqCst);self.reached.notify_waiters();
        let mut open=self.open.lock().unwrap();while !*open {open=self.release.wait(open).unwrap();}
    }
    async fn reached(&self) {
        tokio::time::timeout(Duration::from_secs(5),async {
            loop {let notify=self.reached.notified();if self.count.load(Ordering::SeqCst)>0 {break;}notify.await;}
        }).await.unwrap();
    }
    fn release(&self) {*self.open.lock().unwrap()=true;self.release.notify_all();}
}
fn checkpoint(app:&App,phase:&'static str)->Arc<Gate> {
    let gate=Arc::new(Gate::default());let captured=gate.clone();
    *app.pinned.checkpoint.lock().unwrap()=Some(Arc::new(move|at|if at==phase {captured.hold();}));gate
}
fn clear_checkpoint(app:&App) {*app.pinned.checkpoint.lock().unwrap()=None;}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn exact_pinned_scope_projects_safe_metadata_under_ghost_without_cache_or_receipt_writes() {
    let (_root,app,thread)=fixture("good").await;let before=footprint(&app).await;
    let result=app.request(json!({"method":"listPinnedMessages","params":{"thread":thread,"limit":32,"cursor":"opaque-earlier"}})).await;
    assert_eq!(result["ok"],true,"{result}");assert_eq!(result["value"]["thread"],json!(thread));
    assert_eq!(result["value"]["nextCursor"],"opaque-next");let item=&result["value"]["items"][0];
    assert_eq!(item["messageId"],"remote-pin");assert_eq!(item["topicId"],"topic");
    assert_eq!(item["text"],"Literal <pin> 😀");assert_eq!(item["sentAt"],"1793491200000");
    assert_eq!(item["attachment"]["bytes"],"9007199254740993");assert_eq!(item["attachment"]["height"],2);
    assert!(item["attachment"]["width"].is_null());assert!(item["attachment"]["durationSeconds"].is_null());
    assert_eq!(item["attachment"]["name"],"<fixture>.txt");assert!(item.get("rowKey").is_none());
    assert!(item.get("ownerContext").is_none());assert!(!result.to_string().contains("/fixture/private"));
    assert_eq!(calls(&app).len(),1);assert_eq!(calls(&app)[0]["params"],json!({"account_id":"owner","chat_id":"chat","topic_id":"topic","limit":32,"cursor":"opaque-earlier"}));
    assert!(trace(&app).iter().any(|row|row["ghost"]==true));assert_eq!(footprint(&app).await,before);
    app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn malformed_foreign_and_oversized_pages_refuse_without_fabricated_empty_or_cache_writes() {
    for mode in ["foreign-chat","foreign-topic","invalid-id","duplicate","oversized","malformed","invalid-cursor","unknown-direction"] {
        let (_root,app,thread)=fixture(mode).await;let before=footprint(&app).await;
        let result=list(&app,&thread).await;assert_eq!(result["ok"],false,"{mode}: {result}");
        assert!(result.get("value").is_none());assert!(result["error"].get("outcomeUnknown").is_none());
        assert_eq!(calls(&app).len(),1);assert_eq!(footprint(&app).await,before);app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn invalid_inputs_and_missing_capability_never_reach_a_pinned_rpc() {
    let (_root,app,thread)=fixture("unsupported").await;
    assert_eq!(list(&app,&thread).await["error"]["code"],"unsupported");assert!(calls(&app).is_empty());app.shutdown().await;
    let (_root,app,thread)=fixture("good").await;
    for (limit,cursor) in [(0,Value::Null),(101,Value::Null),(32,json!("")),(32,json!("x".repeat(4097)))] {
        assert_eq!(app.request(json!({"method":"listPinnedMessages","params":{"thread":thread,"limit":limit,"cursor":cursor}})).await["error"]["code"],"invalid_request");
    }
    let bad=Thread {account_id:"".into(),..thread.clone()};assert_eq!(list(&app,&bad).await["error"]["code"],"invalid_request");
    assert!(calls(&app).is_empty());app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn four_actual_pending_reads_keep_slots_after_caller_loss_until_real_completion() {
    let (_root,app,thread)=fixture("hold").await;let before=footprint(&app).await;
    let mut requests=Vec::new();for _ in 0..JOBS {requests.push(pending(app.clone(),thread.clone()));}
    wait_calls(&app,JOBS as usize).await;
    for request in requests {request.abort();let _=request.await;}
    assert_eq!(app.pinned.slots.available_permits(),0);assert_eq!(list(&app,&thread).await["error"]["code"],"conflict");
    release(&app,&thread).await;
    tokio::time::timeout(Duration::from_secs(5),async {
        while app.pinned.slots.available_permits()!=JOBS as usize {tokio::time::sleep(Duration::from_millis(5)).await;}
    }).await.unwrap();
    assert_eq!(footprint(&app).await,before);app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn a_completed_old_reply_cannot_adopt_equal_timestamp_replacement_owner() {
    let (_root,app,thread)=fixture("good").await;
    let old=app.core.accounts().storage_observation_for(&thread.account_id).await.unwrap();let created=old.owner().created_at;
    let gate=checkpoint(&app,"reply");let request=pending(app.clone(),thread.clone());gate.reached().await;
    // The RPC reply is real and already received; no storage lease crosses this point.
    tokio::time::timeout(Duration::from_secs(5),app.core.accounts().remove(&thread.account_id)).await.unwrap().unwrap();
    app.core.accounts().add(NewAccount::new("pinned_fixture").id(&thread.account_id)).await.unwrap();
    let id=thread.account_id.clone();app.read(move|db| {
        db.conn().execute("UPDATE account SET created_at=?1 WHERE account_id=?2",(created,id)).map_err(ch_db::Error::from)?;Ok(())
    }).await.unwrap();seed(&app,&thread).await;
    let fresh=app.core.accounts().storage_observation_for(&thread.account_id).await.unwrap();
    assert_eq!(old.owner().created_at,fresh.owner().created_at);assert_ne!(old,fresh);assert!(old.is_revoked());
    gate.release();assert_eq!(request.await.unwrap()["ok"],false);clear_checkpoint(&app);
    assert_eq!(footprint(&app).await[..4],[0,0,0,0]);app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn account_stop_restart_invalidates_an_already_received_old_run_reply() {
    let (_root,app,thread)=fixture("good").await;let gate=checkpoint(&app,"reply");
    let request=pending(app.clone(),thread.clone());gate.reached().await;
    app.core.host().stop_account("pinned_fixture",&thread.account_id).await.unwrap();
    app.core.accounts().start(&thread.account_id).await.unwrap();gate.release();
    assert_eq!(request.await.unwrap()["ok"],false);clear_checkpoint(&app);
    assert_eq!(list(&app,&thread).await["ok"],true);app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn projection_rechecks_destination_and_actual_owner_revocation_before_return() {
    let (_root,app,thread)=fixture("good").await;let gate=checkpoint(&app,"projection");
    let request=pending(app.clone(),thread.clone());gate.reached().await;
    app.core.open_db().unwrap().conn().execute("UPDATE conversation SET created_at=created_at+1",[]).unwrap();
    gate.release();assert_eq!(request.await.unwrap()["ok"],false);clear_checkpoint(&app);app.shutdown().await;
    let (_root,app,thread)=fixture("good").await;let old=app.core.accounts().storage_observation_for(&thread.account_id).await.unwrap();
    let gate=checkpoint(&app,"projected");let request=pending(app.clone(),thread.clone());gate.reached().await;
    let removing={let app=app.clone();let id=thread.account_id.clone();tokio::spawn(async move{app.core.accounts().remove(&id).await})};
    tokio::time::timeout(Duration::from_secs(5),old.revocation().cancelled()).await.unwrap();
    assert!(!removing.is_finished(),"the actual projection worker retains the original read lease");
    gate.release();assert_eq!(request.await.unwrap()["ok"],false);removing.await.unwrap().unwrap();clear_checkpoint(&app);app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn cancelled_shutdown_waiter_cannot_release_a_real_blocked_projection_job() {
    let (root,app,thread)=fixture("good").await;let gate=checkpoint(&app,"projected");
    let request=pending(app.clone(),thread);gate.reached().await;
    let closing={let app=app.clone();tokio::spawn(async move{app.shutdown().await})};
    tokio::time::timeout(Duration::from_secs(5),app.pinned.stop.cancelled()).await.unwrap();
    assert_eq!(app.pinned.slots.available_permits(),JOBS as usize-1);assert!(!closing.is_finished());
    closing.abort();let _=closing.await;assert!(App::open(config(&root),None).await.is_err());
    let second={let app=app.clone();tokio::spawn(async move{app.shutdown().await})};
    assert!(!second.is_finished());gate.release();assert_eq!(request.await.unwrap()["ok"],false);
    second.await.unwrap();assert_eq!(app.pinned.slots.available_permits(),JOBS as usize);
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn shutdown_retains_the_actual_rpc_permit_when_the_native_peer_ignores_cancel() {
    let (_root,app,thread)=fixture("hold-ignore-cancel").await;
    let request=pending(app.clone(),thread.clone());wait_calls(&app,1).await;
    let shutting={let app=app.clone();tokio::spawn(async move{app.shutdown().await})};
    tokio::time::timeout(Duration::from_secs(5),async {
        while !trace(&app).iter().any(|row|row.get("cancel").is_some()) {tokio::time::sleep(Duration::from_millis(5)).await;}
    }).await.unwrap();
    assert!(!shutting.is_finished(),"sending cancellation did not settle the original native call");
    assert!(!request.is_finished());assert_eq!(app.pinned.slots.available_permits(),JOBS as usize-1);
    release(&app,&thread).await;
    assert_eq!(request.await.unwrap()["ok"],false);shutting.await.unwrap();
    assert_eq!(app.pinned.slots.available_permits(),JOBS as usize);
}

#[tokio::test(flavor="multi_thread",worker_threads=4)]
async fn held_pin_projection_snapshot_cannot_adopt_after_committed_history_generation() {
    let (_root,app,thread)=fixture("good").await;let gate=checkpoint(&app,"projected");let request=pending(app.clone(),thread.clone());gate.reached().await;
    let scope=thread.clone();app.core.ingest().with_ingest(move|ingest| {let chat=ch_db::get_conversation(ingest.db().conn(),&scope.account_id,&scope.chat_id).unwrap().unwrap();ingest.db().conn().execute("UPDATE conversation_clear_state SET generation=generation+1 WHERE conversation_id=?1",[chat.id]).unwrap();}).await.unwrap();
    gate.release();assert_eq!(request.await.unwrap()["ok"],false);clear_checkpoint(&app);assert_eq!(list(&app,&thread).await["ok"],true);app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn edit_history_is_paged_locally_for_the_exact_original_row() {
    let (_root, app, thread) = fixture("good").await;
    let scope = thread.clone();
    let row = app.core.ingest().with_ingest(move |ingest| {
        let db = ingest.db().conn();
        let conversation = ch_db::conversation_rowid(db, &scope.account_id, &scope.chat_id).unwrap().unwrap();
        let mut message = ch_db::types::MessageRow {
            conversation_id: conversation, topic_id: scope.topic_id, message_id: "edited".into(),
            direction: "in".into(), sent_at: 1, text: Some("current".into()), edited: true,
            ..Default::default()
        };
        message.id = ch_db::insert_message(db, &message).unwrap();
        for at in 1..=17 {
            message.text = Some(format!("old {at}"));
            ch_db::insert_message_version(db, &message, at).unwrap();
        }
        message.id
    }).await.unwrap();
    let owner = app.core.accounts().storage_observation_for(&thread.account_id).await.unwrap();
    let context = app.text_admissions.replies.register(owner).unwrap();
    let selection = json!({"messageId":"edited","rowKey":row.to_string(),"ownerContext":context});
    let request = |selection: Value, before: Value| json!({"method":"listMessageEditHistory","params":{
        "thread":thread,"selection":selection,"before":before,
    }});
    let first = app.request(request(selection.clone(), Value::Null)).await;
    assert_eq!(first["ok"], true, "{first}");
    assert_eq!(first["value"]["currentText"], "current");
    assert_eq!(first["value"]["entries"].as_array().unwrap().len(), 16);
    assert_eq!(first["value"]["entries"][0]["text"], "old 17");
    let second = app.request(request(selection.clone(), first["value"]["nextBefore"].clone())).await;
    assert_eq!(second["value"]["entries"].as_array().unwrap().len(), 1);
    assert_eq!(second["value"]["entries"][0]["text"], "old 1");
    assert!(second["value"]["nextBefore"].is_null());
    let mut invalid = selection;
    invalid["rowKey"] = json!((row + 1).to_string());
    assert_eq!(app.request(request(invalid, Value::Null)).await["ok"], false);
    assert!(trace(&app).iter().all(|call| call["method"] != "messages.get"));
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn server_date_sample_never_ingests_or_exposes_authority_and_checks_scope() {
    for mode in ["sample-original", "sample-boundary", "sample-foreign", "unsupported"] {
        let (_root, app, mut thread) = fixture(mode).await;
        thread.topic_id = None;
        let before = footprint(&app).await;
        let before_at = "2026-11-02T00:00:00.000Z";
        let request = json!({"method":"sampleHistoryBefore","params":{"thread":thread,"beforeAt":before_at}});
        let result = app.request(request).await;
        let calls: Vec<_> = trace(&app).into_iter().filter(|row| row["method"] == "history.sample_before").collect();
        if mode == "unsupported" {
            assert!(calls.is_empty());
            assert_eq!(result["error"]["code"], "unsupported", "{result}");
        } else {
            assert_eq!(calls.len(), 1);
            assert_eq!(calls[0]["params"], json!({
                "account_id":"owner", "chat_id":"chat", "before_at":before_at, "limit":100,
            }));
        }
        if mode == "sample-original" {
            assert_eq!(result["ok"], true, "{result}");
            assert_eq!(result["value"]["beforeAt"], before_at);
            assert_eq!(result["value"]["thread"], json!(thread));
            assert_eq!(result["value"]["items"], json!([{
                "messageId":"remote-pin", "sentAt":"1793491200000", "text":"Literal <pin> 😀",
                "senderName":"Remote sender", "hasAttachment":true,
            }]));
            assert!(result["value"].get("cursor").is_none());
        } else {
            assert_eq!(result["ok"], false, "{mode}: {result}");
            assert!(result.get("value").is_none());
        }
        assert_eq!(footprint(&app).await, before);
        app.shutdown().await;
    }
}
