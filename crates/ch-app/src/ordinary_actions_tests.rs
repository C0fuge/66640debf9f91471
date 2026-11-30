use super::*;

#[test]
fn native_unknown_marker_overrides_a_superficially_definite_error() {
    let mut error=ch_protocol::ErrorObject::new(ErrorCode::Forbidden,"Private native detail");
    assert!(definite(&HostError::Rpc(Box::new(error.clone()))));
    error.data.as_mut().unwrap().extra.insert("outcome".into(),json!("unknown"));
    assert!(!definite(&HostError::Rpc(Box::new(error))));
}

#[test]
fn unknown_sender_can_enrich_but_a_known_sender_or_incarnation_cannot_change() {
    let original=MessageRow {id:1,created_at:2,conversation_id:3,message_id:"message".into(),direction:"out".into(),sent_at:4,..Default::default()};
    let mut current=original.clone();current.sender_id=Some("observed".into());assert!(same_message(&original,&current));
    let known=current.clone();current.sender_id=None;assert!(!same_message(&known,&current));
    current=known.clone();current.sender_id=Some("foreign".into());assert!(!same_message(&known,&current));
    current=known.clone();current.created_at+=1;assert!(!same_message(&known,&current));
}

use crate::App;
use ch_core::{host::MemorySecretStore,runtime::{CoreConfig,NewAccount,SpecDefaults}};
use std::{path::{Path,PathBuf},sync::{Condvar,atomic::AtomicUsize},time::Duration};

