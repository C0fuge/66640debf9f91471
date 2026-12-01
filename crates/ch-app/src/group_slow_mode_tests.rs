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
async fn read(app:&App,thread:&Thread)->Value {call(app,"readGroupSlowMode",json!({"thread":thread})).await}
async fn change(app:&App,thread:&Thread,context:&Value,seconds:Value)->Value {call(app,"setGroupSlowMode",json!({"thread":thread,"context":context,"seconds":seconds})).await}
async fn flags(app:&App,thread:&Thread)->Value {call(app,"refreshChatFlags",json!({"thread":thread})).await}
fn trace(app:&App)->Vec<Value> {std::fs::read_to_string(app.core.data_dir().join("trace.jsonl")).unwrap_or_default().lines().map(|line|serde_json::from_str(line).unwrap()).collect()}
fn calls(app:&App,method:&str)->usize {trace(app).iter().filter(|row|row["method"]==method).count()}
async fn control(app:&App,command:&str) {let _:Value=app.core.host().call("group_fixture","messages.fetch_recent",&json!({"account_id":"owner","chat_id":command,"limit":1})).await.unwrap();}
async fn cached(app:&App,thread:&Thread)->ConversationRow {let thread=thread.clone();app.read(move|db|Ok(ch_db::get_conversation(db.conn(),&thread.account_id,&thread.chat_id)?.unwrap())).await.unwrap()}
fn refused(reply:&Value) {assert_eq!(reply["ok"],false,"{reply}");assert!(reply["error"].get("outcomeUnknown").is_none(),"{reply}");}
#[test]
fn exact_slow_wire_and_captured_choice_validation() {
    let thread=json!({"accountId":"a","chatId":"g","topicId":null});
    for (method,params) in [("readGroupSlowMode",json!({"thread":thread})),("setGroupSlowMode",json!({"thread":thread,"context":"c","seconds":5}))] {
        assert!(serde_json::from_value::<Request>(json!({"method":method,"params":params})).is_ok());
        for field in params.as_object().unwrap().keys() {let mut missing=params.clone();missing.as_object_mut().unwrap().remove(field);assert!(serde_json::from_value::<Request>(json!({"method":method,"params":missing})).is_err());}
    }
    for seconds in [Value::Null,json!(true),json!(-1),json!(5.0),json!("5")] {assert!(serde_json::from_value::<Request>(json!({"method":"setGroupSlowMode","params":{"thread":thread,"context":"c","seconds":seconds}})).is_err());}
    let mut caps=Capabilities::new();assert!(choices(&caps).is_none());caps.enable("group.slow_mode");assert!(choices(&caps).is_none());
    for invalid in [json!({"choices":[0,10,30,60,300,900,3600]}),json!({"choices":[0,5,10,30,60,300,900,900]}),json!({"choices":[false,5,10,30,60,300,900,3600]}),json!({"choices":[0,5,10,30,60,300,900,2147483648u64]})] {caps.enable_with("group.slow_mode",&invalid);assert!(choices(&caps).is_none());}
    caps.enable_with("group.slow_mode",&json!({"choices":[3600,900,300,60,30,10,5,0]}));assert_eq!(choices(&caps).unwrap(),vec![3600,900,300,60,30,10,5,0]);
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn eight_choices_exact_fresh_values_and_independent_permission_never_upsert_cache() {
    let (app,thread)=fixture("slow-independent-rights").await;let before=cached(&app,&thread).await;
    for seconds in [0,5,10,30,60,300,900,3600] {
        let page=read(&app,&thread).await;assert_eq!(page["ok"],true,"{page}");let view=&page["value"];
        assert_eq!(view.as_object().unwrap().len(),6);assert_eq!(view["title"],"Native title");assert_eq!(view["choices"],json!([0,5,10,30,60,300,900,3600]));assert_eq!(view["canSet"],true);
        assert_eq!(change(&app,&thread,&view["context"],json!(seconds)).await,json!({"ok":true,"value":null}));
        refused(&change(&app,&thread,&view["context"],json!(seconds)).await);
        let write=trace(&app).into_iter().filter(|row|row["method"]=="group.set_slow_mode").last().unwrap();assert_eq!(write["params"],json!({"account_id":"owner","chat_id":"group","seconds":seconds}));
        assert_eq!(cached(&app,&thread).await,before);
    }
    assert_eq!(calls(&app,"group.set_slow_mode"),8);assert_eq!(calls(&app,"group.edit_title"),0);app.shutdown().await;
    for mode in ["slow-off","slow-unlisted","slow-no-edit-cap"] {let (app,thread)=fixture(mode).await;let view=read(&app,&thread).await["value"].clone();assert_eq!(view["seconds"],if mode=="slow-off" {0}else if mode=="slow-unlisted" {17}else{30});assert_eq!(view["canSet"],true);assert_eq!(change(&app,&thread,&view["context"],json!(5)).await["ok"],true);app.shutdown().await;}
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn unknown_readonly_and_malformed_capabilities_cannot_mint_authority() {
    for mode in ["slow-readonly","slow-missing","slow-no-extension","slow-malformed","slow-missing-title","slow-bool-cap","slow-bad-choices"] {
        let (app,thread)=fixture(mode).await;let page=read(&app,&thread).await;assert_eq!(page["ok"],true,"{mode}: {page}");let view=&page["value"];
        assert!(view["context"].is_null());assert_eq!(view["canSet"],false);assert!(app.chat_flags.state().slow_mode.is_empty());
        if matches!(mode,"slow-missing"|"slow-no-extension"|"slow-malformed") {assert!(view["seconds"].is_null());}else{assert_eq!(view["seconds"],30);}
        if matches!(mode,"slow-bool-cap"|"slow-bad-choices") {assert_eq!(view["choices"],json!([]));}
        assert_eq!(cached(&app,&thread).await.title.as_deref(),Some("Cached title"));app.shutdown().await;
    }
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn shared_reads_and_all_setting_metadata_writes_revoke_both_proof_families() {
    let (app,thread)=fixture("slow-good").await;
    for method in ["refreshChatFlags","readGroupMetadata","readGroupSlowMode"] {
        let old=read(&app,&thread).await;let fresh=call(&app,method,json!({"thread":thread})).await;assert_eq!(fresh["ok"],true);refused(&change(&app,&thread,&old["value"]["context"],json!(5)).await);
    }
    for setting in ["flag","mute","timer"] {
        let old_flags=flags(&app,&thread).await["value"].clone();let old=read(&app,&thread).await;
        let reply=if setting=="timer" {call(&app,"setChatAutoDelete",json!({"thread":thread,"sessionId":old_flags["sessionId"],"contextToken":old_flags["contextToken"],"seconds":0})).await}else{call(&app,"setChatFlag",if setting=="mute" {json!({"thread":thread,"sessionId":old_flags["sessionId"],"contextToken":old_flags["contextToken"],"flag":"muted","value":false,"muteUntil":null})}else{json!({"thread":thread,"sessionId":old_flags["sessionId"],"contextToken":old_flags["contextToken"],"flag":"pinned","value":true})}).await};
        assert_eq!(reply["ok"],true,"{reply}");refused(&change(&app,&thread,&old["value"]["context"],json!(5)).await);
    }
    // Metadata and slow-mode are distinct token namespaces, and each read replaces both.
    let metadata=call(&app,"readGroupMetadata",json!({"thread":thread})).await["value"].clone();refused(&change(&app,&thread,&metadata["context"],json!(5)).await);
    let slow=read(&app,&thread).await["value"].clone();refused(&call(&app,"setGroupTitle",json!({"thread":thread,"context":slow["context"],"title":"Changed"})).await);
    for method in ["setGroupTitle","setGroupAbout"] {
        let metadata=call(&app,"readGroupMetadata",json!({"thread":thread})).await["value"].clone();
        // Seed an isolated sibling proof to directly exercise writer admission revocation.
        let slow=read(&app,&thread).await["value"].clone();let proof=app.chat_flags.state().slow_mode[slow["context"].as_str().unwrap()].clone();
        let current=call(&app,"readGroupMetadata",json!({"thread":thread})).await["value"].clone();app.chat_flags.state().slow_mode.insert("sibling".into(),proof);
        let mut params=json!({"thread":thread,"context":current["context"]});params[if method=="setGroupTitle" {"title"}else{"about"}]=json!("Changed");assert_eq!(call(&app,method,params).await["ok"],true);
        assert!(app.chat_flags.state().slow_mode.is_empty());refused(&change(&app,&thread,&json!("sibling"),json!(5)).await);assert!(metadata["context"].is_string());
    }
    let old=read(&app,&thread).await;let dm=Thread {chat_id:"dm".into(),..thread.clone()};refused(&read(&app,&dm).await);refused(&change(&app,&thread,&old["value"]["context"],json!(5)).await);
    assert_eq!(calls(&app,"group.set_slow_mode"),0);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn original_scope_row_expiry_full_self_and_combined_capacity() {
    let (app,thread)=fixture("slow-good").await;
    for invalid in [Thread {topic_id:Some("2".into()),..thread.clone()},Thread {chat_id:"local:1".into(),..thread.clone()},Thread {chat_id:"channel".into(),..thread.clone()},Thread {chat_id:"dm".into(),..thread.clone()}] {refused(&read(&app,&invalid).await);}assert_eq!(calls(&app,"chats.get"),0);
    let view=read(&app,&thread).await["value"].clone();for seconds in [json!(17),json!(2147483648u64),json!(true),json!(-1)] {refused(&change(&app,&thread,&view["context"],seconds).await);}refused(&change(&app,&thread,&view["context"],json!(30)).await);
    app.core.ingest().with_ingest(|ingest|ingest.db().conn().execute("UPDATE conversation SET created_at=created_at+1 WHERE chat_id='group'",[])).await.unwrap().unwrap();refused(&change(&app,&thread,&view["context"],json!(5)).await);
    let started=Instant::now();let view=read(&app,&thread).await["value"].clone();let context=view["context"].as_str().unwrap();let proof=app.chat_flags.state().slow_mode[context].clone();assert!(proof.expires>=started+TTL&&proof.expires<=Instant::now()+TTL);
    app.chat_flags.state().slow_mode.get_mut(context).unwrap().expires=Instant::now()-Duration::from_secs(1);refused(&change(&app,&thread,&view["context"],json!(5)).await);
    let metadata=call(&app,"readGroupMetadata",json!({"thread":thread})).await;assert_eq!(metadata["ok"],true);
    {let mut state=app.chat_flags.state();for index in 1..LIMIT {state.slow_mode.insert(format!("synthetic-{index}"),proof.clone());}}
    let job=Job {original:proof.original.clone(),write:None,expires:proof.expires,deadline:tokio::time::Instant::now()+TTL};let saturated=app.chat_flags.slow_mode_review(&job,Some(proof.observed)).unwrap();assert!(saturated["context"].is_null());assert_eq!(saturated["seconds"],30);assert_eq!(saturated["canSet"],false);{let state=app.chat_flags.state();assert_eq!(state.metadata.len()+state.slow_mode.len(),LIMIT);}
    let view=read(&app,&thread).await["value"].clone();control(&app,"new-self-hash").await;wait(||app.core.host().account("group_fixture","owner").unwrap().me.unwrap().ext.unwrap()["telegram"]["access_hash"]=="202").await;refused(&change(&app,&thread,&view["context"],json!(5)).await);assert_eq!(calls(&app,"group.set_slow_mode"),0);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn lost_slow_caller_keeps_actual_lane_slot_and_thread_until_settlement() {
    let (app,thread)=fixture("slow-good").await;let view=read(&app,&thread).await;control(&app,"hold").await;
    let owner=app.clone();let original=thread.clone();let context=view["value"]["context"].clone();let caller=tokio::spawn(async move{change(&owner,&original,&context,json!(5)).await});wait(||calls(&app,"group.set_slow_mode")==1).await;caller.abort();let _=caller.await;
    assert_eq!(app.chat_flags.slots.available_permits(),3);assert!(app.action_lock(&thread).await.is_err());let other=Thread {chat_id:"other".into(),..thread.clone()};
    for method in ["readGroupSlowMode","readGroupMetadata","refreshChatFlags"] {refused(&call(&app,method,json!({"thread":other})).await);}
    control(&app,"release").await;wait(||app.chat_flags.slots.available_permits()==4).await;assert_eq!(read(&app,&thread).await["value"]["seconds"],5);assert_eq!(calls(&app,"group.set_slow_mode"),1);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn refusal_and_unknown_consume_proof_without_replay_or_cache_optimism() {
    for mode in ["slow-denied","slow-malformed-write"] {let (app,thread)=fixture(mode).await;let before=cached(&app,&thread).await;let view=read(&app,&thread).await["value"].clone();let result=change(&app,&thread,&view["context"],json!(5)).await;
        if mode=="slow-denied" {refused(&result);}else{assert_eq!(result["error"]["outcomeUnknown"],true);assert_eq!(result["error"]["retrySafe"],false);}
        refused(&change(&app,&thread,&view["context"],json!(5)).await);assert_eq!(calls(&app,"group.set_slow_mode"),1);assert_eq!(cached(&app,&thread).await,before);app.shutdown().await;
    }
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn shutdown_drains_dispatched_slow_work_after_callers_are_lost() {
    let (app,thread)=fixture("slow-hold-shutdown").await;let view=read(&app,&thread).await;control(&app,"hold").await;
    let owner=app.clone();let original=thread.clone();let context=view["value"]["context"].clone();let caller=tokio::spawn(async move{change(&owner,&original,&context,json!(5)).await});wait(||calls(&app,"group.set_slow_mode")==1).await;caller.abort();let _=caller.await;
    let closing={let app=app.clone();tokio::spawn(async move{app.shutdown().await})};wait(||trace(&app).iter().any(|row|row["shutdownWaiting"]==true)).await;assert!(!closing.is_finished());closing.abort();let _=closing.await;
    assert_eq!(app.chat_flags.slots.available_permits(),3);assert!(app.action_lock(&thread).await.is_err());assert!(App::open(CoreConfig::new(app.core.data_dir(),Arc::new(MemorySecretStore::new())),None).await.is_err());
    std::fs::write(app.core.data_dir().join("release-group-shutdown"),b"release").unwrap();wait_step(app.shutdown()).await;assert_eq!(app.chat_flags.slots.available_permits(),4);assert_eq!(calls(&app,"group.set_slow_mode"),1);assert_eq!(trace(&app).iter().filter(|row|row["settledMethod"]=="group.set_slow_mode").count(),1);
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn slow_write_revokes_metadata_sibling_and_never_moves_to_another_thread() {
    let (app,thread)=fixture("slow-good").await;
    let metadata=call(&app,"readGroupMetadata",json!({"thread":thread})).await["value"].clone();
    let proof=app.chat_flags.state().metadata[metadata["context"].as_str().unwrap()].clone();
    let slow=read(&app,&thread).await["value"].clone();
    let other=Thread {chat_id:"other".into(),..thread.clone()};refused(&change(&app,&other,&slow["context"],json!(5)).await);
    app.chat_flags.state().metadata.insert("sibling".into(),proof);
    assert_eq!(change(&app,&thread,&slow["context"],json!(5)).await["ok"],true);assert!(app.chat_flags.state().metadata.is_empty());
    refused(&call(&app,"setGroupTitle",json!({"thread":thread,"context":"sibling","title":"Changed"})).await);assert_eq!(calls(&app,"group.edit_title"),0);assert_eq!(calls(&app,"group.set_slow_mode"),1);app.shutdown().await;
}
