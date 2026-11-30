//! Real Host preview projections and redemption through the actual owned cache path.
use super::*;
use crate::App;
use ch_core::{host::MemorySecretStore,runtime::{CoreConfig,NewAccount,SpecDefaults}};
use std::{path::{Path,PathBuf},sync::{Condvar,atomic::{AtomicUsize,Ordering}}};
use tokio::sync::Notify;

fn config(root:&Path)->CoreConfig {
    let mut config=CoreConfig::new(root,Arc::new(MemorySecretStore::new()));
    config.host.env.insert("CH_PINNED_TRACE".into(),root.join("trace.jsonl").to_string_lossy().into_owned());
    for key in ["HOME","XDG_CONFIG_HOME","XDG_DATA_HOME","XDG_STATE_HOME","XDG_CACHE_HOME","XDG_RUNTIME_DIR"] {
        let path=root.join(key);std::fs::create_dir_all(&path).unwrap();config.host.env.insert(key.into(),path.to_string_lossy().into_owned());
    }config
}
async fn fixture(mode:&str)->(PathBuf,Arc<App>,Thread) {
    let temp=tempfile::tempdir().unwrap();let root=temp.path().to_owned();let folder=root.join("plugins/preview_fixture");std::fs::create_dir_all(&folder).unwrap();
    let script=Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/pinned_plugin.py");
    std::fs::write(folder.join("plugin.json"),json!({"id":"preview_fixture","name":"Preview fixture","version":"0.0.1","api_version":"1.0.0",
        "entry":["python3","-B","-s",script,mode],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
    let app=Arc::new(App::open(config(&root),Some(temp)).await.unwrap());app.core.accounts().set_spec_defaults(SpecDefaults {ghost:true,..Default::default()});
    app.core.accounts().add(NewAccount::new("preview_fixture").id("owner")).await.unwrap();
    let thread=Thread {account_id:"owner".into(),chat_id:"chat".into(),topic_id:Some("topic".into())};seed(&app,&thread,mode=="navigation-many").await;(root,app,thread)
}
async fn seed(app:&App,thread:&Thread,many:bool) {
    let thread=thread.clone();app.read(move|db| {
        let chat=ch_db::insert_conversation(db.conn(),&ConversationRow {account_id:thread.account_id,chat_id:thread.chat_id,kind:"group".into(),created_at:1,..Default::default()})?;
        for key in ["topic","other"] {ch_db::insert_topic(db.conn(),&TopicRow {conversation_id:chat,topic_id:key.into(),created_at:1,..Default::default()})?;}
        for index in 0..if many {100} else {1} {ch_db::insert_message(db.conn(),&MessageRow {conversation_id:chat,
            message_id:if many {format!("pin-{index}")} else {"remote-pin".into()},topic_id:Some("topic".into()),direction:"in".into(),sent_at:i64::from(index),
            text:Some(format!("Actual saved body {index}")),created_at:100+i64::from(index),..Default::default()})?;}Ok(())
    }).await.unwrap();
}
async fn list(app:&App,thread:&Thread,media:bool,limit:u32)->Value {
    let request=if media {json!({"method":"searchMedia","params":{"thread":thread,"kind":"document","query":null,"cursor":null,"limit":limit}})}
        else {json!({"method":"listPinnedMessages","params":{"thread":thread,"cursor":null,"limit":limit}})};
    app.request(request).await
}
async fn open(app:&App,thread:&Thread,id:&str,context:Value)->Value {
    app.request(json!({"method":"openCachedMessage","params":{"thread":thread,"messageId":id,"limit":50,"context":context}})).await
}
fn proof(value:&Value)->Value {value["value"]["items"][0]["cachedContext"].clone()}
async fn footprint(app:&App)->Vec<i64> {app.read(|db| {
    let mut values=Vec::new();for table in ["message","outbox","media_file","message_version","history_state","history_gap"] {
        values.push(db.conn().query_row(&format!("SELECT count(*) FROM {table}"),[],|row|row.get(0)).map_err(ch_db::Error::from)?);
    }values.push(db.conn().query_row("SELECT total_changes()",[],|row|row.get(0)).map_err(ch_db::Error::from)?);Ok(values)
}).await.unwrap()}
#[derive(Default)]
struct Gate {count:AtomicUsize,reached:Notify,open:Mutex<bool>,release:Condvar}
impl Gate {
    fn hold(&self) {self.count.fetch_add(1,Ordering::SeqCst);self.reached.notify_waiters();let mut open=self.open.lock().unwrap();while !*open {open=self.release.wait(open).unwrap();}}
    async fn reached(&self,count:usize) {tokio::time::timeout(Duration::from_secs(5),async {loop {let notify=self.reached.notified();if self.count.load(Ordering::SeqCst)>=count {break;}notify.await;}}).await.unwrap();}
    fn release(&self) {*self.open.lock().unwrap_or_else(|e|e.into_inner())=true;self.release.notify_all();}
}
struct Release(Arc<Gate>);
impl Drop for Release {fn drop(&mut self) {self.0.release();}}
fn hold(app:&App,phase:&'static str)->(Arc<Gate>,Release) {
    let gate=Arc::new(Gate::default());let captured=gate.clone();*app.pinned.checkpoint.lock().unwrap()=Some(Arc::new(move|at|if at==phase {captured.hold();}));
    (gate.clone(),Release(gate))
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn both_actual_preview_methods_issue_only_exact_cached_targets_and_open_real_read_only_history() {
    for media in [false,true] {
        let (root,app,thread)=fixture("navigation").await;let before=footprint(&app).await;
        let result=list(&app,&thread,media,32).await;assert_eq!(result["ok"],true,"{result}");let context=proof(&result);assert!(context.is_string());
        assert!(result["value"]["items"][1]["cachedContext"].is_null(),"mixed native page leaves uncached message preview-only");
        assert!(result["value"]["items"][0].get("rowKey").is_none());assert!(result["value"]["items"][0].get("ownerContext").is_none());
        let trace=std::fs::read(root.join("trace.jsonl")).unwrap();
        let opened=open(&app,&thread,"remote-pin",context.clone()).await;assert_eq!(opened["ok"],true,"{opened}");
        assert_eq!(opened["value"]["target"],"remote-pin");assert!(opened["value"]["ownerContext"].is_object());
        assert_eq!(opened["value"]["items"][0]["message"]["text"],"Actual saved body 0");
        assert_eq!(std::fs::read(root.join("trace.jsonl")).unwrap(),trace,"open issues no Host request");assert_eq!(footprint(&app).await,before);
        assert_eq!(open(&app,&thread,"unissued",context.clone()).await["ok"],false);
        let other=Thread {topic_id:Some("other".into()),..thread.clone()};assert_eq!(open(&app,&other,"remote-pin",context.clone()).await["ok"],false);
        assert_eq!(app.request(json!({"method":"search","params":{"thread":thread,"query":"saved","offset":0,"limit":32,"utcOffsetMinutes":0,"context":context}})).await["ok"],false,"preview proof is not a search session");
        app.read(|db| {db.conn().execute("UPDATE message SET topic_id='other'",[]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap();
        assert!(proof(&list(&app,&thread,media,32).await).is_null(),"foreign actual topic never receives proof");
        app.read(|db| {db.conn().execute("DELETE FROM message",[]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap();
        assert!(proof(&list(&app,&thread,media,32).await).is_null(),"missing cache is a preview, never materialization");app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn page_issues_at_most32_rows_shared_context_is_bounded_and_expiry_does_not_adopt_fresh_owner() {
    let (_root,app,thread)=fixture("navigation-many").await;let result=list(&app,&thread,false,100).await;assert_eq!(result["ok"],true,"{result}");
    let items=result["value"]["items"].as_array().unwrap();assert_eq!(items.len(),100);let context=items[0]["cachedContext"].clone();
    assert!(items[..32].iter().all(|item|item["cachedContext"]==context));assert!(items[32..].iter().all(|item|item["cachedContext"].is_null()));
    assert_eq!(app.pinned.cache_sessions.lock().unwrap().0.len(),1);
    assert_eq!(open(&app,&thread,"pin-32",context.clone()).await["ok"],false);
    for _ in 1..SESSIONS {assert_eq!(list(&app,&thread,true,32).await["ok"],true);}
    assert_eq!(list(&app,&thread,false,32).await["error"]["code"],"conflict");
    assert_eq!(open(&app,&thread,"pin-0",context.clone()).await["ok"],true,"capacity never evicts a live proof");
    {let mut sessions=app.pinned.cache_sessions.lock().unwrap();let Context::Preview(value)=sessions.0.get_mut(context.as_str().unwrap()).unwrap() else {panic!("preview context")};value.expires=Instant::now()-Duration::from_secs(1);}
    assert_eq!(open(&app,&thread,"pin-0",context).await["error"]["code"],"conflict");app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn original_owner_run_handshake_chat_topic_and_row_identities_fence_both_preview_sources() {
    for media in [false,true] {for replacement in ["owner","run","caps","chat","topic","row"] {
        let (_root,app,selected)=fixture("navigation").await;
        // Whole-chat proof still binds the actual target topic's cached birth.
        let thread=Thread {topic_id:None,..selected.clone()};
        let result=list(&app,&thread,media,32).await;let context=proof(&result);assert!(context.is_string(),"{result}");
        match replacement {
            "owner"=>{let old=app.core.accounts().storage_observation_for("owner").await.unwrap();let birth=old.owner().created_at;
                app.core.accounts().remove("owner").await.unwrap();app.core.accounts().add(NewAccount::new("preview_fixture").id("owner")).await.unwrap();
                app.read(move|db| {db.conn().execute("UPDATE account SET created_at=?1 WHERE account_id='owner'",[birth]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap();seed(&app,&selected,false).await;},
            "run"=>{app.core.host().stop_account("preview_fixture","owner").await.unwrap();app.core.accounts().start("owner").await.unwrap();},
            "caps"=>{app.core.host().restart_plugin("preview_fixture").await.unwrap();},
            "chat"=>app.read(|db| {db.conn().execute("UPDATE conversation SET created_at=created_at+1",[]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap(),
            "topic"=>app.read(|db| {db.conn().execute("UPDATE topic SET created_at=created_at+1 WHERE topic_id='topic'",[]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap(),
            _=>app.read(|db| {db.conn().execute("UPDATE message SET created_at=created_at+1",[]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap(),
        }
        assert_eq!(open(&app,&thread,"remote-pin",context).await["ok"],false,"{media}/{replacement}");
        assert_eq!(open(&app,&thread,"remote-pin",Value::Null).await["ok"],true,"separate legacy fresh-read behavior stays compatible");app.shutdown().await;
    }}
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn scheduled_rows_receive_no_proof_and_kept_deleted_rows_remain_truthful_real_history() {
    let (_root,app,thread)=fixture("navigation").await;
    app.read(|db| {db.conn().execute("UPDATE message SET is_scheduled=1",[]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap();
    assert!(proof(&list(&app,&thread,false,32).await).is_null());
    app.read(|db| {db.conn().execute("UPDATE message SET is_scheduled=0,deleted_at=1",[]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap();
    let result=list(&app,&thread,true,32).await;assert!(proof(&result).is_string());
    let opened=open(&app,&thread,"remote-pin",proof(&result)).await;assert_eq!(opened["ok"],true,"{opened}");assert_eq!(opened["value"]["items"][0]["message"]["deleted"],true);app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn held_preview_proof_projection_and_open_retains_actual_four_jobs_through_waiter_loss_and_close() {
    for phase in ["projected","cache_open_projection","cache_open_projected"] {
        let (root,app,thread)=fixture("navigation").await;let context=proof(&list(&app,&thread,false,32).await);assert!(context.is_string());
        let (gate,_release)=hold(&app,phase);let mut requests=Vec::new();
        for _ in 0..JOBS {let app=app.clone();let thread=thread.clone();let context=context.clone();requests.push(tokio::spawn(async move {
            if phase=="projected" {list(&app,&thread,false,32).await} else {open(&app,&thread,"remote-pin",context).await}
        }));}
        gate.reached(if phase.ends_with("projected") {1} else {JOBS as usize}).await;
        for request in requests {request.abort();assert!(request.await.unwrap_err().is_cancelled());}
        assert_eq!(app.pinned.slots.available_permits(),0);assert_eq!(open(&app,&thread,"remote-pin",context).await["error"]["code"],"conflict");
        let closing={let app=app.clone();tokio::spawn(async move {app.shutdown().await})};
        tokio::time::timeout(Duration::from_secs(5),app.pinned.stop.cancelled()).await.unwrap();assert!(!closing.is_finished());
        closing.abort();assert!(closing.await.unwrap_err().is_cancelled());assert!(App::open(config(&root),None).await.is_err());
        gate.release();tokio::time::timeout(Duration::from_secs(5),app.shutdown()).await.unwrap();assert_eq!(app.pinned.slots.available_permits(),JOBS as usize);
    }
}
