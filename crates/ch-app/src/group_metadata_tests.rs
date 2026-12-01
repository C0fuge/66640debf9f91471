//! Actual synthetic process/Host requests in isolated storage; run in cloud only.
use super::*;
use crate::wire::Request;
use ch_core::{host::MemorySecretStore,runtime::{CoreConfig,NewAccount,SpecDefaults}};
use std::path::Path;
async fn fixture(mode:&str)->(Arc<App>,Thread) {
    let temp=tempfile::tempdir().unwrap();let root=temp.path();let plugin=root.join("plugins/group_fixture");std::fs::create_dir_all(&plugin).unwrap();
    let script=Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/group_metadata_plugin.py");
    std::fs::write(plugin.join("plugin.json"),json!({"id":"group_fixture","name":"Synthetic group metadata","version":"0.0.0","api_version":"1.3.0","entry":["python3","-B","-s",script,mode],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
    let mut config=CoreConfig::new(root,Arc::new(MemorySecretStore::new()));config.host.env.insert("CH_GROUP_TRACE".into(),root.join("trace.jsonl").to_string_lossy().into_owned());
    for key in ["CH_DATA_DIR","HOME","XDG_CONFIG_HOME","XDG_DATA_HOME","XDG_STATE_HOME","XDG_CACHE_HOME","XDG_RUNTIME_DIR"] {let path=root.join(key);std::fs::create_dir_all(&path).unwrap();config.host.env.insert(key.into(),path.to_string_lossy().into_owned());}
    let app=Arc::new(App::open(config,Some(temp)).await.unwrap());app.core.accounts().set_spec_defaults(SpecDefaults {ghost:true,..Default::default()});let mut changes=app.core.subscribe();
    app.core.accounts().add(NewAccount::new("group_fixture").id("owner")).await.unwrap();
    wait_step(async {loop {if let ch_core::runtime::CoreChange::Ingested {applied,..}=changes.recv().await.unwrap()
        &&applied.account_id=="owner"&&applied.changes.iter().any(|change|matches!(change,ch_core::ingest::Change::AccountStatus {state,me,..} if state=="connected"&&me.as_deref()==Some("self"))) {break;}}}).await;
    app.core.ingest().with_ingest(|ingest|->ch_db::Result<()> {let tx=ingest.db().transaction()?;
        for (chat,kind) in [("group","group"),("other","group"),("channel","channel"),("dm","dm")] {ch_db::insert_conversation(&tx,&ConversationRow {account_id:"owner".into(),chat_id:chat.into(),kind:kind.into(),title:Some("Cached title".into()),about:Some("Cached about".into()),created_at:1,..Default::default()})?;}
        tx.commit()?;Ok(())
    }).await.unwrap().unwrap();
    (app,Thread {account_id:"owner".into(),chat_id:"group".into(),topic_id:None})
}
async fn wait_step<T>(future:impl std::future::Future<Output=T>)->T {tokio::time::timeout(Duration::from_secs(5),future).await.unwrap()}
async fn wait(mut condition:impl FnMut()->bool) {wait_step(async {while !condition() {tokio::task::yield_now().await;}}).await;}
async fn call(app:&App,method:&str,params:Value)->Value {app.request(json!({"method":method,"params":params})).await}
async fn read(app:&App,thread:&Thread)->Value {call(app,"readGroupMetadata",json!({"thread":thread})).await}
async fn change(app:&App,thread:&Thread,context:&Value,field:&str,value:Value)->Value {let method=if field=="title" {"setGroupTitle"}else{"setGroupAbout"};let mut params=json!({"thread":thread,"context":context});params[field]=value;call(app,method,params).await}
async fn flags(app:&App,thread:&Thread)->Value {call(app,"refreshChatFlags",json!({"thread":thread})).await}
fn trace(app:&App)->Vec<Value> {std::fs::read_to_string(app.core.data_dir().join("trace.jsonl")).unwrap_or_default().lines().map(|line|serde_json::from_str(line).unwrap()).collect()}
fn calls(app:&App,method:&str)->usize {trace(app).iter().filter(|row|row["method"]==method).count()}
async fn control(app:&App,command:&str) {let _:Value=app.core.host().call("group_fixture","messages.fetch_recent",&json!({"account_id":"owner","chat_id":command,"limit":1})).await.unwrap();}
async fn cached(app:&App,thread:&Thread)->ConversationRow {let thread=thread.clone();app.read(move|db|Ok(ch_db::get_conversation(db.conn(),&thread.account_id,&thread.chat_id)?.unwrap())).await.unwrap()}
fn refused(reply:&Value) {assert_eq!(reply["ok"],false,"{reply}");assert!(reply["error"].get("outcomeUnknown").is_none(),"{reply}");}
#[test]
fn exact_wire_and_local_scalar_bounds() {
    let thread=json!({"accountId":"a","chatId":"g","topicId":null});
    for (method,params) in [("readGroupMetadata",json!({"thread":thread})),("setGroupTitle",json!({"thread":thread,"context":"c","title":"title"})),("setGroupAbout",json!({"thread":thread,"context":"c","about":""}))] {
        assert!(serde_json::from_value::<Request>(json!({"method":method,"params":params})).is_ok());
        for field in params.as_object().unwrap().keys() {let mut missing=params.clone();missing.as_object_mut().unwrap().remove(field);assert!(serde_json::from_value::<Request>(json!({"method":method,"params":missing})).is_err());}
        if method!="readGroupMetadata" {let mut null=params;null[if method=="setGroupTitle" {"title"}else{"about"}]=Value::Null;assert!(serde_json::from_value::<Request>(json!({"method":method,"params":null})).is_err());}
    }
    assert!(text(&"😀".repeat(64),128,true));assert!(!text(&"😀".repeat(65),128,true));assert!(!text("  ",128,true));assert!(!text("a\0b",255,false));assert!(text("",255,false));assert!(text(&"x".repeat(255),255,false));assert!(!text(&"x".repeat(256),255,false));
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn fresh_metadata_and_two_independent_acknowledgements_never_upsert_cached_labels() {
    let (app,thread)=fixture("good").await;let before=cached(&app,&thread).await;let page=read(&app,&thread).await;assert_eq!(page["ok"],true,"{page}");
    let page=&page["value"];assert_eq!(page.as_object().unwrap().len(),7);assert_eq!(page["title"],"Native title");assert_eq!(page["about"],"Native about");assert_eq!(page["kind"],"basicGroup");assert_eq!(page["canEditTitle"],true);
    assert_eq!(change(&app,&thread,&page["context"],"title",json!("  Exact 😀  ")).await,json!({"ok":true,"value":null}));
    refused(&change(&app,&thread,&page["context"],"about",json!("old proof")).await);assert_eq!(calls(&app,"group.edit_title"),1);assert_eq!(calls(&app,"group.edit_about"),0);
    let page=read(&app,&thread).await;assert_eq!(page["value"]["title"],"  Exact 😀  ");assert_eq!(change(&app,&thread,&page["value"]["context"],"about",json!("")).await["ok"],true);
    let writes=trace(&app);assert_eq!(writes.iter().find(|row|row["method"]=="group.edit_title").unwrap()["params"],json!({"account_id":"owner","chat_id":"group","title":"  Exact 😀  "}));assert_eq!(writes.iter().find(|row|row["method"]=="group.edit_about").unwrap()["params"]["about"],"");
    assert_eq!(cached(&app,&thread).await,before);let fresh=read(&app,&thread).await;assert_eq!(fresh["value"]["about"],"");
    let channel=Thread {chat_id:"channel".into(),..thread.clone()};assert_eq!(read(&app,&channel).await["value"]["kind"],"broadcast");app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn readonly_and_unknown_observations_do_not_merge_cached_fields_or_make_proofs() {
    for mode in ["readonly","no-edit-cap","no-extension","malformed-extension","missing-about","oversized-text"] {
        let (app,thread)=fixture(mode).await;let page=read(&app,&thread).await;assert_eq!(page["ok"],true,"{mode}: {page}");let view=&page["value"];
        assert!(view["context"].is_null());assert_eq!(view["canEditTitle"],false);assert_eq!(view["canEditAbout"],false);
        if matches!(mode,"readonly"|"no-edit-cap") {assert_eq!(view["title"],"Native title");assert_eq!(view["about"],"Native about");}else{for field in ["title","about","kind"] {assert!(view[field].is_null(),"{mode}: {page}");}}
        assert!(app.chat_flags.state().metadata.is_empty());assert_eq!(cached(&app,&thread).await.title.as_deref(),Some("Cached title"));app.shutdown().await;
    }
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn every_existing_reader_and_setting_writer_revokes_native_metadata_authority() {
    let (app,thread)=fixture("good").await;
    for setting in ["refresh","flag","mute","timer"] {
        let old_flags=flags(&app,&thread).await["value"].clone();let page=read(&app,&thread).await;let context=&page["value"]["context"];
        let result=match setting {
            "refresh"=>flags(&app,&thread).await,
            "flag"=>call(&app,"setChatFlag",json!({"thread":thread,"sessionId":old_flags["sessionId"],"contextToken":old_flags["contextToken"],"flag":"pinned","value":true})).await,
            "mute"=>call(&app,"setChatFlag",json!({"thread":thread,"sessionId":old_flags["sessionId"],"contextToken":old_flags["contextToken"],"flag":"muted","value":false,"muteUntil":null})).await,
            _=>call(&app,"setChatAutoDelete",json!({"thread":thread,"sessionId":old_flags["sessionId"],"contextToken":old_flags["contextToken"],"seconds":0})).await,
        };assert_eq!(result["ok"],true,"{setting}: {result}");refused(&change(&app,&thread,context,"title",json!("Changed")).await);
    }
    let page=read(&app,&thread).await;let other=Thread {chat_id:"other".into(),..thread.clone()};assert_eq!(read(&app,&other).await["ok"],true);refused(&change(&app,&thread,&page["value"]["context"],"title",json!("Changed")).await);assert_eq!(calls(&app,"group.edit_title"),0);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn exact_scope_original_row_expiry_full_self_and_registry_capacity() {
    let (app,thread)=fixture("good").await;
    for invalid in [Thread {topic_id:Some("2".into()),..thread.clone()},Thread {chat_id:"local:1".into(),..thread.clone()},Thread {chat_id:"dm".into(),..thread.clone()}] {refused(&read(&app,&invalid).await);}assert_eq!(calls(&app,"chats.get"),0);
    let page=read(&app,&thread).await;refused(&change(&app,&thread,&page["value"]["context"],"title",json!("Native title")).await);
    app.core.ingest().with_ingest(|ingest|ingest.db().conn().execute("UPDATE conversation SET created_at=created_at+1 WHERE chat_id='group'",[])).await.unwrap().unwrap();refused(&change(&app,&thread,&page["value"]["context"],"title",json!("Changed")).await);assert_eq!(calls(&app,"group.edit_title"),0);
    let started=Instant::now();let page=read(&app,&thread).await;let context=page["value"]["context"].as_str().unwrap();
    {let mut state=app.chat_flags.state();let proof=state.metadata.get_mut(context).unwrap();assert!(proof.expires>=started+TTL&&proof.expires<=Instant::now()+TTL);proof.expires=Instant::now()-Duration::from_secs(1);}
    refused(&change(&app,&thread,&json!(context),"title",json!("Changed")).await);
    let page=read(&app,&thread).await;let context=page["value"]["context"].as_str().unwrap();
    {let mut state=app.chat_flags.state();let proof=state.metadata[context].clone();for index in 1..LIMIT {state.metadata.insert(format!("synthetic-{index}"),proof.clone());}
        drop(state);let job=Job {original:proof.original.clone(),write:None,expires:proof.expires,deadline:tokio::time::Instant::now()+TTL};
        let saturated=app.chat_flags.metadata_review(&job,Some(proof.observed)).unwrap();assert!(saturated["context"].is_null());assert_eq!(saturated["canEditTitle"],false);assert_eq!(app.chat_flags.state().metadata.len(),LIMIT);assert!(app.chat_flags.state().metadata.contains_key(context));}
    control(&app,"new-self").await;wait(||app.core.host().account("group_fixture","owner").unwrap().me.unwrap().display_name.as_deref()==Some("Changed self, same ID")).await;
    refused(&change(&app,&thread,&json!(context),"title",json!("Changed")).await);assert_eq!(calls(&app,"group.edit_title"),0);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn lost_metadata_caller_keeps_account_lane_thread_lock_and_slot_until_actual_settlement() {
    let (app,thread)=fixture("good").await;let flags=flags(&app,&thread).await;let page=read(&app,&thread).await;control(&app,"hold").await;
    let owner=app.clone();let original=thread.clone();let context=page["value"]["context"].clone();let caller=tokio::spawn(async move{change(&owner,&original,&context,"title",json!("Changed")).await});wait(||calls(&app,"group.edit_title")==1).await;caller.abort();let _=caller.await;
    assert_eq!(app.chat_flags.slots.available_permits(),3);assert!(app.action_lock(&thread).await.is_err());
    let other=Thread {chat_id:"other".into(),..thread.clone()};refused(&read(&app,&other).await);refused(&call(&app,"refreshChatFlags",json!({"thread":other})).await);
    refused(&call(&app,"setChatFlag",json!({"thread":thread,"sessionId":flags["value"]["sessionId"],"contextToken":flags["value"]["contextToken"],"flag":"pinned","value":true})).await);
    control(&app,"release").await;wait(||app.chat_flags.slots.available_permits()==4).await;assert!(app.action_lock(&thread).await.is_ok());assert_eq!(calls(&app,"group.edit_title"),1);assert_eq!(read(&app,&thread).await["ok"],true);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn refusal_consumes_proof_and_unknown_stays_nonreplayable_without_cache_optimism() {
    for mode in ["denied","malformed-write"] {let (app,thread)=fixture(mode).await;let before=cached(&app,&thread).await;let page=read(&app,&thread).await;
        let reply=change(&app,&thread,&page["value"]["context"],"about",json!("Changed")).await;
        if mode=="denied" {refused(&reply);}else{assert_eq!(reply["error"]["outcomeUnknown"],true);assert_eq!(reply["error"]["retrySafe"],false);}
        refused(&change(&app,&thread,&page["value"]["context"],"about",json!("Changed")).await);assert_eq!(calls(&app,"group.edit_about"),1);assert_eq!(cached(&app,&thread).await,before);app.shutdown().await;
    }
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn shutdown_cancels_but_drains_actual_metadata_write_after_both_callers_are_lost() {
    let (app,thread)=fixture("hold-shutdown").await;let page=read(&app,&thread).await;control(&app,"hold").await;
    let owner=app.clone();let original=thread.clone();let context=page["value"]["context"].clone();
    let caller=tokio::spawn(async move{change(&owner,&original,&context,"about",json!("Changed")).await});wait(||calls(&app,"group.edit_about")==1).await;caller.abort();let _=caller.await;
    let closing={let app=app.clone();tokio::spawn(async move{app.shutdown().await})};
    wait(||trace(&app).iter().any(|row|row.get("cancel").is_some())).await;
    wait(||trace(&app).iter().any(|row|row["shutdownWaiting"]==true)).await;
    assert!(!closing.is_finished());closing.abort();let _=closing.await;
    assert_eq!(app.chat_flags.slots.available_permits(),3);assert!(app.action_lock(&thread).await.is_err());
    assert!(App::open(CoreConfig::new(app.core.data_dir(),Arc::new(MemorySecretStore::new())),None).await.is_err());
    // Shutdown correctly refuses new Host RPCs. Release the already-dispatched
    // native attempt through the fixture's isolated sideband, then join teardown.
    std::fs::write(app.core.data_dir().join("release-group-shutdown"),b"release").unwrap();
    wait_step(app.shutdown()).await;
    assert_eq!(app.chat_flags.slots.available_permits(),4);assert_eq!(calls(&app,"group.edit_about"),1);
    assert_eq!(trace(&app).iter().filter(|row|row["settledMethod"]=="group.edit_about").count(),1);
}
