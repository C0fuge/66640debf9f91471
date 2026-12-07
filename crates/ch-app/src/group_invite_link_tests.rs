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
async fn read(app:&App,thread:&Thread)->Value {call(app,"readGroupInviteLink",json!({"thread":thread})).await}
async fn change(app:&App,thread:&Thread,context:&Value,revoke:Value)->Value {call(app,"useGroupInviteLink",json!({"thread":thread,"context":context,"revoke":revoke})).await}
async fn flags(app:&App,thread:&Thread)->Value {call(app,"refreshChatFlags",json!({"thread":thread})).await}
fn trace(app:&App)->Vec<Value> {std::fs::read_to_string(app.core.data_dir().join("trace.jsonl")).unwrap_or_default().lines().map(|line|serde_json::from_str(line).unwrap()).collect()}
fn calls(app:&App,method:&str)->usize {trace(app).iter().filter(|row|row["method"]==method).count()}
async fn control(app:&App,command:&str) {let _:Value=app.core.host().call("group_fixture","messages.fetch_recent",&json!({"account_id":"owner","chat_id":command,"limit":1})).await.unwrap();}
async fn cached(app:&App,thread:&Thread)->ConversationRow {let thread=thread.clone();app.read(move|db|Ok(ch_db::get_conversation(db.conn(),&thread.account_id,&thread.chat_id)?.unwrap())).await.unwrap()}
fn refused(reply:&Value) {assert_eq!(reply["ok"],false,"{reply}");assert!(reply["error"].get("outcomeUnknown").is_none(),"{reply}");}
#[test]
fn exact_wire_required_boolean_and_strict_bounded_secret_result() {
    let thread=json!({"accountId":"a","chatId":"g","topicId":null});
    for (method,params) in [("readGroupInviteLink",json!({"thread":thread})),("useGroupInviteLink",json!({"thread":thread,"context":"c","revoke":false}))] {
        assert!(serde_json::from_value::<Request>(json!({"method":method,"params":params})).is_ok());
        for field in params.as_object().unwrap().keys() {let mut missing=params.clone();missing.as_object_mut().unwrap().remove(field);assert!(serde_json::from_value::<Request>(json!({"method":method,"params":missing})).is_err());}
    }
    for revoke in [Value::Null,json!(0),json!(1),json!("true"),json!([])] {assert!(serde_json::from_value::<Request>(json!({"method":"useGroupInviteLink","params":{"thread":thread,"context":"c","revoke":revoke}})).is_err());}
    for link in ["https://t.me/+FAKE_a-Z0_", "https://t.me/joinchat/FAKE_hash"] {assert!(valid_link("telegram",link));assert!(action_result(json!({"link":link}),"telegram").is_ok());}
    for link in ["", "https://t.me/+", "http://t.me/+FAKE", "HTTPS://t.me/+FAKE", "https://T.me/+FAKE", "https://t.me:443/+FAKE", "https://x@t.me/+FAKE", "https://t.me.evil/+FAKE", "https://t.me/username", "tg://join?invite=FAKE", "https://t.me/+FAKE/", "https://t.me/+FAKE?q=x", "https://t.me/+FAKE#x", "https://t.me/+FAKE%41", "https://t.me/+FAKE\\x", "https://t.me/+FAKE\n", "https://t.me/+FAKE\0", "https://t.me/+ФЕЙК"] {assert!(!valid_link("telegram",link));assert!(matches!(action_result(json!({"link":link}),"telegram"),Err(Failure::OutcomeUnknown)));}
    assert!(valid_link("telegram",&format!("https://t.me/+{}","a".repeat(2034))));assert!(!valid_link("telegram",&format!("https://t.me/+{}","a".repeat(2035))));
    let metadata=json!({"kind":"basicGroup","link":null,"can_reuse":false,"can_rotate":false});
    assert!(serde_json::from_value::<Metadata>(metadata.clone()).is_ok());
    for key in ["kind","link","can_reuse","can_rotate"] {let mut raw=metadata.clone();raw.as_object_mut().unwrap().remove(key);assert!(serde_json::from_value::<Metadata>(raw).is_err());}
    for raw in [Value::Null,json!({}),json!({"link":null}),json!({"link":1}),json!({"link":"https://t.me/+FAKE","extra":true})] {assert!(matches!(action_result(raw,"telegram"),Err(Failure::OutcomeUnknown)));}
    let mut raw=json!({"conversation":{"ext":{"telegram":{"group_invite_link":{"link":"https://t.me/+FAKE"},"group_metadata":{"kind":"basicGroup"}}}}});assert!(take_namespace(&mut raw,"telegram").is_some());assert!(!raw.to_string().contains("FAKE"));assert!(raw["conversation"]["ext"]["telegram"]["group_metadata"].is_object());
    let link="https://max.ru/join/MAX_TEST";
    assert!(valid_link("max",link));
    assert!(!valid_link("telegram",link));
    assert!(!valid_link("max","https://t.me/+FAKE"));
    assert!(!valid_link("max","https://max.ru/join/MAX_TEST?extra=true"));
    assert!(action_result(json!({"link":link}),"max").is_ok());
    let mut raw=json!({"conversation":{"ext":{"telegram":{"group_invite_link":"other-test"},"max":{"group_invite_link":{"link":link},"group_metadata":{"kind":"basicGroup"}}}}});
    assert_eq!(take_namespace(&mut raw,"max"),Some(json!({"link":link})));
    assert!(!raw.to_string().contains("other-test"));
    assert!(!raw.to_string().contains("MAX_TEST"));
    assert!(raw["conversation"]["ext"]["max"]["group_metadata"].is_object());
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn fresh_direct_namespace_reuse_rotation_never_persist_link_or_upsert_conversation() {
    let (app,thread)=fixture("invite-good").await;let before=cached(&app,&thread).await;
    for revoke in [false,true] {
        let page=read(&app,&thread).await;assert_eq!(page["ok"],true);let view=&page["value"];assert_eq!(view.as_object().unwrap().len(),7);assert_eq!(view["title"],"Native title");assert_eq!(view["kind"],"supergroup");assert_eq!(view["link"],"https://t.me/+FAKE_fixture_old");assert_eq!(view["canReuse"],true);assert_eq!(view["canRotate"],true);
        assert_eq!(change(&app,&thread,&view["context"],json!(revoke)).await,json!({"ok":true,"value":{"link":if revoke {"https://t.me/+FAKE_fixture_new"}else{"https://t.me/+FAKE_fixture_old"}}}));
        refused(&change(&app,&thread,&view["context"],json!(revoke)).await);assert!(app.chat_flags.state().invite.is_empty());assert_eq!(cached(&app,&thread).await,before);
        let wire=trace(&app).into_iter().rev().find(|row|row["method"]=="group.invite_link").unwrap();assert_eq!(wire["params"],json!({"account_id":"owner","chat_id":"group","revoke":revoke}));
    }
    assert_eq!(calls(&app,"group.invite_link"),2);assert!(!serde_json::to_string(&trace(&app)).unwrap().contains("FAKE_fixture"));
    // Sibling readers strip the secret while retaining independently valid data.
    for method in ["refreshChatFlags","readGroupMetadata","readGroupSlowMode"] {let result=call(&app,method,json!({"thread":thread})).await;assert_eq!(result["ok"],true);assert!(!result.to_string().contains("FAKE_fixture"));}
    assert!(!format!("{:?}",cached(&app,&thread).await).contains("FAKE_fixture"));
    let channel=Thread {chat_id:"channel".into(),..thread.clone()};assert_eq!(read(&app,&channel).await["value"]["kind"],"broadcast");app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn unavailable_missing_malformed_and_caps_never_resurrect_cached_links() {
    for mode in ["invite-unavailable","invite-missing","invite-malformed","invite-malformed-url","invite-missing-title","invite-no-cap"] {
        let (app,thread)=fixture(mode).await;let page=read(&app,&thread).await;assert_eq!(page["ok"],true,"{mode}");let view=&page["value"];
        assert_eq!(view.as_object().unwrap().len(),7);assert!(view["context"].is_null());assert!(view["link"].is_null());assert_eq!(view["canReuse"],false);assert_eq!(view["canRotate"],false);assert!(app.chat_flags.state().invite.is_empty());
        if matches!(mode,"invite-missing"|"invite-malformed"|"invite-malformed-url") {assert!(view["kind"].is_null());assert!(view["title"].is_null());}
        let sibling=call(&app,"readGroupMetadata",json!({"thread":thread})).await;assert_eq!(sibling["value"]["title"],if mode=="invite-missing-title" {Value::Null}else{json!("Native title")});assert_eq!(calls(&app,"group.invite_link"),0);app.shutdown().await;
    }
    let (app,thread)=fixture("invite-native-capacity").await;let view=read(&app,&thread).await["value"].clone();assert_eq!(view["link"],"https://t.me/+FAKE_fixture_old");assert!(view["context"].is_null());assert_eq!(view["canReuse"],false);app.shutdown().await;
    let (app,thread)=fixture("invite-oversized").await;refused(&read(&app,&thread).await);assert!(app.chat_flags.state().invite.is_empty());app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn exact_original_scope_row_hash_deadline_and_three_family_capacity() {
    let (app,thread)=fixture("invite-good").await;
    for invalid in [Thread {topic_id:Some("2".into()),..thread.clone()},Thread {chat_id:"local:1".into(),..thread.clone()},Thread {chat_id:"dm".into(),..thread.clone()}] {refused(&read(&app,&invalid).await);}assert_eq!(calls(&app,"chats.get"),0);
    let started=Instant::now();let page=read(&app,&thread).await;let context=page["value"]["context"].as_str().unwrap();let proof=app.chat_flags.state().invite[context].clone();assert!(proof.expires>=started+TTL&&proof.expires<=Instant::now()+TTL);
    let other=Thread {chat_id:"other".into(),..thread.clone()};refused(&change(&app,&other,&json!(context),json!(false)).await);
    app.core.ingest().with_ingest(|ingest|ingest.db().conn().execute("UPDATE conversation SET created_at=created_at+1 WHERE chat_id='group'",[])).await.unwrap().unwrap();refused(&change(&app,&thread,&json!(context),json!(false)).await);
    let page=read(&app,&thread).await;let context=page["value"]["context"].as_str().unwrap();app.chat_flags.state().invite.get_mut(context).unwrap().expires=Instant::now()-Duration::from_secs(1);refused(&change(&app,&thread,&json!(context),json!(false)).await);
    let metadata=call(&app,"readGroupMetadata",json!({"thread":thread})).await;assert_eq!(metadata["ok"],true);
    {let mut state=app.chat_flags.state();for index in 1..LIMIT {state.invite.insert(format!("fake-{index}"),proof.clone());}}
    let job=Job {original:proof.original.clone(),write:None,reviewed_digest:None,expires:proof.expires,deadline:tokio::time::Instant::now()+TTL};let full=app.chat_flags.invite_review(&job,Some(proof.observed),&app.core).unwrap();assert!(full["context"].is_null());assert_eq!(full["canReuse"],false);assert_eq!(full["link"],"https://t.me/+FAKE_fixture_old");assert_eq!(app.chat_flags.state().group_proof_count(),LIMIT);
    let page=read(&app,&thread).await;control(&app,"new-self-hash").await;wait(||app.core.host().account("group_fixture","owner").unwrap().me.unwrap().ext.unwrap()["telegram"]["access_hash"]=="202").await;refused(&change(&app,&thread,&page["value"]["context"],json!(false)).await);assert_eq!(calls(&app,"group.invite_link"),0);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn shared_reads_and_setting_writes_revoke_invite_and_invite_revokes_siblings() {
    let (app,thread)=fixture("invite-good").await;
    for method in ["refreshChatFlags","readGroupMetadata","readGroupSlowMode","readGroupInviteLink"] {let page=read(&app,&thread).await;assert_eq!(call(&app,method,json!({"thread":thread})).await["ok"],true);refused(&change(&app,&thread,&page["value"]["context"],json!(false)).await);}
    for setting in ["flag","mute","timer"] {
        let old_flags=flags(&app,&thread).await["value"].clone();let page=read(&app,&thread).await;
        let result=if setting=="timer" {call(&app,"setChatAutoDelete",json!({"thread":thread,"sessionId":old_flags["sessionId"],"contextToken":old_flags["contextToken"],"seconds":0})).await}else{call(&app,"setChatFlag",if setting=="mute" {json!({"thread":thread,"sessionId":old_flags["sessionId"],"contextToken":old_flags["contextToken"],"flag":"muted","value":false,"muteUntil":null})}else{json!({"thread":thread,"sessionId":old_flags["sessionId"],"contextToken":old_flags["contextToken"],"flag":"pinned","value":true})}).await};assert_eq!(result["ok"],true);refused(&change(&app,&thread,&page["value"]["context"],json!(false)).await);
    }
    for method in ["setGroupTitle","setGroupAbout","setGroupSlowMode"] {
        let authority=call(&app,if method=="setGroupSlowMode" {"readGroupSlowMode"}else{"readGroupMetadata"},json!({"thread":thread})).await;
        let page=read(&app,&thread).await;let invite=app.chat_flags.state().invite[page["value"]["context"].as_str().unwrap()].clone();
        let current=call(&app,if method=="setGroupSlowMode" {"readGroupSlowMode"}else{"readGroupMetadata"},json!({"thread":thread})).await;
        app.chat_flags.state().invite.insert("sibling-invite".into(),invite);
        let mut params=json!({"thread":thread,"context":current["value"]["context"]});params[if method=="setGroupTitle" {"title"}else if method=="setGroupAbout" {"about"}else{"seconds"}]=if method=="setGroupSlowMode" {json!(5)}else{json!("Changed")};assert_eq!(call(&app,method,params).await["ok"],true);assert!(app.chat_flags.state().invite.is_empty());assert!(authority["value"]["context"].is_string());
    }
    let meta=call(&app,"readGroupMetadata",json!({"thread":thread})).await;let metadata=app.chat_flags.state().metadata[meta["value"]["context"].as_str().unwrap()].clone();
    let slow=call(&app,"readGroupSlowMode",json!({"thread":thread})).await;let slow=app.chat_flags.state().slow_mode[slow["value"]["context"].as_str().unwrap()].clone();
    let page=read(&app,&thread).await;{let mut state=app.chat_flags.state();state.metadata.insert("sibling-meta".into(),metadata);state.slow_mode.insert("sibling-slow".into(),slow);}
    refused(&change(&app,&thread,&json!("sibling-meta"),json!(false)).await);assert_eq!(change(&app,&thread,&page["value"]["context"],json!(false)).await["ok"],true);assert!(app.chat_flags.state().metadata.is_empty());assert!(app.chat_flags.state().slow_mode.is_empty());
    let page=read(&app,&thread).await;let dm=Thread {chat_id:"dm".into(),..thread.clone()};refused(&read(&app,&dm).await);refused(&change(&app,&thread,&page["value"]["context"],json!(false)).await);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn malformed_or_lost_reply_is_unknown_and_consumed_without_retry_or_cache_optimism() {
    for mode in ["invite-denied","invite-malformed-write","invite-null-write"] {let (app,thread)=fixture(mode).await;let before=cached(&app,&thread).await;let page=read(&app,&thread).await;let result=change(&app,&thread,&page["value"]["context"],json!(true)).await;
        if mode=="invite-denied" {refused(&result);}else{assert_eq!(result["error"]["outcomeUnknown"],true);assert_eq!(result["error"]["retrySafe"],false);}assert!(!result.to_string().contains("FAKE_fixture"));refused(&change(&app,&thread,&page["value"]["context"],json!(true)).await);assert_eq!(calls(&app,"group.invite_link"),1);assert_eq!(cached(&app,&thread).await,before);app.shutdown().await;}
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn abandoned_action_keeps_actual_lane_four_slot_and_thread_until_real_settlement() {
    let (app,thread)=fixture("invite-good").await;let page=read(&app,&thread).await;control(&app,"hold").await;
    let owner=app.clone();let original=thread.clone();let context=page["value"]["context"].clone();let caller=tokio::spawn(async move{change(&owner,&original,&context,json!(true)).await});wait(||calls(&app,"group.invite_link")==1).await;caller.abort();let _=caller.await;
    assert_eq!(app.chat_flags.slots.available_permits(),3);assert!(app.action_lock(&thread).await.is_err());let other=Thread {chat_id:"other".into(),..thread.clone()};for method in ["refreshChatFlags","readGroupMetadata","readGroupSlowMode","readGroupInviteLink"] {refused(&call(&app,method,json!({"thread":other})).await);}
    control(&app,"release").await;wait(||app.chat_flags.slots.available_permits()==4).await;assert_eq!(read(&app,&thread).await["value"]["link"],"https://t.me/+FAKE_fixture_new");assert_eq!(calls(&app,"group.invite_link"),1);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn shutdown_drains_dispatched_invite_after_caller_loss() {
    let (app,thread)=fixture("invite-hold-shutdown").await;let page=read(&app,&thread).await;control(&app,"hold").await;
    let owner=app.clone();let original=thread.clone();let context=page["value"]["context"].clone();let caller=tokio::spawn(async move{change(&owner,&original,&context,json!(true)).await});wait(||calls(&app,"group.invite_link")==1).await;caller.abort();let _=caller.await;
    let closing={let app=app.clone();tokio::spawn(async move{app.shutdown().await})};wait(||trace(&app).iter().any(|row|row["shutdownWaiting"]==true)).await;assert!(!closing.is_finished());closing.abort();let _=closing.await;assert_eq!(app.chat_flags.slots.available_permits(),3);assert!(app.action_lock(&thread).await.is_err());assert!(App::open(CoreConfig::new(app.core.data_dir(),Arc::new(MemorySecretStore::new())),None).await.is_err());
    std::fs::write(app.core.data_dir().join("release-group-shutdown"),b"release").unwrap();wait_step(app.shutdown()).await;assert_eq!(app.chat_flags.slots.available_permits(),4);assert_eq!(calls(&app,"group.invite_link"),1);assert_eq!(trace(&app).iter().filter(|row|row["settledMethod"]=="group.invite_link").count(),1);
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn dormant_secret_proofs_drop_at_original_expiry_without_another_request() {
    let (app,thread)=fixture("invite-good").await;let page=read(&app,&thread).await;let context=page["value"]["context"].as_str().unwrap();
    app.chat_flags.state().invite.get_mut(context).unwrap().expires=Instant::now()+Duration::from_millis(20);app.chat_flags.invite_wake.notify_one();
    wait(||app.chat_flags.state().invite.is_empty()).await;assert_eq!(calls(&app,"group.invite_link"),0);app.shutdown().await;
}
