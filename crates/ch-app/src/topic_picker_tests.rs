use super::*;
use crate::App;
use ch_core::{host::MemorySecretStore,runtime::{CoreConfig,NewAccount,SpecDefaults}};
use std::{path::{Path,PathBuf},sync::{Condvar,atomic::{AtomicUsize,Ordering}},time::Duration};
use tokio::sync::Notify;

fn config(root:&Path)->CoreConfig {
    let mut config=CoreConfig::new(root,Arc::new(MemorySecretStore::new()));
    config.host.env.insert("CH_TOPIC_TRACE".into(),root.join("trace.jsonl").to_string_lossy().into_owned());
    config.host.env.insert("CH_DATA_DIR".into(),root.to_string_lossy().into_owned());
    for key in ["HOME","XDG_CONFIG_HOME","XDG_DATA_HOME","XDG_STATE_HOME","XDG_CACHE_HOME","XDG_RUNTIME_DIR"] {
        let path=root.join(key);std::fs::create_dir_all(&path).unwrap();
        config.host.env.insert(key.into(),path.to_string_lossy().into_owned());
    }config
}
async fn fixture(mode:&str)->(PathBuf,Arc<App>,Thread) {
    let temp=tempfile::tempdir().unwrap();let root=temp.path().to_owned();let folder=root.join("plugins/topic_fixture");
    std::fs::create_dir_all(&folder).unwrap();
    let script=Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/topic_picker_plugin.py");
    std::fs::write(folder.join("plugin.json"),json!({"id":"topic_fixture","name":"Topic fixture","version":"0.0.1","api_version":"1.0.0",
        "entry":["python3","-B","-s",script,mode],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
    let app=Arc::new(App::open(config(&root),Some(temp)).await.unwrap());
    app.core.accounts().set_spec_defaults(SpecDefaults {ghost:true,..Default::default()});
    app.core.accounts().add(NewAccount::new("topic_fixture").id("owner")).await.unwrap();
    let thread=Thread {account_id:"owner".into(),chat_id:"chat".into(),topic_id:None};seed(&app,&thread).await;
    (root,app,thread)
}
async fn seed(app:&App,thread:&Thread) {
    let thread=thread.clone();app.read(move|db| {
        let chat=ch_db::insert_conversation(db.conn(),&ConversationRow {account_id:thread.account_id,chat_id:thread.chat_id,
            kind:"group".into(),created_at:1,is_forum:Some(true),can_post:None,..Default::default()})?;
        ch_db::insert_topic(db.conn(),&TopicRow {conversation_id:chat,topic_id:"unseen".into(),title:"Unseen stays".into(),created_at:1,..Default::default()})?;
        ch_db::insert_topic(db.conn(),&TopicRow {conversation_id:chat,topic_id:"remote".into(),title:"Cached old".into(),unread_count:9,created_at:1,..Default::default()})?;
        ch_db::set_draft(db.conn(),&ch_db::DraftRow {conversation_id:chat,topic_id:"remote".into(),text:"Local draft stays".into(),updated_at:1,..Default::default()})?;
        ch_db::insert_message(db.conn(),&ch_db::MessageRow {conversation_id:chat,message_id:"stored-message".into(),topic_id:Some("remote".into()),direction:"in".into(),sent_at:1,..Default::default()})?;
        Ok(())
    }).await.unwrap();
}
async fn list(app:&App,thread:&Thread)->Value {
    app.request(json!({"method":"listChatTopics","params":{"thread":thread,"source":"remote","limit":32,"cursor":null}})).await
}
fn pending(app:Arc<App>,thread:Thread)->JoinHandle<Value> {tokio::spawn(async move{list(&app,&thread).await})}
fn trace(app:&App)->Vec<Value> {
    std::fs::read_to_string(app.core.data_dir().join("trace.jsonl")).unwrap_or_default().lines()
        .map(|line|serde_json::from_str(line).unwrap()).collect()
}
fn calls(app:&App)->Vec<Value> {trace(app).into_iter().filter(|row|row["method"]=="topics.list").collect()}
async fn wait_calls(app:&App,count:usize) {
    tokio::time::timeout(Duration::from_secs(5),async {
        while calls(app).len()<count {tokio::time::sleep(Duration::from_millis(5)).await;}
    }).await.unwrap();
}
async fn release(app:&App,thread:&Thread) {
    let _:Value=app.core.host().call("topic_fixture","messages.fetch_recent",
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

async fn cache(app:&App,thread:&Thread,limit:u32,cursor:Value)->Value {
    app.request(json!({"method":"listChatTopics","params":{"thread":thread,"source":"cache","limit":limit,"cursor":cursor}})).await
}
async fn get(app:&App,thread:&Thread,id:&str)->Value {
    let thread=Thread {topic_id:Some(id.into()),..thread.clone()};
    app.request(json!({"method":"getChatTopic","params":{"thread":thread}})).await
}
async fn titles(app:&App)->Vec<String> {app.read(|db| {
    let chat=ch_db::conversation_rowid(db.conn(),"owner","chat")?.unwrap();
    Ok(ch_db::list_topics(db.conn(),chat)?.into_iter().map(|row|row.title).collect())
}).await.unwrap()}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn cache_and_addressed_metadata_work_offline_disabled_without_capability_or_rpc() {
    let (_root,app,thread)=fixture("unsupported").await;
    app.core.accounts().set_enabled("owner",false).await.unwrap();let before=footprint(&app).await;
    let result=cache(&app,&thread,32,Value::Null).await;assert_eq!(result["ok"],true,"{result}");assert_eq!(result["value"]["source"],"cache");
    assert_eq!(result["value"]["items"].as_array().unwrap().len(),2);
    let result=get(&app,&thread,"remote").await;assert_eq!(result["ok"],true,"{result}");let row=&result["value"];
    assert_eq!(row["thread"]["topicId"],"remote");assert_eq!(row["unreadCount"],"9");assert_eq!(row["closed"],false);
    for field in ["iconEmoji","iconCustomEmojiId","iconColor","lastMessageAt","lastMessagePreview"] {assert!(row.get(field).unwrap().is_null());}
    assert_eq!(row.as_object().unwrap().len(),14);assert!(row.get("draft").is_none());assert!(row.get("ownerContext").is_none());
    assert_eq!(get(&app,&thread,"missing").await["ok"],false);assert!(calls(&app).is_empty());assert_eq!(footprint(&app).await,before);
    let chats=app.request(json!({"method":"listChats","params":{"accountId":"owner","archived":null}})).await;
    assert_eq!(chats["value"][0]["isForum"],true);assert!(chats["value"][0]["canPost"].is_null());app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn bounded_keyset_cache_order_is_pinned_newest_then_null_with_row_ties() {
    let (_root,app,thread)=fixture("good").await;
    app.read(|db| {
        let chat=ch_db::conversation_rowid(db.conn(),"owner","chat")?.unwrap();
        for (id,pinned,at) in [("p-old",true,Some(-1)),("p-new",true,Some(10)),("p-null",true,None),("new-a",false,Some(10)),("new-b",false,Some(10)),("old",false,Some(-1))] {
            ch_db::insert_topic(db.conn(),&TopicRow {conversation_id:chat,topic_id:id.into(),title:id.into(),pinned,last_message_at:at,created_at:1,..Default::default()})?;
        }Ok(())
    }).await.unwrap();
    let mut cursor=Value::Null;let mut ids=Vec::new();
    loop {
        let page=cache(&app,&thread,2,cursor).await;assert_eq!(page["ok"],true,"{page}");let rows=page["value"]["items"].as_array().unwrap();assert!(rows.len()<=2);
        ids.extend(rows.iter().map(|row|row["thread"]["topicId"].as_str().unwrap().to_owned()));cursor=page["value"]["nextCursor"].clone();if cursor.is_null() {break;}
    }
    assert_eq!(ids,["p-new","p-old","p-null","new-a","new-b","old","unseen","remote"]);assert!(calls(&app).is_empty());
    app.read(|db| {let chat=ch_db::conversation_rowid(db.conn(),"owner","chat")?.unwrap();assert!(ch_db::list_topics_page(db.conn(),chat,None,0).is_err());assert!(ch_db::list_topics_page(db.conn(),chat,None,102).is_err());Ok(())}).await.unwrap();app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn native_partial_page_materializes_actual_cached_topics_without_drafts_ext_or_unseen_loss() {
    let (_root,app,thread)=fixture("good").await;let result=list(&app,&thread).await;assert_eq!(result["ok"],true,"{result}");let row=&result["value"]["items"][0];
    assert_eq!(row["title"],"Literal <topic> 😀");assert_eq!(row["thread"]["topicId"],"remote");assert_eq!(row["unreadCount"],"9223372036854775807");assert_eq!(row["closed"],true);
    assert_eq!(row["lastMessageAt"],"-1");assert_eq!(row["iconColor"],1193046);assert_eq!(get(&app,&thread,"remote").await["value"],*row);
    assert!(titles(&app).await.contains(&"Unseen stays".to_owned()));
    for secret in ["draft","private","hash","rowKey","ownerContext","ext"] {assert!(!row.to_string().contains(secret));}
    assert_eq!(calls(&app)[0]["params"],json!({"account_id":"owner","chat_id":"chat","limit":32}));
    let cursor=&result["value"]["nextCursor"];assert_ne!(cursor,"native-next");
    let next=app.request(json!({"method":"listChatTopics","params":{"thread":thread,"source":"remote","limit":32,"cursor":cursor}})).await;
    assert_eq!(next["ok"],true,"{next}");assert_eq!(next["value"]["items"][0]["thread"]["topicId"],"last");assert!(next["value"]["nextCursor"].is_null());
    assert_eq!(calls(&app)[1]["params"]["cursor"],"native-next");
    app.read(|db| {let chat=ch_db::conversation_rowid(db.conn(),"owner","chat")?.unwrap();
        assert_eq!(ch_db::get_draft(db.conn(),chat,"remote")?.unwrap().text,"Local draft stays");
        assert!(ch_db::get_draft(db.conn(),chat,"last")?.is_none());assert!(ch_db::get_topic(db.conn(),chat,"remote")?.unwrap().ext.is_none());Ok(())}).await.unwrap();
    let topic=Thread {topic_id:Some("remote".into()),..thread};
    let history=app.request(json!({"method":"history","params":{"thread":topic,"window":{"kind":"latest"},"limit":32}})).await;
    assert_eq!(history["ok"],true,"{history}");assert_eq!(history["value"]["items"][0]["message"]["messageId"],"stored-message");
    assert_eq!(app.request(json!({"method":"enqueueText","params":{"thread":topic,"text":"must not send into closed topic"}})).await["ok"],false);app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn foreign_overflow_duplicate_and_bad_pages_roll_back_every_topic_and_preserve_draft() {
    for mode in ["foreign","overflow","duplicate","bad-cursor","oversized","malformed"] {
        let (_root,app,thread)=fixture(mode).await;let before=titles(&app).await;let result=list(&app,&thread).await;assert_eq!(result["ok"],false,"{mode}: {result}");
        assert_eq!(titles(&app).await,before);assert!(get(&app,&thread,"other").await["ok"]==false);app.shutdown().await;
    }
    let (_root,app,thread)=fixture("partial").await;let result=list(&app,&thread).await;assert_eq!(result["ok"],true,"{result}");assert_eq!(result["value"]["items"][0]["unreadCount"],"9");app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn topic_cursors_are_source_parent_original_generation_expiry_and_capacity_bound() {
    let (_root,app,thread)=fixture("good").await;let page=cache(&app,&thread,1,Value::Null).await;let cursor=page["value"]["nextCursor"].clone();assert!(cursor.is_string());
    assert_eq!(app.request(json!({"method":"listChatTopics","params":{"thread":thread,"source":"remote","limit":1,"cursor":cursor}})).await["ok"],false);assert!(calls(&app).is_empty());
    for context in app.pinned.topic_cursors.lock().unwrap().0.values_mut() {context.expires=Instant::now()-Duration::from_secs(1);}
    assert_eq!(cache(&app,&thread,1,cursor).await["ok"],false);
    for _ in 0..128 {assert_eq!(cache(&app,&thread,1,Value::Null).await["ok"],true);}
    assert_eq!(cache(&app,&thread,1,Value::Null).await["error"]["code"],"conflict");app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn four_actual_native_topic_jobs_retain_shared_admission_after_caller_loss_and_cancel() {
    let (_root,app,thread)=fixture("hold").await;let mut requests=Vec::new();for _ in 0..JOBS {requests.push(pending(app.clone(),thread.clone()));}wait_calls(&app,JOBS as usize).await;
    for request in requests {request.abort();let _=request.await;}assert_eq!(app.pinned.slots.available_permits(),0);
    assert_eq!(cache(&app,&thread,32,Value::Null).await["error"]["code"],"conflict");
    let closing={let app=app.clone();tokio::spawn(async move{app.shutdown().await})};
    tokio::time::timeout(Duration::from_secs(5),async {while !trace(&app).iter().any(|row|row.get("cancel").is_some()) {tokio::time::sleep(Duration::from_millis(5)).await;}}).await.unwrap();
    assert!(!closing.is_finished());release(&app,&thread).await;closing.await.unwrap();assert_eq!(app.pinned.slots.available_permits(),JOBS as usize);
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn original_run_change_at_actual_precommit_rolls_back_materialization() {
    let (_root,app,thread)=fixture("good").await;let before=titles(&app).await;let gate=checkpoint(&app,"topics_before_commit");let request=pending(app.clone(),thread);gate.reached().await;
    tokio::time::timeout(Duration::from_secs(5),app.core.host().stop_account("topic_fixture","owner")).await.unwrap().unwrap();
    gate.release();assert_eq!(request.await.unwrap()["ok"],false);clear_checkpoint(&app);assert_eq!(titles(&app).await,before);
    app.core.accounts().start("owner").await.unwrap();app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_materialization_lease_drains_before_original_owner_removal_completes() {
    let (_root,app,thread)=fixture("good").await;let owner=app.core.accounts().storage_observation_for("owner").await.unwrap();
    let account_root=app.core.host().config().state_dir("owner").parent().unwrap().to_owned();assert!(account_root.is_dir());
    let gate=checkpoint(&app,"topics_before_commit");let request=pending(app.clone(),thread);gate.reached().await;
    let removing={let app=app.clone();tokio::spawn(async move{app.core.accounts().remove("owner").await})};
    tokio::time::timeout(Duration::from_secs(5),owner.revocation().cancelled()).await.unwrap();assert!(!removing.is_finished());
    assert!(account_root.is_dir());assert_eq!(app.pinned.slots.available_permits(),JOBS as usize-1);
    // Removal still needs a confirmed native stop after the storage lease drains.
    // Do not race that positive deletion proof with Core's independent host close.
    gate.release();assert_eq!(request.await.unwrap()["ok"],false);
    tokio::time::timeout(Duration::from_secs(5),removing).await.unwrap().unwrap().unwrap();clear_checkpoint(&app);
    assert!(!account_root.exists());
    assert!(app.read(|db|Ok(ch_db::get_account(db.conn(),"owner")?)).await.unwrap().is_none());
    assert_eq!(app.pinned.slots.available_permits(),JOBS as usize);app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_materialization_and_directory_drain_survive_a_lost_shutdown_waiter() {
    let (root,app,thread)=fixture("good").await;
    // Keep the test directory itself after App drops, without retaining its lock.
    let demo=app._demo.clone();let retained_app=app.clone();let retained_core=app.core.clone();let retained_pins=app.pinned.clone();
    let gate=checkpoint(&app,"topics_before_commit");let request=pending(app.clone(),thread);gate.reached().await;
    let closing={let app=app.clone();tokio::spawn(async move{app.shutdown().await})};tokio::time::timeout(Duration::from_secs(5),app.pinned.stop.cancelled()).await.unwrap();
    assert!(!closing.is_finished());closing.abort();assert!(closing.await.unwrap_err().is_cancelled());
    assert!(App::open(config(&root),None).await.is_err());assert_eq!(app.pinned.slots.available_permits(),JOBS as usize-1);
    gate.release();assert_eq!(request.await.unwrap()["ok"],false);
    tokio::time::timeout(Duration::from_secs(5),app.shutdown()).await.unwrap();clear_checkpoint(&app);
    assert_eq!(app.pinned.slots.available_permits(),JOBS as usize);
    // Completion does not revoke genuine cloned handle ownership. Only dropping
    // every App/service/Core owner may make the same physical directory reusable.
    drop(app);assert!(App::open(config(&root),None).await.is_err());
    drop(retained_app);assert!(App::open(config(&root),None).await.is_err());
    drop(retained_pins);assert!(App::open(config(&root),None).await.is_err());
    drop(retained_core);let reopened=App::open(config(&root),None).await.unwrap();
    assert!(ch_db::get_account(reopened.db.lock().unwrap().conn(),"owner").unwrap().is_some());
    let titles=titles(&reopened).await;assert!(titles.contains(&"Cached old".to_owned()));
    assert!(!titles.contains(&"Literal <topic> 😀".to_owned()));
    reopened.shutdown().await;drop(reopened);drop(demo);
}


#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn topic_destination_and_equal_birth_owner_replacement_refuse_old_page_and_cache_cursor() {
    for change in ["parent","owner"] {
        let (_root,app,thread)=fixture("good").await;
        let cursor=cache(&app,&thread,1,Value::Null).await["value"]["nextCursor"].clone();
        let old=app.core.accounts().storage_observation_for("owner").await.unwrap();let birth=old.owner().created_at;
        let gate=checkpoint(&app,"topics_reply");let request=pending(app.clone(),thread.clone());gate.reached().await;
        if change=="parent" {
            app.read(|db| {db.conn().execute("UPDATE conversation SET created_at=2 WHERE chat_id='chat'",[]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap();
        } else {
            tokio::time::timeout(Duration::from_secs(5),app.core.accounts().remove("owner")).await.unwrap().unwrap();
            app.core.accounts().add(NewAccount::new("topic_fixture").id("owner").no_start()).await.unwrap();
            app.read(move|db| {db.conn().execute("UPDATE account SET created_at=?1 WHERE account_id='owner'",[birth]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap();
            seed(&app,&thread).await;
            let fresh=app.core.accounts().storage_observation_for("owner").await.unwrap();assert_ne!(old,fresh);assert_eq!(old.owner().created_at,fresh.owner().created_at);
        }
        gate.release();assert_eq!(request.await.unwrap()["ok"],false);clear_checkpoint(&app);
        assert_eq!(cache(&app,&thread,1,cursor).await["ok"],false);assert!(titles(&app).await.contains(&"Cached old".into()));app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn required_topics_scope_and_observed_forum_policy_precede_any_native_request() {
    let (_root,app,thread)=fixture("good").await;
    for params in [json!({"thread":thread,"source":"cache","limit":32}),
        json!({"thread":thread,"source":"unknown","limit":32,"cursor":null}),
        json!({"thread":thread,"source":"cache","limit":101,"cursor":null}),
        json!({"thread":thread,"source":"cache","limit":32,"cursor":""})] {
        assert_eq!(app.request(json!({"method":"listChatTopics","params":params})).await["error"]["code"],"invalid_request");
    }
    assert_eq!(app.request(json!({"method":"getChatTopic","params":{"thread":thread}})).await["ok"],false);
    for observed in [None,Some(false)] {
        app.read(move|db| {db.conn().execute("UPDATE conversation SET is_forum=?1 WHERE chat_id='chat'",[observed]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap();
        assert_eq!(cache(&app,&thread,32,Value::Null).await["ok"],false);assert_eq!(get(&app,&thread,"remote").await["ok"],false);
    }
    assert!(calls(&app).is_empty());app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn invalid_stored_counts_refuse_without_clamping_or_committing_partial_metadata() {
    let (_root,app,thread)=fixture("partial").await;
    app.read(|db| {db.conn().execute("UPDATE topic SET unread_count=-1 WHERE topic_id='remote'",[]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap();
    assert_eq!(get(&app,&thread,"remote").await["ok"],false);assert_eq!(list(&app,&thread).await["ok"],false);
    assert!(titles(&app).await.contains(&"Cached old".into()));app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn remote_cursors_refuse_previous_run_before_a_second_native_request() {
    let (_root,app,thread)=fixture("good").await;let result=list(&app,&thread).await;assert_eq!(result["ok"],true,"{result}");
    let cursor=result["value"]["nextCursor"].clone();app.core.host().stop_account("topic_fixture","owner").await.unwrap();
    app.core.accounts().start("owner").await.unwrap();let count=calls(&app).len();
    assert_eq!(app.request(json!({"method":"listChatTopics","params":{"thread":thread,"source":"remote","limit":32,"cursor":cursor}})).await["ok"],false);
    assert_eq!(calls(&app).len(),count);app.shutdown().await;
}
