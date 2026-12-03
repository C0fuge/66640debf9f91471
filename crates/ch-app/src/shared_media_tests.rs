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
    let temp=tempfile::tempdir().unwrap();let root=temp.path().to_owned();let folder=root.join("plugins/media_fixture");
    std::fs::create_dir_all(&folder).unwrap();
    let script=Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/shared_media_plugin.py");
    std::fs::write(folder.join("plugin.json"),json!({"id":"media_fixture","name":"Media fixture","version":"0.0.1","api_version":"1.0.0",
        "entry":["python3","-B","-s",script,mode],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
    let app=Arc::new(App::open(config(&root),Some(temp)).await.unwrap());
    app.core.accounts().set_spec_defaults(SpecDefaults {ghost:true,..Default::default()});
    app.core.accounts().add(NewAccount::new("media_fixture").id("owner")).await.unwrap();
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
    app.request(json!({"method":"searchMedia","params":{"thread":thread,"kind":"document","query":null,"limit":32,"cursor":null}})).await
}
fn pending(app:Arc<App>,thread:Thread)->JoinHandle<Value> {tokio::spawn(async move{list(&app,&thread).await})}
fn trace(app:&App)->Vec<Value> {
    std::fs::read_to_string(app.core.data_dir().join("trace.jsonl")).unwrap_or_default().lines()
        .map(|line|serde_json::from_str(line).unwrap()).collect()
}
fn calls(app:&App)->Vec<Value> {trace(app).into_iter().filter(|row|row["method"]=="media.search").collect()}
async fn wait_calls(app:&App,count:usize) {
    tokio::time::timeout(Duration::from_secs(5),async {
        while calls(app).len()<count {tokio::time::sleep(Duration::from_millis(5)).await;}
    }).await.unwrap();
}
async fn release(app:&App,thread:&Thread) {
    let _:Value=app.core.host().call("media_fixture","messages.fetch_recent",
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
    fn release(&self) {*self.open.lock().unwrap_or_else(|error|error.into_inner())=true;self.release.notify_all();}
}
// Only the test owns this release guard; the callback retains the inner Arc.
struct Checkpoint {gate:Arc<Gate>}
impl std::ops::Deref for Checkpoint {
    type Target=Gate;
    fn deref(&self)->&Gate {&self.gate}
}
impl Drop for Checkpoint {fn drop(&mut self) {self.gate.release();}}
fn checkpoint(app:&App,phase:&'static str)->Checkpoint {
    let gate=Arc::new(Gate::default());let captured=gate.clone();
    *app.pinned.checkpoint.lock().unwrap()=Some(Arc::new(move|at|if at==phase {captured.hold();}));Checkpoint {gate}
}
fn clear_checkpoint(app:&App) {*app.pinned.checkpoint.lock().unwrap()=None;}

async fn search(app:&App,thread:&Thread,kind:&str,query:Value,cursor:Value)->Value {
    app.request(json!({"method":"searchMedia","params":{"thread":thread,"kind":kind,"query":query,"limit":32,"cursor":cursor}})).await
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn exact_scope_and_literal_query_project_safe_previews_without_cache_or_receipt_writes() {
    let (_root,app,thread)=fixture("good").await;let before=footprint(&app).await;let query="  Literal <query> 😀  ";
    let result=search(&app,&thread,"document",json!(query),json!("opaque-earlier")).await;
    assert_eq!(result["ok"],true,"{result}");assert_eq!(result["value"]["thread"],json!(thread));
    assert_eq!(result["value"]["kind"],"document");assert_eq!(result["value"]["query"],query);
    assert_eq!(result["value"]["nextCursor"],"opaque-next");let item=&result["value"]["items"][0];
    assert_eq!(item["messageId"],"remote-media");assert_eq!(item["topicId"],"topic");assert_eq!(item["sentAt"],"-1");
    assert_eq!(item["text"],"Literal <media> 😀");assert_eq!(item["attachment"]["bytes"],"18446744073709551615");
    assert!(item["attachment"]["width"].is_null());assert!(item["attachment"]["durationSeconds"].is_null());assert_eq!(item["attachment"]["height"],2);
    assert_eq!(item["attachment"]["hasSpoiler"],true);assert_eq!(item["entities"].as_array().unwrap().len(),1);
    assert!(item.get("rowKey").is_none());assert!(item.get("ownerContext").is_none());
    for secret in ["/fixture/private","private-hash","access_hash","thumb_path"] {assert!(!result.to_string().contains(secret));}
    assert_eq!(calls(&app)[0]["params"],json!({"account_id":"owner","chat_id":"chat","topic_id":"topic","kind":"document","query":query,"limit":32,"cursor":"opaque-earlier"}));
    for query in [Value::Null,json!("")] {
        let result=search(&app,&thread,"link",query.clone(),Value::Null).await;assert_eq!(result["ok"],true,"{result}");
        assert_eq!(result["value"]["query"],query);assert_eq!(calls(&app).last().unwrap()["params"]["query"],query);
        assert!(result["value"]["items"][0]["attachment"].is_null());assert!(result["value"]["items"][0]["mediaKind"].is_null());
    }
    let whole=Thread {topic_id:None,..thread.clone()};assert_eq!(list(&app,&whole).await["ok"],true);
    assert_eq!(footprint(&app).await,before);assert!(trace(&app).iter().any(|row|row["ghost"]==true));app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn default_and_explicit_capability_kinds_never_infer_extra_support() {
    for mode in ["good","cap-default","cap-null"] {
        let (_root,app,thread)=fixture(mode).await;
        for kind in ["photo","video","music","voice","document","link"] {assert_eq!(search(&app,&thread,kind,Value::Null,Value::Null).await["ok"],true,"{mode}/{kind}");}
        for kind in ["gif","round"] {assert_eq!(search(&app,&thread,kind,Value::Null,Value::Null).await["error"]["code"],"unsupported");}
        assert_eq!(calls(&app).len(),6);app.shutdown().await;
    }
    let (_root,app,thread)=fixture("cap-explicit").await;
    for kind in ["gif","round"] {assert_eq!(search(&app,&thread,kind,Value::Null,Value::Null).await["ok"],true);}
    assert_eq!(list(&app,&thread).await["error"]["code"],"unsupported");assert_eq!(calls(&app).len(),2);app.shutdown().await;
    for mode in ["unsupported","cap-empty","cap-malformed"] {
        let (_root,app,thread)=fixture(mode).await;assert_eq!(list(&app,&thread).await["error"]["code"],"unsupported");assert!(calls(&app).is_empty());app.shutdown().await;
    }
    let (_root,app,thread)=fixture("cap-unknown").await;assert_eq!(search(&app,&thread,"photo",Value::Null,Value::Null).await["ok"],true);
    assert_eq!(search(&app,&thread,"future",Value::Null,Value::Null).await["error"]["code"],"invalid_request");assert_eq!(calls(&app).len(),1);app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn strict_required_nullable_fields_utf8_budgets_and_scope_refuse_before_rpc() {
    let (_root,app,thread)=fixture("good").await;
    let base=json!({"method":"searchMedia","params":{"thread":thread,"kind":"document","query":null,"limit":32,"cursor":null}});
    for key in ["query","cursor"] {let mut bad=base.clone();bad["params"].as_object_mut().unwrap().remove(key);assert_eq!(app.request(bad).await["ok"],false);}
    for (key,value) in [("query",json!("😀".repeat(2049))),("cursor",json!("")),("cursor",json!("😀".repeat(1025))),("limit",json!(0)),("limit",json!(101)),("kind",json!("future")),("path",json!("/fixture/forbidden"))] {
        let mut bad=base.clone();bad["params"][key]=value;assert_eq!(app.request(bad).await["error"]["code"],"invalid_request","{key}");
    }
    let missing=Thread {chat_id:"foreign".into(),..thread};assert_eq!(list(&app,&missing).await["ok"],false);assert!(calls(&app).is_empty());app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn foreign_duplicate_oversized_and_malformed_results_never_become_empty_success() {
    for mode in ["foreign-chat","foreign-topic","invalid-id","duplicate","oversized","malformed","invalid-cursor","unknown-direction"] {
        let (_root,app,thread)=fixture(mode).await;let before=footprint(&app).await;let result=list(&app,&thread).await;
        assert_eq!(result["ok"],false,"{mode}: {result}");assert!(result.get("value").is_none());assert!(result["error"].get("outcomeUnknown").is_none());
        assert_eq!(footprint(&app).await,before);app.shutdown().await;
    }
    for (mode,cursor) in [("empty",json!("opaque-next")),("end",Value::Null)] {
        let (_root,app,thread)=fixture(mode).await;let result=list(&app,&thread).await;assert_eq!(result["ok"],true,"{result}");
        assert_eq!(result["value"]["items"],json!([]));assert_eq!(result["value"]["nextCursor"],cursor);app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn original_equal_timestamp_owner_cannot_adopt_received_media_reply() {
    let (_root,app,thread)=fixture("good").await;let old=app.core.accounts().storage_observation_for("owner").await.unwrap();let created=old.owner().created_at;
    let gate=checkpoint(&app,"media_reply");let request=pending(app.clone(),thread.clone());gate.reached().await;
    tokio::time::timeout(Duration::from_secs(5),app.core.accounts().remove("owner")).await.unwrap().unwrap();
    app.core.accounts().add(NewAccount::new("media_fixture").id("owner")).await.unwrap();
    app.read(move|db| {db.conn().execute("UPDATE account SET created_at=?1 WHERE account_id='owner'",[created]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap();
    let fresh=app.core.accounts().storage_observation_for("owner").await.unwrap();assert_ne!(old,fresh);assert_eq!(old.owner().created_at,fresh.owner().created_at);
    // A valid same-metadata destination must already exist when the old reply
    // is rejected, so Missing cannot substitute for the original-owner guard.
    tokio::time::timeout(Duration::from_secs(5),seed(&app,&thread)).await.unwrap();
    gate.release();assert_eq!(request.await.unwrap()["ok"],false);clear_checkpoint(&app);
    let result=list(&app,&thread).await;assert_eq!(result["ok"],true,"{result}");app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn received_media_reply_cannot_adopt_a_stopped_and_restarted_run() {
    // Genuine lifecycle restart is independent from deliberate persisted-birth
    // mutation: that mutation must not authorize a new logical lifecycle owner.
    let (_root,app,thread)=fixture("good").await;
    let gate=checkpoint(&app,"media_reply");let request=pending(app.clone(),thread.clone());gate.reached().await;
    tokio::time::timeout(Duration::from_secs(5),app.core.host().stop_account("media_fixture","owner")).await.unwrap().unwrap();
    tokio::time::timeout(Duration::from_secs(5),app.core.accounts().start("owner")).await.unwrap().unwrap();
    gate.release();assert_eq!(request.await.unwrap()["ok"],false);clear_checkpoint(&app);
    let result=list(&app,&thread).await;assert_eq!(result["ok"],true,"{result}");app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn exact_original_chat_and_topic_identity_are_rechecked_after_rpc() {
    for change in ["UPDATE conversation SET created_at=2 WHERE chat_id='chat'","UPDATE topic SET created_at=2 WHERE topic_id='topic'","UPDATE conversation SET kind='channel' WHERE chat_id='chat'"] {
        let (_root,app,thread)=fixture("good").await;let gate=checkpoint(&app,"media_reply");let request=pending(app.clone(),thread);gate.reached().await;
        app.read(move|db| {db.conn().execute(change,[]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap();
        gate.release();assert_eq!(request.await.unwrap()["ok"],false);clear_checkpoint(&app);app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn four_actual_media_jobs_keep_shared_pinned_profile_capacity_after_caller_loss() {
    let (_root,app,thread)=fixture("hold").await;let before=footprint(&app).await;let mut requests=Vec::new();
    for _ in 0..JOBS {requests.push(pending(app.clone(),thread.clone()));}wait_calls(&app,JOBS as usize).await;
    for request in requests {request.abort();let _=request.await;}
    assert_eq!(app.pinned.slots.available_permits(),0);assert_eq!(list(&app,&thread).await["error"]["code"],"conflict");
    assert_eq!(app.request(json!({"method":"getOwnProfile","params":{"accountId":"owner"}})).await["error"]["code"],"conflict");
    assert_eq!(app.request(json!({"method":"listPinnedMessages","params":{"thread":thread,"limit":32,"cursor":null}})).await["error"]["code"],"conflict");
    release(&app,&thread).await;tokio::time::timeout(Duration::from_secs(5),async {while app.pinned.slots.available_permits()!=JOBS as usize {tokio::time::sleep(Duration::from_millis(5)).await;}}).await.unwrap();
    assert_eq!(footprint(&app).await,before);app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_media_projection_retains_original_storage_lease_until_revoked_worker_settles() {
    let (_root,app,thread)=fixture("good").await;let old=app.core.accounts().storage_observation_for("owner").await.unwrap();
    let gate=checkpoint(&app,"media_projected");let request=pending(app.clone(),thread);gate.reached().await;
    let removing={let app=app.clone();tokio::spawn(async move{app.core.accounts().remove("owner").await})};
    tokio::time::timeout(Duration::from_secs(5),old.revocation().cancelled()).await.unwrap();assert!(!removing.is_finished());
    gate.release();assert_eq!(request.await.unwrap()["ok"],false);removing.await.unwrap().unwrap();clear_checkpoint(&app);app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn cancelled_shutdown_waiter_cannot_release_actual_blocked_media_projection() {
    let (root,app,thread)=fixture("good").await;let gate=checkpoint(&app,"media_projected");let request=pending(app.clone(),thread);gate.reached().await;
    let closing={let app=app.clone();tokio::spawn(async move{app.shutdown().await})};tokio::time::timeout(Duration::from_secs(5),app.pinned.stop.cancelled()).await.unwrap();
    assert_eq!(app.pinned.slots.available_permits(),JOBS as usize-1);assert!(!closing.is_finished());closing.abort();let _=closing.await;
    assert!(App::open(config(&root),None).await.is_err());let second={let app=app.clone();tokio::spawn(async move{app.shutdown().await})};assert!(!second.is_finished());
    gate.release();assert_eq!(request.await.unwrap()["ok"],false);second.await.unwrap();assert_eq!(app.pinned.slots.available_permits(),JOBS as usize);
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn shutdown_waits_for_native_media_reply_even_when_cancel_is_ignored() {
    let (_root,app,thread)=fixture("hold-ignore-cancel").await;let request=pending(app.clone(),thread.clone());wait_calls(&app,1).await;
    let closing={let app=app.clone();tokio::spawn(async move{app.shutdown().await})};
    tokio::time::timeout(Duration::from_secs(5),async {while !trace(&app).iter().any(|row|row.get("cancel").is_some()) {tokio::time::sleep(Duration::from_millis(5)).await;}}).await.unwrap();
    assert!(!closing.is_finished());assert!(!request.is_finished());assert_eq!(app.pinned.slots.available_permits(),JOBS as usize-1);
    release(&app,&thread).await;assert_eq!(request.await.unwrap()["ok"],false);closing.await.unwrap();assert_eq!(app.pinned.slots.available_permits(),JOBS as usize);
}

#[tokio::test(flavor="multi_thread",worker_threads=4)]
async fn held_shared_media_snapshot_is_rejected_after_clear_generation_before_preview_adoption() {
    let (_root,app,thread)=fixture("good").await;let gate=checkpoint(&app,"media_projected");let request=pending(app.clone(),thread.clone());gate.reached().await;
    let scope=thread.clone();app.core.ingest().with_ingest(move|ingest| {let chat=ch_db::get_conversation(ingest.db().conn(),&scope.account_id,&scope.chat_id).unwrap().unwrap();ingest.db().conn().execute("UPDATE conversation_clear_state SET generation=generation+1 WHERE conversation_id=?1",[chat.id]).unwrap();}).await.unwrap();
    gate.release();assert_eq!(request.await.unwrap()["ok"],false);clear_checkpoint(&app);assert_eq!(list(&app,&thread).await["ok"],true);app.shutdown().await;
}
