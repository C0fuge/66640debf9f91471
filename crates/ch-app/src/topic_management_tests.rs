use super::*;

#[test]
fn exact_three_topic_wires_reject_null_mixed_fields_and_preserve_false() {
    use crate::wire::Request;
    let thread=json!({"accountId":"owner","chatId":"chat","topicId":"1"});
    for patch in [json!({"closed":false}),json!({"hidden":false}),json!({"title":" Literal 😀 "})] {
        assert!(serde_json::from_value::<Request>(json!({"method":"editChatTopic","params":{
            "thread":thread,"patch":patch,"actionContext":"opaque"}})).is_ok());
    }
    for patch in [Value::Null,json!({}),json!({"closed":null}),json!({"closed":0}),json!({"closed":"false"}),
        json!({"title":"name","closed":false}),json!({"hidden":false,"extra":1}),json!({"iconColor":7322096})] {
        assert!(serde_json::from_value::<Request>(json!({"method":"editChatTopic","params":{
            "thread":thread,"patch":patch,"actionContext":"opaque"}})).is_err());
    }
    for params in [json!({"thread":thread,"pinned":null,"actionContext":"opaque"}),
        json!({"thread":thread,"pinned":false}),json!({"thread":thread,"pinned":false,"actionContext":null}),
        json!({"thread":thread,"pinned":false,"actionContext":"opaque","extra":1})] {
        assert!(serde_json::from_value::<Request>(json!({"method":"pinChatTopic","params":params})).is_err());
    }
    for bad in [json!(null),json!("7322096"),json!(7322096.0),json!(-1),json!(4294967296_u64)] {
        assert!(serde_json::from_value::<Request>(json!({"method":"createChatTopic","params":{
            "thread":{"accountId":"owner","chatId":"chat","topicId":null},"title":"name","iconColor":bad,"actionContext":"opaque"}})).is_err());
    }
    for id in ["0","01","+1","-1","2147483648","local:1",""] {assert!(!valid_topic(id));}
    assert!(valid_topic("2147483647"));assert!(!valid_title(&"😀".repeat(33)));assert!(valid_title(&"😀".repeat(32)));
    assert!(!valid_title(" \n\t"));
}

use crate::App;
use ch_core::{host::MemorySecretStore,runtime::{CoreConfig,NewAccount,SpecDefaults}};
use std::{path::{Path,PathBuf},sync::{Condvar,atomic::{AtomicUsize,Ordering}}};
use tokio::sync::Notify;