fn config(root:&Path)->CoreConfig {
    let mut config=CoreConfig::new(root,Arc::new(MemorySecretStore::new()));
    config.host.env.insert("CH_ACTION_TRACE".into(),root.join("trace.jsonl").to_string_lossy().into_owned());
    for key in ["CH_DATA_DIR","HOME","XDG_CONFIG_HOME","XDG_DATA_HOME","XDG_STATE_HOME","XDG_CACHE_HOME","XDG_RUNTIME_DIR"] {
        let path=root.join(key);std::fs::create_dir_all(&path).unwrap();config.host.env.insert(key.into(),path.to_string_lossy().into_owned());
    }config
}
async fn fixture(mode:&str)->(PathBuf,Arc<App>,Thread) {
    let temp=tempfile::tempdir().unwrap();let root=temp.path().to_owned();let folder=root.join("plugins/ordinary_fixture");std::fs::create_dir_all(&folder).unwrap();
    let script=Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ordinary_actions_plugin.py");
    std::fs::write(folder.join("plugin.json"),json!({"id":"ordinary_fixture","name":"Ordinary action fixture","version":"0.0.1","api_version":"1.0.0",
        "entry":["python3","-B","-s",script,mode],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
    let app=Arc::new(App::open(config(&root),Some(temp)).await.unwrap());app.core.accounts().set_spec_defaults(SpecDefaults {ghost:true,..Default::default()});
    app.core.accounts().add(NewAccount::new("ordinary_fixture").id("owner")).await.unwrap();
    let thread=Thread {account_id:"owner".into(),chat_id:"chat".into(),topic_id:None};seed(&app,&thread).await;(root,app,thread)
}
async fn seed(app:&App,thread:&Thread) {
    let thread=thread.clone();app.read(move|db| {
        let chat=ch_db::insert_conversation(db.conn(),&ConversationRow {account_id:thread.account_id,chat_id:thread.chat_id,kind:"group".into(),created_at:1,..Default::default()})?;
        ch_db::insert_topic(db.conn(),&TopicRow {conversation_id:chat,topic_id:"topic".into(),title:"Closed topic".into(),closed:true,created_at:1,..Default::default()})?;
        for (id,topic) in [("message",None),("second",None),("topic-message",Some("topic"))] {
            ch_db::insert_message(db.conn(),&MessageRow {conversation_id:chat,message_id:id.into(),topic_id:topic.map(str::to_owned),direction:"out".into(),text:Some("Original".into()),sent_at:1,created_at:1,..Default::default()})?;
        }Ok(())
    }).await.unwrap();
}
async fn request(app:&App,thread:&Thread,method:&str)->Value {
    let id=if thread.topic_id.is_some() {"topic-message"} else {"message"};
    let params=match method {
        "editText"=>json!({"thread":thread,"messageId":id,"text":"Actual edited text","entities":[]}),
        "deleteMessages"=>json!({"thread":thread,"messageIds":[id],"revoke":false}),
        "pinMessage"=>json!({"thread":thread,"messageId":id,"silent":false}),
        "unpinMessage"=>json!({"thread":thread,"messageId":id}),_=>panic!("unknown fixture method"),
    };app.request(json!({"method":method,"params":params})).await
}
fn pending(app:Arc<App>,thread:Thread,method:&'static str)->JoinHandle<Value> {tokio::spawn(async move{request(&app,&thread,method).await})}
fn calls(app:&App)->Vec<Value> {std::fs::read_to_string(app.core.data_dir().join("trace.jsonl")).unwrap_or_default().lines().map(|line|serde_json::from_str(line).unwrap()).filter(|row:&Value|row.get("method").is_some()).collect()}
fn cancelled(app:&App)->bool {std::fs::read_to_string(app.core.data_dir().join("trace.jsonl")).unwrap_or_default().contains("\"cancel\"")}
async fn wait_for(mut condition:impl FnMut()->bool) {tokio::time::timeout(Duration::from_secs(5),async {while !condition() {tokio::time::sleep(Duration::from_millis(5)).await;}}).await.unwrap();}
async fn release(app:&App) {let _:Value=app.core.host().call("ordinary_fixture","messages.fetch_recent",&json!({"account_id":"owner","chat_id":"fixture-release","limit":1})).await.unwrap();}
async fn stored(app:&App,id:&str)->Option<MessageRow> {
    let id=id.to_owned();app.read(move|db| {let chat=ch_db::conversation_rowid(db.conn(),"owner","chat")?.unwrap();Ok(ch_db::get_message(db.conn(),chat,&id)?)}).await.unwrap()
}
async fn versions(app:&App)->usize {let row=stored(app,"message").await.unwrap();app.read(move|db|Ok(ch_db::list_message_versions(db.conn(),row.id)?.len())).await.unwrap()}
#[derive(Default)]
struct Gate {count:AtomicUsize,open:Mutex<bool>,release:Condvar}
impl Gate {
    fn hold(&self) {self.count.fetch_add(1,Ordering::SeqCst);let mut open=self.open.lock().unwrap_or_else(|error|error.into_inner());while !*open {open=self.release.wait(open).unwrap_or_else(|error|error.into_inner());}}
    async fn reached(&self) {wait_for(||self.count.load(Ordering::SeqCst)>0).await;}
    fn release(&self) {*self.open.lock().unwrap_or_else(|error|error.into_inner())=true;self.release.notify_all();}
}
struct Checkpoint {gate:Arc<Gate>}
impl std::ops::Deref for Checkpoint {type Target=Gate;fn deref(&self)->&Gate {&self.gate}}
impl Drop for Checkpoint {fn drop(&mut self) {self.gate.release();}}
fn checkpoint(app:&App,phase:&'static str)->Checkpoint {
    let gate=Arc::new(Gate::default());let actual=gate.clone();*app.pinned.checkpoint.lock().unwrap()=Some(Arc::new(move|at|if at==phase {actual.hold();}));Checkpoint {gate}
}
fn clear(app:&App) {*app.pinned.checkpoint.lock().unwrap()=None;}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn ordinary_events_converge_and_closed_topics_keep_exact_existing_wires() {
    for mode in ["good","before","extended-empty"] {
        let (_root,app,thread)=fixture(mode).await;
        for method in ["editText","pinMessage","unpinMessage","deleteMessages"] {let value=request(&app,&thread,method).await;assert_eq!(value["ok"],true,"{mode}/{method}: {value}");assert!(value["value"].is_null());}
        assert!(stored(&app,"message").await.is_none());assert_eq!(calls(&app).len(),4);
        let topic=Thread {topic_id:Some("topic".into()),..thread};let value=request(&app,&topic,"editText").await;assert_eq!(value["ok"],true,"{mode}: {value}");
        let row=stored(&app,"topic-message").await.unwrap();assert_eq!(row.text.as_deref(),Some("Actual edited text"));assert_eq!(row.topic_id.as_deref(),Some("topic"));app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn all_four_late_actions_refuse_same_id_equal_birth_replacement_owner() {
    for method in ["editText","deleteMessages","pinMessage","unpinMessage"] {
        let (_root,app,thread)=fixture("good").await;let old=app.core.accounts().storage_observation_for("owner").await.unwrap();let birth=old.owner().created_at;
        let gate=checkpoint(&app,"ordinary_reply");let caller=pending(app.clone(),thread.clone(),method);gate.reached().await;
        // No binding crosses the network/reply checkpoint: removal really ends.
        tokio::time::timeout(Duration::from_secs(5),app.core.accounts().remove("owner")).await.unwrap().unwrap();
        app.core.accounts().add(NewAccount::new("ordinary_fixture").id("owner").no_start()).await.unwrap();
        app.read(move|db| {db.conn().execute("UPDATE account SET created_at=?1 WHERE account_id='owner'",[birth]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap();seed(&app,&thread).await;
        let fresh=app.core.accounts().storage_observation_for("owner").await.unwrap();assert_ne!(old,fresh);assert_eq!(old.owner().created_at,fresh.owner().created_at);
        gate.release();let value=caller.await.unwrap();clear(&app);assert_eq!(value["error"]["outcomeUnknown"],true,"{method}: {value}");
        let row=stored(&app,"message").await.unwrap();assert_eq!(row.text.as_deref(),Some("Original"));assert_eq!(row.is_pinned,None);assert_eq!(calls(&app).len(),1);app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn predispatch_original_parent_topic_message_and_owner_changes_make_no_native_call() {
    for replacement in ["parent","topic","message","owner","run","caps"] {
        let (_root,app,thread)=fixture("good").await;let thread=Thread {topic_id:Some("topic".into()),..thread};
        let gate=checkpoint(&app,"ordinary_captured");let caller=pending(app.clone(),thread.clone(),"editText");gate.reached().await;
        match replacement {
            "parent"=>app.read(|db| {db.conn().execute("UPDATE conversation SET created_at=2 WHERE chat_id='chat'",[]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap(),
            "topic"=>app.read(|db| {db.conn().execute("UPDATE topic SET created_at=2 WHERE topic_id='topic'",[]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap(),
            "message"=>app.read(|db| {db.conn().execute("UPDATE message SET created_at=2 WHERE message_id='topic-message'",[]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap(),
            "owner"=>{app.core.accounts().remove("owner").await.unwrap();app.core.accounts().add(NewAccount::new("ordinary_fixture").id("owner").no_start()).await.unwrap();},
            "run"=>{app.core.host().stop_account("ordinary_fixture","owner").await.unwrap();app.core.accounts().start("owner").await.unwrap();},
            "caps"=>{app.core.host().restart_plugin("ordinary_fixture").await.unwrap();},_=>unreachable!(),
        }
        gate.release();let value=caller.await.unwrap();clear(&app);assert_eq!(value["ok"],false,"{replacement}: {value}");assert_ne!(value["error"]["outcomeUnknown"],true);
        assert!(calls(&app).is_empty());app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn all_four_global_jobs_and_shared_thread_guard_survive_lost_callers() {
    let (_root,app,parent)=fixture("hold").await;let mut callers=Vec::new();let mut threads=Vec::new();
    for index in 0..4 {
        let thread=Thread {chat_id:format!("held-{index}"),..parent.clone()};seed(&app,&thread).await;
        threads.push(thread.clone());callers.push(pending(app.clone(),thread,"editText"));
    }
    wait_for(||calls(&app).len()==4).await;for caller in callers {caller.abort();let _=caller.await;}
    assert_eq!(app.pinned.slots.available_permits(),0);
    assert!(matches!(app.action_lock(&threads[0]).await,Err(Failure::Conflict)),"poll/reaction/chat-flag helpers share the actual retained guard");
    let value=app.request(json!({"method":"listPinnedMessages","params":{"thread":parent,"limit":1,"cursor":null}})).await;
    assert_eq!(value["error"]["code"],"conflict");assert_eq!(calls(&app).len(),4);
    release(&app).await;wait_for(||app.pinned.slots.available_permits()==JOBS as usize).await;
    let guard=app.action_lock(&threads[0]).await.unwrap();drop(guard);assert_eq!(calls(&app).len(),4);app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn native_cancellation_and_cancelled_shutdown_waiter_do_not_release_actual_directory() {
    let (root,app,thread)=fixture("hold").await;let demo=app._demo.clone();let retained_core=app.core.clone();let retained_service=app.pinned.clone();
    let caller=pending(app.clone(),thread.clone(),"editText");wait_for(||calls(&app).len()==1).await;
    caller.abort();let _=caller.await;
    let closing={let app=app.clone();tokio::spawn(async move{app.shutdown().await})};
    wait_for(||cancelled(&app)).await;assert!(!closing.is_finished());closing.abort();let _=closing.await;
    assert_eq!(app.pinned.slots.available_permits(),JOBS as usize-1);assert!(matches!(app.action_lock(&thread).await,Err(Failure::Conflict)));
    assert!(App::open(config(&root),None).await.is_err());release(&app).await;
    tokio::time::timeout(Duration::from_secs(5),app.shutdown()).await.unwrap();assert_eq!(app.pinned.slots.available_permits(),JOBS as usize);
    assert_eq!(stored(&app,"message").await.unwrap().text.as_deref(),Some("Original"));
    drop(app);assert!(App::open(config(&root),None).await.is_err());drop(retained_service);assert!(App::open(config(&root),None).await.is_err());drop(retained_core);
    let reopened=App::open(config(&root),None).await.unwrap();reopened.shutdown().await;drop(reopened);drop(demo);
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_canonical_callback_retains_binding_thread_guard_and_slot_during_owner_removal() {
    let (_root,app,thread)=fixture("good").await;let owner=app.core.accounts().storage_observation_for("owner").await.unwrap();
    let directory=app.core.host().config().state_dir("owner").parent().unwrap().to_owned();let gate=checkpoint(&app,"ordinary_commit");
    let caller=pending(app.clone(),thread.clone(),"editText");gate.reached().await;caller.abort();let _=caller.await;
    assert!(matches!(app.action_lock(&thread).await,Err(Failure::Conflict)));
    let removing={let app=app.clone();tokio::spawn(async move{app.core.accounts().remove("owner").await})};
    tokio::time::timeout(Duration::from_secs(5),owner.revocation().cancelled()).await.unwrap();
    assert!(!removing.is_finished());assert!(directory.is_dir());assert_eq!(app.pinned.slots.available_permits(),JOBS as usize-1);
    gate.release();tokio::time::timeout(Duration::from_secs(5),removing).await.unwrap().unwrap().unwrap();clear(&app);
    wait_for(||app.pinned.slots.available_permits()==JOBS as usize).await;assert!(!directory.exists());
    // Positive removal is confirmed before independent Core teardown begins.
    app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_canonical_callback_drains_when_shutdown_waiter_is_lost() {
    let (root,app,thread)=fixture("good").await;let gate=checkpoint(&app,"ordinary_commit");
    let caller=pending(app.clone(),thread,"editText");gate.reached().await;
    let closing={let app=app.clone();tokio::spawn(async move{app.shutdown().await})};
    tokio::time::timeout(Duration::from_secs(5),app.pinned.stop.cancelled()).await.unwrap();assert!(!closing.is_finished());closing.abort();let _=closing.await;
    assert!(App::open(config(&root),None).await.is_err());assert_eq!(app.pinned.slots.available_permits(),JOBS as usize-1);
    gate.release();let value=caller.await.unwrap();assert_eq!(value["error"]["outcomeUnknown"],true);clear(&app);
    tokio::time::timeout(Duration::from_secs(5),app.shutdown()).await.unwrap();assert_eq!(stored(&app,"message").await.unwrap().text.as_deref(),Some("Original"));
    assert_eq!(app.pinned.slots.available_permits(),JOBS as usize);
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn old_actual_native_reply_cannot_adopt_a_new_run() {
    let (_root,app,thread)=fixture("hold").await;let caller=pending(app.clone(),thread,"editText");wait_for(||calls(&app).len()==1).await;
    app.core.host().stop_account("ordinary_fixture","owner").await.unwrap();assert!(!caller.is_finished());
    app.core.accounts().start("owner").await.unwrap();assert_eq!(app.pinned.slots.available_permits(),JOBS as usize-1);release(&app).await;
    let value=caller.await.unwrap();assert_eq!(value["error"]["outcomeUnknown"],true);assert_eq!(calls(&app).len(),1);
    assert_eq!(stored(&app,"message").await.unwrap().text.as_deref(),Some("Original"));app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn postdispatch_parent_topic_and_message_replacements_refuse_without_affecting_new_scope() {
    for replacement in ["parent","topic","message"] {
        let (_root,app,parent)=fixture("good").await;let thread=Thread {topic_id:Some("topic".into()),..parent};
        let gate=checkpoint(&app,"ordinary_reply");let caller=pending(app.clone(),thread,"pinMessage");gate.reached().await;
        let table=match replacement {"parent"=>"conversation","topic"=>"topic",_=>"message"};
        app.read(move|db| {db.conn().execute(&format!("UPDATE {table} SET created_at=2"),[]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap();
        gate.release();let value=caller.await.unwrap();clear(&app);assert_eq!(value["error"]["outcomeUnknown"],true,"{replacement}: {value}");
        assert_eq!(stored(&app,"topic-message").await.unwrap().is_pinned,None);assert_eq!(calls(&app).len(),1);app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn held_timestamp_free_edit_never_rolls_back_newer_same_row_text_entities_or_delete() {
    for change in ["text","entities","tombstone","absent"] {
        let (_root,app,thread)=fixture("good").await;let gate=checkpoint(&app,"ordinary_reply");let caller=pending(app.clone(),thread,"editText");gate.reached().await;
        if matches!(change,"text"|"entities") {
            let text=if change=="text" {"Newer canonical text"} else {"Original"};
            let message:ch_protocol::dto::Message=serde_json::from_value(json!({"id":"message","chat_id":"chat","direction":"out","sent_at":"1970-01-01T00:00:00.001Z",
                "text":text,"entities":[{"type":"bold","offset":0,"length":1}],"edited":true})).unwrap();
            app.core.ingest().with_ingest(move|ing|ing.apply_edited("ordinary_fixture","owner",&message)).await.unwrap().unwrap();
        } else if change=="absent" {
            app.core.ingest().with_ingest(|ing|ing.apply_deleted("owner","chat",&["message".into()])).await.unwrap().unwrap();
        } else {app.read(|db| {let chat=ch_db::conversation_rowid(db.conn(),"owner","chat")?.unwrap();let row=ch_db::get_message(db.conn(),chat,"message")?.unwrap();ch_db::tombstone_message(db.conn(),row.id,"other",2)?;Ok(())}).await.unwrap();}
        let before=stored(&app,"message").await;let before_versions=if before.is_some() {Some(versions(&app).await)} else {None};
        gate.release();let value=caller.await.unwrap();clear(&app);assert_eq!(value["error"]["outcomeUnknown"],true,"{change}: {value}");
        assert_eq!(stored(&app,"message").await,before);if let Some(count)=before_versions {assert_eq!(versions(&app).await,count);}assert_eq!(calls(&app).len(),1);app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn own_early_timestamp_free_edit_and_unrelated_metadata_preserve_actual_versions_and_observations() {
    let (_root,app,thread)=fixture("before").await;let value=request(&app,&thread,"editText").await;assert_eq!(value["ok"],true,"{value}");assert_eq!(versions(&app).await,1);app.shutdown().await;
    let (_root,app,thread)=fixture("stale-unrelated").await;let gate=checkpoint(&app,"ordinary_reply");let caller=pending(app.clone(),thread,"editText");gate.reached().await;
    app.read(|db| {let chat=ch_db::conversation_rowid(db.conn(),"owner","chat")?.unwrap();let mut row=ch_db::get_message(db.conn(),chat,"message")?.unwrap();
        row.views=Some(9);row.read_by=Some(vec!["new".into()]);row.is_pinned=Some(true);row.delivery=Some("read".into());row.sender_name=Some("Current label".into());row.sender_id=Some("enriched".into());
        ch_db::update_message(db.conn(),&row)?;ch_db::set_reactions(db.conn(),row.id,&[ch_protocol::dto::Reaction {key:ch_protocol::dto::ReactionKey::emoji("👍"),count:7,mine:false,my_count:None}])?;Ok(())}).await.unwrap();
    gate.release();let value=caller.await.unwrap();clear(&app);assert_eq!(value["ok"],true,"{value}");let row=stored(&app,"message").await.unwrap();
    assert_eq!(row.text.as_deref(),Some("Actual edited text"));assert_eq!(row.views,Some(9));assert_eq!(row.read_by,Some(vec!["new".into()]));assert_eq!(row.is_pinned,Some(true));
    assert_eq!(row.delivery.as_deref(),Some("read"));assert_eq!(row.sender_name.as_deref(),Some("Current label"));assert_eq!(row.sender_id.as_deref(),Some("enriched"));assert_eq!(versions(&app).await,1);
    app.read(move|db| {assert_eq!(ch_db::list_reactions(db.conn(),row.id)?[0].count,7);Ok(())}).await.unwrap();app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn confirmed_delete_accepts_early_absence_but_one_replacement_rolls_back_whole_batch() {
    for replace in [false,true] {
        let (_root,app,thread)=fixture("good").await;let gate=checkpoint(&app,"ordinary_reply");
        let caller={let app=app.clone();tokio::spawn(async move{app.request(json!({"method":"deleteMessages","params":{"thread":thread,"messageIds":["message","second"],"revoke":false}})).await})};gate.reached().await;
        if replace {app.read(|db| {db.conn().execute("UPDATE message SET created_at=2 WHERE message_id='second'",[]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap();}
        else {app.core.ingest().with_ingest(|ing|ing.apply_deleted("owner","chat",&["message".into()])).await.unwrap().unwrap();}
        gate.release();let value=caller.await.unwrap();clear(&app);
        if replace {assert_eq!(value["error"]["outcomeUnknown"],true);assert!(stored(&app,"message").await.is_some());assert!(stored(&app,"second").await.is_some());}
        else {assert_eq!(value["ok"],true,"{value}");assert!(stored(&app,"message").await.is_none());assert!(stored(&app,"second").await.is_none());}
        assert_eq!(calls(&app).len(),1);app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn required_messages_object_empty_and_native_unknown_markers_never_fabricate_success() {
    for (mode,method,unknown) in [("missing","editText",true),("bad-empty","pinMessage",true),("bad-empty","deleteMessages",true),("unknown-marker","editText",true),("denied","editText",false)] {
        let (_root,app,thread)=fixture(mode).await;let value=request(&app,&thread,method).await;assert_eq!(value["ok"],false);
        assert_eq!(value["error"]["outcomeUnknown"]==true,unknown,"{mode}/{method}: {value}");assert!(!value.to_string().contains("Private fixture"));
        assert_eq!(stored(&app,"message").await.unwrap().text.as_deref(),Some("Original"));assert_eq!(calls(&app).len(),1);app.shutdown().await;
    }
}