fn config(root:&Path)->CoreConfig {
    let mut config=CoreConfig::new(root,Arc::new(MemorySecretStore::new()));
    config.host.env.insert("CH_TOPIC_TRACE".into(),root.join("trace.jsonl").to_string_lossy().into_owned());
    config.host.env.insert("CH_DATA_DIR".into(),root.to_string_lossy().into_owned());
    for key in ["HOME","XDG_CONFIG_HOME","XDG_DATA_HOME","XDG_STATE_HOME","XDG_CACHE_HOME","XDG_RUNTIME_DIR"] {
        let path=root.join(key);std::fs::create_dir_all(&path).unwrap();config.host.env.insert(key.into(),path.to_string_lossy().into_owned());
    }config
}
async fn fixture(mode:&str)->(PathBuf,Arc<App>,Thread) {
    let temp=tempfile::tempdir().unwrap();let root=temp.path().to_owned();let folder=root.join("plugins/topic_actions");std::fs::create_dir_all(&folder).unwrap();
    let script=Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/topic_management_plugin.py");
    std::fs::write(folder.join("plugin.json"),json!({"id":"topic_actions","name":"Topic action fixture","version":"0.0.1","api_version":"1.0.0",
        "entry":["python3","-B","-s",script,mode],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
    let app=Arc::new(App::open(config(&root),Some(temp)).await.unwrap());app.core.accounts().set_spec_defaults(SpecDefaults {ghost:true,..Default::default()});
    app.core.accounts().add(NewAccount::new("topic_actions").id("owner")).await.unwrap();
    let thread=Thread {account_id:"owner".into(),chat_id:"chat".into(),topic_id:None};seed(&app,&thread).await;(root,app,thread)
}
async fn seed(app:&App,thread:&Thread) {
    let thread=thread.clone();app.read(move|db| {
        let chat=ch_db::insert_conversation(db.conn(),&ConversationRow {account_id:thread.account_id,chat_id:thread.chat_id,kind:"group".into(),is_forum:Some(true),created_at:1,..Default::default()})?;
        ch_db::insert_topic(db.conn(),&TopicRow {conversation_id:chat,topic_id:"2".into(),title:"Old cached topic".into(),created_at:1,icon_custom_emoji_id:Some("42".into()),..Default::default()})?;
        ch_db::set_draft(db.conn(),&ch_db::DraftRow {conversation_id:chat,topic_id:"2".into(),text:"Independent draft".into(),updated_at:1,..Default::default()})?;
        Ok(())
    }).await.unwrap();
}
async fn page(app:&App,thread:&Thread)->Value {
    let result=app.request(json!({"method":"listChatTopics","params":{"thread":thread,"source":"remote","limit":32,"cursor":null}})).await;
    assert_eq!(result["ok"],true,"{result}");result["value"].clone()
}
async fn proof(app:&App,thread:&Thread)->String {page(app,thread).await["actionContext"].as_str().unwrap().to_owned()}
async fn create(app:&App,thread:&Thread,token:&str,title:&str)->Value {
    app.request(json!({"method":"createChatTopic","params":{"thread":thread,"title":title,"iconColor":COLORS[0],"actionContext":token}})).await
}
async fn edit(app:&App,parent:&Thread,id:&str,token:&str,patch:Value)->Value {
    let thread=Thread {topic_id:Some(id.into()),..parent.clone()};
    app.request(json!({"method":"editChatTopic","params":{"thread":thread,"patch":patch,"actionContext":token}})).await
}
async fn pin(app:&App,parent:&Thread,id:&str,token:&str,pinned:bool)->Value {
    let thread=Thread {topic_id:Some(id.into()),..parent.clone()};
    app.request(json!({"method":"pinChatTopic","params":{"thread":thread,"pinned":pinned,"actionContext":token}})).await
}
fn trace(app:&App)->Vec<Value> {
    std::fs::read_to_string(app.core.data_dir().join("trace.jsonl")).unwrap_or_default().lines().map(|line|serde_json::from_str(line).unwrap()).collect()
}
fn writes(app:&App)->Vec<Value> {trace(app).into_iter().filter(|row|matches!(row["method"].as_str(),Some("topics.create"|"topics.edit"|"topics.pin"))).collect()}
async fn wait_for(mut condition:impl FnMut()->bool) {
    tokio::time::timeout(Duration::from_secs(5),async {while !condition() {tokio::time::sleep(Duration::from_millis(5)).await;}}).await.unwrap();
}
async fn release(app:&App) {
    let _:Value=app.core.host().call("topic_actions","messages.fetch_recent",&json!({"account_id":"owner","chat_id":"fixture-release","limit":1})).await.unwrap();
}
async fn row(app:&App,id:&str)->Option<TopicRow> {
    let id=id.to_owned();app.read(move|db| {let chat=ch_db::conversation_rowid(db.conn(),"owner","chat")?.unwrap();Ok(ch_db::get_topic(db.conn(),chat,&id)?)}).await.unwrap()
}
async fn footprint(app:&App)->Vec<i64> {app.read(|db| {
    let mut rows=Vec::new();for table in ["message","outbox","media_file","message_version","draft"] {
        rows.push(db.conn().query_row(&format!("SELECT count(*) FROM {table}"),[],|row|row.get(0)).map_err(ch_db::Error::from)?);
    }Ok(rows)
}).await.unwrap()}
#[derive(Default)]
struct Gate {reached:Notify,count:AtomicUsize,open:Mutex<bool>,release:Condvar}
impl Gate {
    fn hold(&self) {
        self.count.fetch_add(1,Ordering::SeqCst);self.reached.notify_waiters();
        let mut open=self.open.lock().unwrap_or_else(|error|error.into_inner());while !*open {open=self.release.wait(open).unwrap_or_else(|error|error.into_inner());}
    }
    async fn reached(&self) {wait_for(||self.count.load(Ordering::SeqCst)>0).await;}
    fn release(&self) {*self.open.lock().unwrap_or_else(|error|error.into_inner())=true;self.release.notify_all();}
}
// Only this test-owned wrapper releases on unwind. Blocking callbacks retain
// the inner Arc and cannot accidentally keep the release guard alive forever.
struct Checkpoint {gate:Arc<Gate>}
impl std::ops::Deref for Checkpoint {type Target=Gate;fn deref(&self)->&Gate {&self.gate}}
impl Drop for Checkpoint {fn drop(&mut self) {self.gate.release();}}
fn checkpoint(app:&App,phase:&'static str)->Checkpoint {
    let gate=Arc::new(Gate::default());let callback=gate.clone();
    *app.pinned.checkpoint.lock().unwrap()=Some(Arc::new(move|at|if at==phase {callback.hold();}));Checkpoint {gate}
}
fn clear_checkpoint(app:&App) {*app.pinned.checkpoint.lock().unwrap()=None;}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_create_and_acknowledged_edit_pin_return_literal_safe_metadata_without_other_writes() {
    let (_root,app,thread)=fixture("good").await;let before=footprint(&app).await;let token=proof(&app,&thread).await;
    let title="  Literal <topic> 😀  ";let result=create(&app,&thread,&token,title).await;assert_eq!(result["ok"],true,"{result}");
    let created=&result["value"];assert_eq!(created["thread"]["topicId"],"11");assert_eq!(created["title"],title);assert_eq!(created["unreadCount"],"19");
    assert_eq!(created["unreadMentions"],"3");assert_eq!(created["unreadReactions"],"7");assert_eq!(created["lastMessageAt"],"-1");assert_eq!(created.as_object().unwrap().len(),14);
    for secret in ["draft","ext","rowKey","actionContext","ownerContext","/synthetic/private","private-hash"] {assert!(!created.to_string().contains(secret));}
    assert!(row(&app,"11").await.unwrap().ext.is_none());assert_eq!(footprint(&app).await,before);
    assert_eq!(writes(&app)[0]["params"],json!({"account_id":"owner","chat_id":"chat","title":title,"icon_color":COLORS[0]}));
    let token=proof(&app,&thread).await;let result=edit(&app,&thread,"2",&token,json!({"title":" Renamed literal "})).await;
    assert_eq!(result["ok"],true,"{result}");assert_eq!(result["value"]["title"]," Renamed literal ");assert_eq!(result["value"]["iconCustomEmojiId"],"42");
    for closed in [true,false] {
        let token=proof(&app,&thread).await;let result=edit(&app,&thread,"2",&token,json!({"closed":closed})).await;
        assert_eq!(result["ok"],true,"{result}");assert_eq!(result["value"]["closed"],closed);
    }
    for pinned in [true,false,false] { // The final matching no-op still traverses a real metadata ACK.
        let token=proof(&app,&thread).await;let result=pin(&app,&thread,"2",&token,pinned).await;
        assert_eq!(result["ok"],true,"{result}");assert_eq!(result["value"]["pinned"],pinned);
    }
    let token=proof(&app,&thread).await;let result=edit(&app,&thread,"1",&token,json!({"hidden":true})).await;
    assert_eq!(result["ok"],true,"{result}");assert_eq!(result["value"]["hidden"],true);assert_eq!(result["value"]["closed"],true);
    assert_eq!(trace(&app).iter().filter(|row|row.get("ack").is_some()).count(),7);assert_eq!(footprint(&app).await,before);
    app.read(|db| {let chat=ch_db::conversation_rowid(db.conn(),"owner","chat")?.unwrap();assert_eq!(ch_db::get_draft(db.conn(),chat,"2")?.unwrap().text,"Independent draft");Ok(())}).await.unwrap();
    app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn proofs_are_one_use_exact_page_scope_with_null_cache_and_honest_capacity() {
    let (_root,app,thread)=fixture("good").await;
    let cache=app.request(json!({"method":"listChatTopics","params":{"thread":thread,"source":"cache","limit":32,"cursor":null}})).await;
    assert_eq!(cache["ok"],true);assert!(cache["value"]["actionContext"].is_null());
    let narrow=app.request(json!({"method":"listChatTopics","params":{"thread":thread,"source":"remote","limit":1,"cursor":null}})).await;
    assert_eq!(narrow["ok"],true);let narrow_token=narrow["value"]["actionContext"].as_str().unwrap();
    // Topic2 exists in the cache, but this exact page issued only General.
    assert_eq!(pin(&app,&thread,"2",narrow_token,true).await["error"]["code"],"conflict");
    assert_eq!(create(&app,&thread,narrow_token,"Parent-only creation proof").await["ok"],true);
    let token=proof(&app,&thread).await;
    let foreign=Thread {chat_id:"other-forum".into(),..thread.clone()};seed(&app,&foreign).await;
    assert_eq!(create(&app,&foreign,&token,"Foreign page proof").await["error"]["code"],"conflict");
    assert_eq!(edit(&app,&thread,"3",&token,json!({"closed":true})).await["error"]["code"],"conflict");
    assert_eq!(pin(&app,&thread,"2",&token,true).await["ok"],true);
    assert_eq!(pin(&app,&thread,"2",&token,false).await["error"]["code"],"conflict");assert_eq!(writes(&app).len(),2);
    let token=proof(&app,&thread).await;
    {let mut actions=app.pinned.topic_actions.lock().unwrap();actions.proofs.get_mut(&token).unwrap().expires=Instant::now()-Duration::from_secs(1);}
    assert_eq!(create(&app,&thread,&token,"expired").await["error"]["code"],"conflict");
    let mut first=None;for _ in 0..PROOFS {let token=proof(&app,&thread).await;if first.is_none() {first=Some(token);}}
    let full=page(&app,&thread).await;assert!(full["actionContext"].is_null());assert_eq!(full["items"].as_array().unwrap().len(),2);
    assert_eq!(app.pinned.topic_actions.lock().unwrap().proofs.len(),PROOFS);
    assert_eq!(create(&app,&thread,first.as_deref().unwrap(),"First live proof survives capacity").await["ok"],true);
    assert!(page(&app,&thread).await["actionContext"].is_string());app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn invalid_intents_and_unsupported_capability_never_enter_native_mutation() {
    let (_root,app,thread)=fixture("good").await;let token=proof(&app,&thread).await;
    for (id,patch) in [("2",json!({"hidden":false})),("01",json!({"closed":true})),("2",json!({"title":"  "}))] {
        assert_eq!(edit(&app,&thread,id,&token,patch).await["error"]["code"],"invalid_request");
    }
    for title in [" ".to_owned(),"😀".repeat(33)] {assert_eq!(create(&app,&thread,&token,&title).await["error"]["code"],"invalid_request");}
    for color in [0,0xffffff,0x6fb9f1] {
        let result=app.request(json!({"method":"createChatTopic","params":{"thread":thread,"title":"name","iconColor":color,"actionContext":token}})).await;
        assert_eq!(result["error"]["code"],"invalid_request");
    }
    assert!(writes(&app).is_empty());assert_eq!(create(&app,&thread,&token,"valid after invalid inputs").await["ok"],true);app.shutdown().await;
    let (_root,app,thread)=fixture("unsupported").await;let token=proof(&app,&thread).await;
    assert_eq!(create(&app,&thread,&token,"unsupported").await["error"]["code"],"unsupported");assert!(writes(&app).is_empty());
    assert_eq!(create(&app,&thread,&token,"consumed").await["error"]["code"],"conflict");app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn possible_writes_require_exact_canonical_topic_or_matching_acknowledged_metadata() {
    for mode in ["partial","foreign","overflow","bad-title","bad-color","bad-id","unknown"] {
        let (_root,app,thread)=fixture(mode).await;let token=proof(&app,&thread).await;let before=footprint(&app).await;
        let result=create(&app,&thread,&token,"Actual title").await;assert_eq!(result["error"]["outcomeUnknown"],true,"{mode}: {result}");
        assert!(row(&app,"11").await.is_none());assert_eq!(writes(&app).len(),1);assert_eq!(footprint(&app).await,before);
        assert_eq!(create(&app,&thread,&token,"Never replay").await["error"]["code"],"conflict");app.shutdown().await;
    }
    for mode in ["empty-no-metadata","malformed"] {
        let (_root,app,thread)=fixture(mode).await;let token=proof(&app,&thread).await;
        let result=pin(&app,&thread,"2",&token,true).await;assert_eq!(result["error"]["outcomeUnknown"],true,"{mode}: {result}");
        assert!(!row(&app,"2").await.unwrap().pinned);assert_eq!(writes(&app).len(),1);app.shutdown().await;
    }
    let (_root,app,thread)=fixture("refuse").await;let token=proof(&app,&thread).await;let result=create(&app,&thread,&token,"Refused").await;
    assert_eq!(result["ok"],false);assert!(result["error"].get("outcomeUnknown").is_none());assert_eq!(writes(&app).len(),1);app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn parent_topic_and_equal_birth_owner_replacement_cannot_adopt_original_proof() {
    for replacement in ["parent","forum","topic","owner","run","caps"] {
        let (_root,app,thread)=fixture("good").await;let token=proof(&app,&thread).await;
        match replacement {
            "parent"=>app.read(|db| {db.conn().execute("UPDATE conversation SET created_at=created_at+1 WHERE chat_id='chat'",[]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap(),
            "forum"=>app.read(|db| {db.conn().execute("UPDATE conversation SET is_forum=0 WHERE chat_id='chat'",[]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap(),
            "topic"=>app.read(|db| {db.conn().execute("UPDATE topic SET created_at=created_at+1 WHERE topic_id='2'",[]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap(),
            "owner"=>{
                let old=app.core.accounts().storage_observation_for("owner").await.unwrap();let birth=old.owner().created_at;
                app.core.accounts().remove("owner").await.unwrap();
                app.core.accounts().add(NewAccount::new("topic_actions").id("owner").no_start()).await.unwrap();
                app.read(move|db| {db.conn().execute("UPDATE account SET created_at=?1 WHERE account_id='owner'",[birth]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap();
                seed(&app,&thread).await;let fresh=app.core.accounts().storage_observation_for("owner").await.unwrap();
                assert_ne!(old,fresh);assert_eq!(old.owner().created_at,fresh.owner().created_at);
            },
            "run"=>{app.core.host().stop_account("topic_actions","owner").await.unwrap();app.core.accounts().start("owner").await.unwrap();},
            // A physically reinitialized plugin replaces both its handshake Arc
            // and run. This old proof cannot migrate to either new identity.
            "caps"=>{app.core.host().restart_plugin("topic_actions").await.unwrap();},
            _=>unreachable!(),
        }
        let result=pin(&app,&thread,"2",&token,true).await;assert_eq!(result["ok"],false,"{replacement}: {result}");assert!(writes(&app).is_empty());app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn busy_forum_nonadmission_preserves_second_proof_and_never_queues() {
    let (_root,app,thread)=fixture("hold").await;let first=proof(&app,&thread).await;let second=proof(&app,&thread).await;
    let caller={let app=app.clone();let thread=thread.clone();tokio::spawn(async move{create(&app,&thread,&first,"First").await})};
    wait_for(||writes(&app).len()==1).await;caller.abort();assert!(caller.await.unwrap_err().is_cancelled());
    let busy=create(&app,&thread,&second,"Second").await;assert_eq!(busy["error"]["code"],"conflict");assert_eq!(writes(&app).len(),1);
    assert_eq!(app.pinned.slots.available_permits(),JOBS as usize-1);
    assert!(app.pinned.topic_actions.lock().unwrap().proofs.contains_key(&second));release(&app).await;
    wait_for(||app.pinned.slots.available_permits()==JOBS as usize).await;
    let caller={let app=app.clone();let thread=thread.clone();tokio::spawn(async move{create(&app,&thread,&second,"Second").await})};
    wait_for(||writes(&app).len()==2).await;release(&app).await;let result=caller.await.unwrap();assert_eq!(result["ok"],true,"{result}");app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn four_actual_global_jobs_hold_after_caller_loss_and_fifth_does_not_consume_proof() {
    let (_root,app,parent)=fixture("hold").await;let mut scopes=Vec::new();
    for index in 0..5 {
        let thread=Thread {chat_id:format!("forum-{index}"),..parent.clone()};seed(&app,&thread).await;let token=proof(&app,&thread).await;scopes.push((thread,token));
    }
    let mut callers=Vec::new();for (thread,token) in scopes.iter().take(4) {
        // Each spawned caller owns its scope beyond this borrowed iteration.
        let owned_thread=thread.clone();let owned_token=token.clone();let app=app.clone();
        callers.push(tokio::spawn(async move{create(&app,&owned_thread,&owned_token,"Held").await}));
    }
    wait_for(||writes(&app).len()==4).await;for caller in callers {caller.abort();let _=caller.await;}
    assert_eq!(app.pinned.slots.available_permits(),0);
    let (thread,token)=scopes[4].clone();assert_eq!(create(&app,&thread,&token,"Fifth").await["error"]["code"],"conflict");
    assert_eq!(writes(&app).len(),4);assert!(app.pinned.topic_actions.lock().unwrap().proofs.contains_key(&token));
    release(&app).await;wait_for(||app.pinned.slots.available_permits()==JOBS as usize).await;
    let caller={let app=app.clone();tokio::spawn(async move{create(&app,&thread,&token,"Fifth").await})};
    wait_for(||writes(&app).len()==5).await;release(&app).await;assert_eq!(caller.await.unwrap()["ok"],true);app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn changed_original_run_after_actual_native_write_is_unknown_without_replay() {
    let (_root,app,thread)=fixture("hold").await;let token=proof(&app,&thread).await;
    let caller={let app=app.clone();let thread=thread.clone();tokio::spawn(async move{create(&app,&thread,&token,"May exist").await})};
    wait_for(||writes(&app).len()==1).await;app.core.host().stop_account("topic_actions","owner").await.unwrap();
    assert!(!caller.is_finished());assert_eq!(app.pinned.slots.available_permits(),JOBS as usize-1);
    // The fixture accepts this test-only release despite the stopped account.
    // Host correctly refuses account-scoped release on a stopped run, so restart
    // only the native interval; the held reply still belongs to the old token.
    app.core.accounts().start("owner").await.unwrap();release(&app).await;
    let result=caller.await.unwrap();assert_eq!(result["error"]["outcomeUnknown"],true,"{result}");
    assert!(row(&app,"11").await.is_none());assert_eq!(writes(&app).len(),1);app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn canonical_create_commit_storage_error_rolls_back_and_never_returns_success_or_replays() {
    let (_root,app,thread)=fixture("good").await;let token=proof(&app,&thread).await;let before=footprint(&app).await;
    app.read(|db| {db.conn().execute_batch("CREATE TRIGGER reject_created_topic BEFORE INSERT ON topic WHEN NEW.topic_id='11' BEGIN SELECT RAISE(ABORT,'synthetic actual storage refusal'); END;").map_err(ch_db::Error::from)?;Ok(())}).await.unwrap();
    let result=create(&app,&thread,&token,"Native creation may exist").await;assert_eq!(result["error"]["outcomeUnknown"],true,"{result}");
    assert!(row(&app,"11").await.is_none());assert_eq!(footprint(&app).await,before);assert_eq!(writes(&app).len(),1);
    assert_eq!(create(&app,&thread,&token,"Never replay").await["error"]["code"],"conflict");app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn lost_caller_does_not_release_real_metadata_ack_or_forum_admission() {
    let (_root,app,thread)=fixture("good").await;let first=proof(&app,&thread).await;let second=proof(&app,&thread).await;
    let gate=Checkpoint {gate:Arc::new(Gate::default())};let captured=gate.gate.clone();
    // Actual native metadata delivery needs this same ingest writer. Keep its
    // real callback occupied; no fabricated ACK or synthetic outcome counter.
    let writer={let core=app.core.clone();tokio::spawn(async move{core.ingest().with_ingest(move|_|captured.hold()).await})};gate.reached().await;
    let caller={let app=app.clone();let thread=thread.clone();tokio::spawn(async move{pin(&app,&thread,"2",&first,true).await})};
    wait_for(||trace(&app).iter().any(|row|row.get("metadata").is_some())).await;assert!(!caller.is_finished());
    caller.abort();let _=caller.await;assert_eq!(app.pinned.slots.available_permits(),JOBS as usize-1);
    assert!(!trace(&app).iter().any(|row|row.get("ack").is_some()));
    assert_eq!(pin(&app,&thread,"2",&second,false).await["error"]["code"],"conflict");assert_eq!(writes(&app).len(),1);
    gate.release();writer.await.unwrap().unwrap();wait_for(||app.pinned.slots.available_permits()==JOBS as usize).await;
    assert!(row(&app,"2").await.unwrap().pinned);assert_eq!(trace(&app).iter().filter(|row|row.get("ack").is_some()).count(),1);
    assert_eq!(pin(&app,&thread,"2",&second,false).await["ok"],true);app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn final_projection_keeps_actual_binding_until_original_owner_removal_finishes() {
    let (_root,app,thread)=fixture("good").await;let token=proof(&app,&thread).await;
    let owner=app.core.accounts().storage_observation_for("owner").await.unwrap();
    let directory=app.core.host().config().state_dir("owner").parent().unwrap().to_owned();
    let gate=checkpoint(&app,"topic_action_projected");
    let caller={let app=app.clone();let thread=thread.clone();tokio::spawn(async move{pin(&app,&thread,"2",&token,true).await})};gate.reached().await;
    caller.abort();let _=caller.await;let removing={let app=app.clone();tokio::spawn(async move{app.core.accounts().remove("owner").await})};
    tokio::time::timeout(Duration::from_secs(5),owner.revocation().cancelled()).await.unwrap();
    assert!(!removing.is_finished());assert!(directory.is_dir());assert_eq!(app.pinned.slots.available_permits(),JOBS as usize-1);
    gate.release();tokio::time::timeout(Duration::from_secs(5),removing).await.unwrap().unwrap().unwrap();clear_checkpoint(&app);
    wait_for(||app.pinned.slots.available_permits()==JOBS as usize).await;assert!(!directory.exists());
    // Confirmed account removal completes before independent Core teardown.
    app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_create_commit_and_directory_drain_survive_cancelled_shutdown_waiter() {
    let (root,app,thread)=fixture("good").await;let token=proof(&app,&thread).await;let demo=app._demo.clone();
    let retained_core=app.core.clone();let retained_service=app.pinned.clone();let gate=checkpoint(&app,"topic_action_commit");
    let caller={let app=app.clone();let thread=thread.clone();tokio::spawn(async move{create(&app,&thread,&token,"May exist natively").await})};gate.reached().await;
    let closing={let app=app.clone();tokio::spawn(async move{app.shutdown().await})};
    tokio::time::timeout(Duration::from_secs(5),app.pinned.stop.cancelled()).await.unwrap();assert!(!closing.is_finished());
    closing.abort();let _=closing.await;assert!(App::open(config(&root),None).await.is_err());assert_eq!(app.pinned.slots.available_permits(),JOBS as usize-1);
    gate.release();let result=caller.await.unwrap();assert_eq!(result["error"]["outcomeUnknown"],true,"{result}");
    tokio::time::timeout(Duration::from_secs(5),app.shutdown()).await.unwrap();clear_checkpoint(&app);assert_eq!(app.pinned.slots.available_permits(),JOBS as usize);
    assert!(row(&app,"11").await.is_none());drop(app);assert!(App::open(config(&root),None).await.is_err());
    drop(retained_service);assert!(App::open(config(&root),None).await.is_err());drop(retained_core);
    let reopened=App::open(config(&root),None).await.unwrap();reopened.shutdown().await;drop(reopened);drop(demo);
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn possible_write_reply_cannot_adopt_replaced_topic_parent_or_equal_birth_owner() {
    for replacement in ["topic","parent","owner"] {
        let (_root,app,thread)=fixture("good").await;let token=proof(&app,&thread).await;
        let old=app.core.accounts().storage_observation_for("owner").await.unwrap();let birth=old.owner().created_at;
        let gate=checkpoint(&app,"topic_action_reply");
        let caller={let app=app.clone();let thread=thread.clone();tokio::spawn(async move{pin(&app,&thread,"2",&token,true).await})};gate.reached().await;
        match replacement {
            "topic"=>app.read(|db| {db.conn().execute("UPDATE topic SET created_at=created_at+1 WHERE topic_id='2'",[]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap(),
            "parent"=>app.read(|db| {db.conn().execute("UPDATE conversation SET created_at=created_at+1 WHERE chat_id='chat'",[]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap(),
            "owner"=>{
                app.core.accounts().remove("owner").await.unwrap();app.core.accounts().add(NewAccount::new("topic_actions").id("owner").no_start()).await.unwrap();
                app.read(move|db| {db.conn().execute("UPDATE account SET created_at=?1 WHERE account_id='owner'",[birth]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap();seed(&app,&thread).await;
                let fresh=app.core.accounts().storage_observation_for("owner").await.unwrap();assert_ne!(old,fresh);assert_eq!(old.owner().created_at,fresh.owner().created_at);
            },_=>unreachable!(),
        }
        gate.release();let result=caller.await.unwrap();clear_checkpoint(&app);assert_eq!(result["error"]["outcomeUnknown"],true,"{replacement}: {result}");
        assert_eq!(writes(&app).len(),1);if replacement=="owner" {assert!(!row(&app,"2").await.unwrap().pinned);}app.shutdown().await;
    }
}
