//! Actual isolated DB/Host folder reads and original-owned snapshot replacement.
use super::*;
use crate::App;
use ch_core::{host::MemorySecretStore,runtime::{CoreConfig,NewAccount,SpecDefaults}};
use ch_protocol::Event;
use std::{path::{Path,PathBuf},sync::{Condvar,atomic::{AtomicUsize,Ordering}}};
use tokio::task::JoinHandle;
fn config(root:&Path)->CoreConfig {
    let mut config=CoreConfig::new(root,Arc::new(MemorySecretStore::new()));config.host.env.insert("CH_FOLDER_TRACE".into(),root.join("trace.jsonl").to_string_lossy().into_owned());
    for key in ["CH_DATA_DIR","HOME","XDG_CONFIG_HOME","XDG_DATA_HOME","XDG_STATE_HOME","XDG_CACHE_HOME","XDG_RUNTIME_DIR"] {let path=root.join(key);std::fs::create_dir_all(&path).unwrap();config.host.env.insert(key.into(),path.to_string_lossy().into_owned());}config
}
async fn fixture(mode:&str,online:bool)->(PathBuf,Arc<App>) {
    fixture_for(mode,online,"folder_fixture").await
}
async fn fixture_for(mode:&str,online:bool,plugin_id:&str)->(PathBuf,Arc<App>) {
    let temp=tempfile::tempdir().unwrap();let root=temp.path().to_owned();let plugin=root.join("plugins").join(plugin_id);std::fs::create_dir_all(&plugin).unwrap();
    let script=Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/folder_cache_plugin.py");
    std::fs::write(plugin.join("plugin.json"),json!({"id":plugin_id,"name":"Synthetic folders","version":"0.0.0","api_version":"1.3.0","entry":["python3","-B","-s",script,mode],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
    let app=Arc::new(App::open(config(&root),Some(temp)).await.unwrap());app.core.accounts().set_spec_defaults(SpecDefaults {ghost:true,..Default::default()});let mut status=app.core.subscribe();
    let account=NewAccount::new(plugin_id).id("owner");app.core.accounts().add(if online {account}else{account.no_start()}).await.unwrap();
    if online {step("actual committed startup",async {loop {if let ch_core::runtime::CoreChange::Ingested {plugin_id:startup_plugin,applied}=status.recv().await.unwrap()
        &&startup_plugin==plugin_id&&applied.account_id=="owner"&&applied.event=="status"&&applied.changes.iter().any(|change|matches!(change,ch_core::ingest::Change::AccountStatus {state,me,..} if state=="connected"&&me.as_deref()==if mode=="unknown-self" {None}else{Some("self")})) {break;}}}).await;}
    app.core.ingest().with_ingest(|ing|->ch_db::Result<()> {let tx=ing.db().transaction()?;
        for (id,archived) in [("include",true),("pin",true),("exclude",false),("unknown",false),("local",false)] {
            ch_db::insert_conversation(&tx,&ConversationRow {account_id:"owner".into(),chat_id:id.into(),kind:"dm".into(),title:Some(format!("Literal <{id}>")),archived,muted:Some(true),unread_count:0,last_message_preview:Some("Literal preview needle".into()),last_message_at:Some(if id=="include" {50}else{1}),..Default::default()})?;
        }
        ch_db::set_chat_platform_folders(&tx,"owner","unknown",&["native".into()])?;ch_db::set_folder_chat(&tx,"owner","native","owner","local",true)?;tx.commit()?;Ok(())
    }).await.unwrap().unwrap();(root,app)
}
async fn step<T>(phase:&str,future:impl std::future::Future<Output=T>)->T {tokio::time::timeout(Duration::from_secs(5),future).await.unwrap_or_else(|_|panic!("folder test timed out: {phase}"))}
async fn wait(mut condition:impl FnMut()->bool) {step("observation",async {while !condition() {tokio::task::yield_now().await;}}).await;}
async fn call(app:&App,method:&str,params:Value)->Value {app.request(json!({"method":method,"params":params})).await}
async fn list(app:&App)->Value {call(app,"listChatFolders",json!({"accountId":"owner"})).await}
async fn refresh(app:&App,context:&Value)->Value {call(app,"refreshChatFolders",json!({"accountId":"owner","context":context})).await}
async fn chats(app:&App,folder:&str,context:&Value,query:&str)->Value {call(app,"listFolderChats",json!({"accountId":"owner","folderId":folder,"context":context,"query":query})).await}
async fn seed(app:&App,folders:Value) {app.core.ingest().with_ingest(move|ing|ing.apply("folder_fixture",Event::from_params("folders.synced",json!({"account_id":"owner","folders":folders})).unwrap().unwrap()).unwrap()).await.unwrap();}
async fn revision(app:&App)->[u8;32] {app.read(|db|Ok(folder_snapshot(db.conn(),"owner")?.revision)).await.unwrap()}
async fn control(app:&App,command:&str) {let _:Value=app.core.host().call("folder_fixture","messages.fetch_recent",&json!({"account_id":"owner","chat_id":command,"limit":1})).await.unwrap();}
fn trace(app:&App)->Vec<Value> {std::fs::read_to_string(app.core.data_dir().join("trace.jsonl")).unwrap_or_default().lines().map(|line|serde_json::from_str(line).unwrap()).collect()}
fn calls(app:&App)->usize {trace(app).iter().filter(|line|line["method"]=="folders.list").count()}
fn pending(app:Arc<App>,context:Value)->JoinHandle<Value> {tokio::spawn(async move{refresh(&app,&context).await})}
fn failed(value:&Value) {assert_eq!(value["ok"],false,"{value}");assert!(value.get("value").is_none());assert!(value["error"].get("outcomeUnknown").is_none(),"read never invents a native mutation outcome");}
#[derive(Default)] struct Gate {count:AtomicUsize,open:Mutex<bool>,wake:Condvar}
impl Gate {fn hold(&self) {self.count.fetch_add(1,Ordering::SeqCst);let mut open=lock(&self.open);while !*open {open=self.wake.wait(open).unwrap_or_else(std::sync::PoisonError::into_inner);}}fn release(&self) {*lock(&self.open)=true;self.wake.notify_all();}async fn reached(&self) {wait(||self.count.load(Ordering::SeqCst)>0).await;}}
struct Checkpoint {gate:Arc<Gate>}
impl std::ops::Deref for Checkpoint {type Target=Gate;fn deref(&self)->&Gate {&self.gate}}
impl Drop for Checkpoint {fn drop(&mut self) {self.gate.release();}}
fn checkpoint(app:&App,phase:&'static str,nth:usize)->Checkpoint {let gate=Arc::new(Gate::default());let actual=gate.clone();let count=AtomicUsize::new(0);*app.pinned.checkpoint.lock().unwrap()=Some(Arc::new(move|at|if at==phase&&count.fetch_add(1,Ordering::SeqCst)+1==nth {actual.hold();}));Checkpoint {gate}}
fn clear(app:&App) {*app.pinned.checkpoint.lock().unwrap()=None;}
#[test]
fn required_folder_wire_fields_and_query_are_not_implicit_defaults() {
    for value in [json!({"method":"refreshChatFolders","params":{"accountId":"owner"}}),json!({"method":"refreshChatFolders","params":{"accountId":"owner","context":null}}),json!({"method":"listFolderChats","params":{"accountId":"owner","folderId":"f","context":"c"}})] {assert!(serde_json::from_value::<crate::wire::Request>(value).is_err());}
    assert!(serde_json::from_value::<crate::wire::Request>(json!({"method":"listFolderChats","params":{"accountId":"owner","folderId":"f","context":"c","query":""}})).is_ok());
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn offline_disabled_and_empty_cache_are_local_without_fake_default_or_native_calls() {
    let (_root,app)=fixture("good",false).await;app.core.accounts().set_enabled("owner",false).await.unwrap();
    let view=list(&app).await;assert_eq!(view["ok"],true);assert_eq!(view["value"]["status"],"cached");assert_eq!(view["value"]["items"],json!([]));assert!(view["value"]["context"].is_string());
    failed(&refresh(&app,&view["value"]["context"]).await);assert_eq!(calls(&app),0);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn native_refresh_whole_materialization_explicit_precedence_and_partial_stats_remain_honest() {
    let (_root,app)=fixture("good",true).await;let before=list(&app).await;let original=revision(&app).await;let mut bus=app.core.subscribe();
    let view=refresh(&app,&before["value"]["context"]).await;assert_eq!(view["ok"],true,"{view}");assert_eq!(view["value"]["status"],"refreshed");assert_eq!(view["value"]["items"].as_array().unwrap().len(),3);
    let definitions=view["value"]["items"].as_array().unwrap();
    assert_eq!(definitions.iter().map(|row|row["folderId"].as_str().unwrap()).collect::<Vec<_>>(),["0","native","shared"]);
    assert_eq!(definitions.iter().map(|row|row["position"].as_str().unwrap()).collect::<Vec<_>>(),["0","1","2"]);
    let default=definitions.iter().find(|row|row["folderId"]=="0").unwrap();assert_eq!(default["title"],"");assert_eq!(default["position"],"0");
    assert!(definitions.iter().find(|row|row["folderId"]=="shared").unwrap()["isShared"].is_null());assert_ne!(revision(&app).await,original);
    step("actual committed folder bus",async {loop {if let ch_core::runtime::CoreChange::Local {applied,..}=bus.recv().await.unwrap()&&applied.changes.iter().any(|change|matches!(change,ch_core::ingest::Change::FoldersSynced {..})) {break;}}}).await;
    let context=&view["value"]["context"];let members=chats(&app,"native",context,"").await;assert_eq!(members["ok"],true,"{members}");assert_eq!(members["value"]["stats"],json!({"known":"2","unknown":"2","missingExplicit":"1"}));
    assert_eq!(members["value"]["items"][0]["chat"]["thread"]["chatId"],"pin");assert_eq!(members["value"]["items"][1]["chat"]["thread"]["chatId"],"include");assert_eq!(members["value"]["items"][0]["folderPinned"],true);assert_eq!(members["value"]["items"][0]["chat"]["archived"],true);assert!(members["value"]["items"][0]["chat"]["pinned"].is_null());
    let filtered=chats(&app,"native",context,"  INCLUDE ").await;assert_eq!(filtered["value"]["items"].as_array().unwrap().len(),1);assert_eq!(filtered["value"]["query"],"  INCLUDE ");assert_eq!(filtered["value"]["stats"],members["value"]["stats"]);
    assert_eq!(chats(&app,"0",context,"").await["value"]["stats"]["known"],"3");assert_eq!(chats(&app,"shared",context,"").await["value"]["stats"],json!({"known":"0","unknown":"0","missingExplicit":"0"}));
    let union=app.read(|db|Ok(ch_db::folder_members(db.conn(),"owner","native")?)).await.unwrap();assert!(union.contains(&("owner".into(),"unknown".into())));assert!(union.contains(&("owner".into(),"local".into())));assert_eq!(list(&app).await["value"]["status"],"cached");assert_eq!(calls(&app),1);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn generic_union_excludes_and_pins_keep_legacy_meaning_while_dynamic_or_foreign_data_refuse() {
    let (_root,app)=fixture("good",false).await;
    seed(&app,json!([{"id":"legacy","title":"Generic","chat_ids":["include","exclude","missing"],"rules":{"exclude_chat_ids":["exclude"],"pinned_chat_ids":["local","pin"]}}])).await;
    app.core.ingest().with_ingest(|ing| {ch_db::set_chat_platform_folders(ing.db().conn(),"owner","unknown",&["legacy".into()]).unwrap();ch_db::set_folder_chat(ing.db().conn(),"owner","legacy","owner","local",true).unwrap();}).await.unwrap();
    let view=list(&app).await;let result=chats(&app,"legacy",&view["value"]["context"],"").await;assert_eq!(result["value"]["stats"],json!({"known":"3","unknown":"0","missingExplicit":"1"}));assert_eq!(result["value"]["items"][0]["chat"]["thread"]["chatId"],"local");assert!(!result["value"]["items"].as_array().unwrap().iter().any(|item|item["chat"]["thread"]["chatId"]=="pin"));
    for own in [true,false] {
        seed(&app,json!([{"id":"foreign","title":"Scoped unsupported","chat_ids":if own {vec!["include"]}else{vec![]}}])).await;
        app.core.ingest().with_ingest(|ing|ch_db::set_folder_chat(ing.db().conn(),"owner","foreign","another-account","foreign-chat",true).unwrap()).await.unwrap();
        let view=list(&app).await;assert_eq!(chats(&app,"foreign",&view["value"]["context"],"").await["error"]["code"],"unsupported");
    }
    seed(&app,json!([{"id":"dynamic","title":"Unsupported","rules":{"exclude_read":true}}])).await;let view=list(&app).await;assert_eq!(chats(&app,"dynamic",&view["value"]["context"],"").await["error"]["code"],"unsupported");app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn max_native_folder_uses_explicit_precedence_and_partial_category_and_state_evidence() {
    let (_root,app)=fixture_for("good",false,"max").await;
    app.core.ingest().with_ingest(|ing| -> ch_db::Result<()> {
        let tx=ing.db().transaction()?;
        for (chat,kind,unread,marked,muted) in [
            ("-10","group",2,None,Some(false)),
            ("-11","channel",3,None,Some(true)),
            ("-12","channel",0,Some(true),None),
            ("-13","group",0,None,Some(false)),
            ("-14","group",0,Some(false),Some(true)),
            ("15","dm",0,Some(false),Some(true)),
            ("16","dm",5,None,Some(false)),
        ] {
            ch_db::insert_conversation(&tx,&ConversationRow {
                account_id:"owner".into(),chat_id:chat.into(),kind:kind.into(),unread_count:unread,
                marked_unread:marked,muted,..Default::default()
            })?;
        }
        tx.commit()?;Ok(())
    }).await.unwrap().unwrap();
    let definition=json!({"id":"dynamic","title":"Unread groups and channels","chat_ids":["-14"],
        "rules":{"pinned_chat_ids":["15"]},"ext":{"max":{"manual":false,"membership_supported":true,"filters":[0,2,3,11]}}});
    app.core.ingest().with_ingest(move |ing| {
        let event=Event::from_params("folders.synced",json!({"account_id":"owner","folders":[definition]})).unwrap().unwrap();
        ing.apply("max",event).unwrap();
        ch_db::set_folder_chat(ing.db().conn(),"owner","dynamic","owner","16",true).unwrap();
    }).await.unwrap();
    let view=list(&app).await;
    let result=chats(&app,"dynamic",&view["value"]["context"],"").await;
    assert_eq!(result["ok"],true,"{result}");
    assert_eq!(result["value"]["stats"],json!({"known":"3","unknown":"2","missingExplicit":"0"}));
    let items=result["value"]["items"].as_array().unwrap();
    assert_eq!(items[0]["chat"]["thread"]["chatId"],"15");
    assert_eq!(items[0]["folderPinned"],true);
    let others=items[1..].iter().map(|row|row["chat"]["thread"]["chatId"].as_str().unwrap()).collect::<BTreeSet<_>>();
    assert_eq!(others,BTreeSet::from(["-10","-14"]));
    assert_eq!(calls(&app),0);
    app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn contradictory_known_telegram_default_never_routes_inbox_but_legacy_generic_zero_is_valid() {
    let (_root,app)=fixture("good",false).await;
    for folder in [json!({"id":"0","title":"Custom zero","kind":"custom","matching":"telegram"}),json!({"id":"0","title":"","kind":"default","matching":"telegram","rules":{}}),json!({"id":"0","title":"","kind":"default","matching":"telegram","chat_ids":["include"]}),json!({"id":"0","title":"Not native default","kind":"default","matching":"telegram"}),json!({"id":"1","title":"","kind":"default","matching":"telegram"})] {
        seed(&app,json!([folder])).await;let view=list(&app).await;assert_eq!(view["error"]["code"],"unsupported","a safe summary would hide contradictory native routing evidence");
        let id=folder["id"].as_str().unwrap().to_owned();let error=app.read(move|db| {let snapshot=folder_snapshot(db.conn(),"owner")?;membership(db,"owner",&id,"not-issued","",&snapshot,|_|Ok(()))}).await.unwrap_err();assert!(matches!(error,Failure::Unsupported));
    }
    seed(&app,json!([{"id":"0","title":"","kind":"default","matching":"telegram"}])).await;
    app.core.ingest().with_ingest(|ing|ch_db::set_folder_chats(ing.db().conn(),"owner","0",&[("foreign".into(),"hidden".into())]).unwrap()).await.unwrap();assert_eq!(list(&app).await["error"]["code"],"unsupported","even foreign hidden explicit members cannot be erased by the seven-field Default summary");
    seed(&app,json!([{"id":"0","title":"Legacy","chat_ids":["include"]}])).await;let view=list(&app).await;assert_eq!(chats(&app,"0",&view["value"]["context"],"").await["value"]["stats"]["known"],"1");app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn changed_definition_refuses_old_context_but_chat_updates_and_source_chat_local_do_not_change_revision() {
    let (_root,app)=fixture("good",true).await;let view=list(&app).await;let old=revision(&app).await;
    app.core.ingest().with_ingest(|ing|ch_db::set_folder_chat(ing.db().conn(),"owner","orphan","owner","include",true).unwrap()).await.unwrap();assert_eq!(revision(&app).await,old);
    seed(&app,json!([{"id":"changed","title":"Changed"}])).await;let before=revision(&app).await;failed(&refresh(&app,&view["value"]["context"]).await);assert_eq!(calls(&app),0);assert_eq!(revision(&app).await,before);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn malformed_native_suffix_limits_and_summary_budget_preserve_prior_definitions() {
    for mode in ["duplicate","wide-title","summary-limit","envelope-limit","suffix","custom-zero","default-title","default-rules","default-members","default-other"] {let (_root,app)=fixture(mode,true).await;seed(&app,json!([{"id":"kept","title":"Original"}])).await;let before=revision(&app).await;let view=list(&app).await;
        failed(&refresh(&app,&view["value"]["context"]).await);assert_eq!(revision(&app).await,before,"{mode}");assert_eq!(calls(&app),1);app.shutdown().await;
    }
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn registry_has_fixed_expiry_reuses_equivalent_revision_and_no_live_eviction() {
    let (_root,app)=fixture("good",false).await;let first=list(&app).await;let token=first["value"]["context"].as_str().unwrap();let expiry=lock(&app.pinned.folder_contexts).0.get(token).unwrap().expires;
    assert_eq!(list(&app).await["value"]["context"],first["value"]["context"]);assert_eq!(lock(&app.pinned.folder_contexts).0.get(token).unwrap().expires,expiry);
    for index in 1..128 {seed(&app,json!([{"id":"f","title":index.to_string()}])).await;assert!(list(&app).await["value"]["context"].is_string());}
    seed(&app,json!([{"id":"f","title":"capacity"}])).await;let full=list(&app).await;assert_eq!(full["ok"],true);assert!(full["value"]["context"].is_null());assert_eq!(lock(&app.pinned.folder_contexts).0.len(),128);
    lock(&app.pinned.folder_contexts).0.get_mut(token).unwrap().expires=Instant::now()-Duration::from_secs(1);assert!(list(&app).await["value"]["context"].is_string());app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn prefix_counts_precede_query_and_native_pin_order_without_false_complete_claims() {
    let (_root,app)=fixture("good",false).await;
    app.core.ingest().with_ingest(|ing|->ch_db::Result<()> {let tx=ing.db().transaction()?;for index in 0..205 {ch_db::insert_conversation(&tx,&ConversationRow {account_id:"owner".into(),chat_id:format!("c{index}"),kind:"dm".into(),title:Some("Needle".into()),..Default::default()})?;}tx.commit()?;Ok(())}).await.unwrap().unwrap();
    seed(&app,json!([{"id":"all","title":"Explicit","matching":"telegram","chat_ids":(0..205).map(|index|format!("c{index}")).collect::<Vec<_>>(),"rules":{"pinned_chat_ids":["c0"]}}])).await;
    let view=list(&app).await;let result=chats(&app,"all",&view["value"]["context"],"Needle").await;assert_eq!(result["value"]["stats"]["known"],"205");assert_eq!(result["value"]["items"].as_array().unwrap().len(),200);assert_eq!(result["value"]["truncated"],true);assert_eq!(result["value"]["items"][0]["chat"]["thread"]["chatId"],"c0");
    let none=chats(&app,"all",&view["value"]["context"],"absent").await;assert_eq!(none["value"]["items"],json!([]));assert_eq!(none["value"]["stats"]["known"],"205");assert_eq!(none["value"]["truncated"],false);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_held_native_read_cannot_overwrite_a_newer_cache_revision() {
    let (_root,app)=fixture("good",true).await;let view=list(&app).await;control(&app,"hold").await;let caller=pending(app.clone(),view["value"]["context"].clone());wait(||calls(&app)==1).await;
    seed(&app,json!([{"id":"newer","title":"Must remain"}])).await;let newer=revision(&app).await;control(&app,"release").await;failed(&caller.await.unwrap());assert_eq!(revision(&app).await,newer);assert_eq!(list(&app).await["value"]["items"][0]["title"],"Must remain");app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn equal_birth_recreated_owner_refuses_original_reply_and_fresh_original_read_still_works() {
    let (_root,app)=fixture("good",true).await;let view=list(&app).await;let original=app.core.accounts().storage_observation_for("owner").await.unwrap();let birth=original.owner().created_at;
    let gate=checkpoint(&app,"folders_reply",1);let caller=pending(app.clone(),view["value"]["context"].clone());gate.reached().await;
    step("remove original",app.core.accounts().remove("owner")).await.unwrap();let mut status=app.core.subscribe();app.core.accounts().add(NewAccount::new("folder_fixture").id("owner")).await.unwrap();
    step("replacement status",async {loop {if let ch_core::runtime::CoreChange::Ingested {applied,..}=status.recv().await.unwrap()&&applied.account_id=="owner"&&applied.changes.iter().any(|change|matches!(change,ch_core::ingest::Change::AccountStatus {state,me,..} if state=="connected"&&me.as_deref()==Some("self"))) {break;}}}).await;
    app.core.ingest().with_ingest(move|ing|ing.db().conn().execute("UPDATE account SET created_at=?1 WHERE account_id='owner'",[birth]).unwrap()).await.unwrap();
    let replacement=app.core.accounts().storage_observation_for("owner").await.unwrap();assert_eq!(replacement.owner().created_at,original.owner().created_at);assert_ne!(replacement,original);gate.release();failed(&caller.await.unwrap());clear(&app);
    let fresh=list(&app).await;assert_eq!(fresh["value"]["items"],json!([]));assert_eq!(refresh(&app,&fresh["value"]["context"]).await["ok"],true);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn native_reply_rechecks_original_self_run_and_actual_capability_snapshot() {
    for change in ["self","run","caps"] {let (_root,app)=fixture("good",true).await;let view=list(&app).await;let before=revision(&app).await;let gate=checkpoint(&app,"folders_reply",1);let caller=pending(app.clone(),view["value"]["context"].clone());gate.reached().await;
        match change {
            "self"=>{control(&app,"new-self").await;wait(||app.core.host().account("folder_fixture","owner").is_some_and(|info|info.me.is_some_and(|me|me.id=="changed-self"))).await;},
            "run"=>{app.core.host().stop_account("folder_fixture","owner").await.unwrap();app.core.accounts().start("owner").await.unwrap();},
            _=>{let old=app.core.host().plugin_state("folder_fixture").and_then(|state|state.capabilities().cloned()).unwrap();app.core.host().restart_plugin("folder_fixture").await.unwrap();wait(||app.core.host().plugin_state("folder_fixture").and_then(|state|state.capabilities().cloned()).is_some_and(|caps|!Arc::ptr_eq(&old,&caps))).await;},
        }
        gate.release();failed(&caller.await.unwrap());clear(&app);assert_eq!(revision(&app).await,before,"{change}");app.shutdown().await;
    }
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn cache_membership_stats_revision_and_query_share_one_real_wal_snapshot() {
    let (_root,app)=fixture("good",false).await;seed(&app,json!([{"id":"f","title":"Before","matching":"telegram","chat_ids":["include"]}])).await;let view=list(&app).await;
    let gate=checkpoint(&app,"folders_membership_snapshot",1);let caller={let app=app.clone();let context=view["value"]["context"].clone();tokio::spawn(async move{chats(&app,"f",&context,"include").await})};gate.reached().await;
    step("real concurrent writer",seed(&app,json!([{"id":"f","title":"After","matching":"telegram","chat_ids":["pin","missing"]}]))).await;gate.release();let before=caller.await.unwrap();clear(&app);
    assert_eq!(before["ok"],true);assert_eq!(before["value"]["stats"],json!({"known":"1","unknown":"0","missingExplicit":"0"}));assert_eq!(before["value"]["items"][0]["chat"]["thread"]["chatId"],"include");
    failed(&chats(&app,"f",&view["value"]["context"],"").await);let fresh=list(&app).await;assert_eq!(chats(&app,"f",&fresh["value"]["context"],"").await["value"]["stats"],json!({"known":"1","unknown":"0","missingExplicit":"1"}));app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn four_actual_lost_refresh_callers_hold_pool_until_native_settlement() {
    let (_root,app)=fixture("good",true).await;
    let accounts=["owner","owner-two","owner-three","owner-four"];let mut status=app.core.subscribe();
    for account in &accounts[1..] {
        app.core.accounts().add(NewAccount::new("folder_fixture").id(*account)).await.unwrap();
        step("additional committed account startup",async {loop {
            if let ch_core::runtime::CoreChange::Ingested {applied,..}=status.recv().await.unwrap()
                &&applied.account_id==*account&&applied.changes.iter().any(|change|matches!(change,ch_core::ingest::Change::AccountStatus {state,me,..} if state=="connected"&&me.as_deref()==Some("self"))) {break;}
        }}).await;
    }
    let mut contexts=Vec::new();
    for account in accounts {
        let view=call(&app,"listChatFolders",json!({"accountId":account})).await;assert_eq!(view["ok"],true,"{view}");
        contexts.push((account,view["value"]["context"].clone()));
    }
    control(&app,"hold").await;let mut callers=Vec::new();
    for (account,context) in contexts {
        if account!="owner"&&callers.len()==1 {
            // A second original-account read is refused while the first actual
            // job holds its lane; the remaining global slots are still free.
            let view=list(&app).await;
            assert_eq!(refresh(&app,&view["value"]["context"]).await["error"]["code"],"conflict");assert_eq!(calls(&app),1);
        }
        let original=app.clone();callers.push(tokio::spawn(async move {
            call(&original,"refreshChatFolders",json!({"accountId":account,"context":context})).await
        }));
        wait(||calls(&app)==callers.len()).await;
    }
    for caller in callers {caller.abort();let _=caller.await;}
    assert_eq!(app.pinned.slots.available_permits(),0);assert_eq!(list(&app).await["error"]["code"],"conflict");
    control(&app,"release").await;wait(||app.pinned.slots.available_permits()==4).await;assert_eq!(calls(&app),4);
    for account in accounts {
        let view=call(&app,"listChatFolders",json!({"accountId":account})).await;
        assert_eq!(view["value"]["items"].as_array().unwrap().len(),3,"each original account actually settled");
    }
    app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_final_writer_failure_rolls_back_all_definitions_and_sources() {
    let (_root,app)=fixture("good",true).await;seed(&app,json!([{"id":"kept","title":"Before","chat_ids":["include"]}])).await;let view=list(&app).await;let before=revision(&app).await;
    app.core.ingest().with_ingest(|ing|ing.db().conn().execute_batch("CREATE TRIGGER fail_folder BEFORE INSERT ON folder WHEN NEW.folder_id='native' BEGIN SELECT RAISE(ABORT,'synthetic storage failure'); END;").unwrap()).await.unwrap();
    failed(&refresh(&app,&view["value"]["context"]).await);assert_eq!(revision(&app).await,before);assert_eq!(list(&app).await["value"]["items"][0]["folderId"],"kept");app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn final_bound_projection_retains_actual_slot_and_directory_after_caller_loss() {
    let (root,app)=fixture("good",true).await;let original=app.core.accounts().storage_observation_for("owner").await.unwrap();let view=list(&app).await;
    let gate=checkpoint(&app,"folders_projection",1);let caller=pending(app.clone(),view["value"]["context"].clone());gate.reached().await;caller.abort();let _=caller.await;
    let removing={let core=app.core.clone();tokio::spawn(async move{core.accounts().remove("owner").await})};step("owner revocation",original.revocation().cancelled()).await;assert!(!removing.is_finished());assert_eq!(app.pinned.slots.available_permits(),3);assert!(App::open(config(&root),None).await.is_err());
    gate.release();step("actual bound projection drain",removing).await.unwrap().unwrap();clear(&app);wait(||app.pinned.slots.available_permits()==4).await;app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn dropped_shutdown_waiter_does_not_release_held_actual_refresh_or_reopen_directory() {
    let (root,app)=fixture("good",true).await;let demo=app._demo.clone();let view=list(&app).await;control(&app,"hold").await;let caller=pending(app.clone(),view["value"]["context"].clone());wait(||calls(&app)==1).await;caller.abort();let _=caller.await;
    let closing={let app=app.clone();tokio::spawn(async move{app.shutdown().await})};wait(||trace(&app).iter().any(|line|line.get("cancel").is_some())).await;assert!(!closing.is_finished());closing.abort();let _=closing.await;
    assert_eq!(app.pinned.slots.available_permits(),3);assert!(App::open(config(&root),None).await.is_err());control(&app,"release").await;step("actual shutdown",app.shutdown()).await;assert_eq!(app.pinned.slots.available_permits(),4);drop(app);let reopened=App::open(config(&root),None).await.unwrap();reopened.shutdown().await;drop(reopened);drop(demo);
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn native_capabilities_and_known_current_self_are_required_without_affecting_offline_lists() {
    for mode in ["no-caps","unknown-self"] {let (_root,app)=fixture(mode,true).await;let view=list(&app).await;assert_eq!(view["ok"],true);failed(&refresh(&app,&view["value"]["context"]).await);assert_eq!(calls(&app),0);app.shutdown().await;}
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn real_whole_read_deadline_cancels_but_keeps_actual_host_job_until_settlement() {
    let (_root,app)=fixture("good",true).await;let view=list(&app).await;let before=revision(&app).await;control(&app,"hold").await;
    let context=lock(&app.pinned.folder_contexts).resolve("owner",view["value"]["context"].as_str().unwrap()).unwrap();let remote=Remote::capture(&app.pinned,&context).unwrap();
    let job=FolderJob {intent:Intent::Refresh {context:Box::new(context),remote:Box::new(remote)},guard:None,deadline:tokio::time::Instant::now()+Duration::from_secs(5)};
    let caller={let service=app.pinned.clone();tokio::spawn(async move{service.admit(Job::Folders(Box::new(job))).await})};wait(||calls(&app)==1).await;
    tokio::time::timeout(Duration::from_secs(10),async {while !trace(&app).iter().any(|row|row.get("cancel").is_some()) {tokio::task::yield_now().await;}}).await.expect("actual deadline cancellation");
    assert!(!caller.is_finished());assert_eq!(app.pinned.slots.available_permits(),3);control(&app,"release").await;let error=step("actual native settlement",caller).await.unwrap().unwrap_err();failed(&error.reply());wait(||app.pinned.slots.available_permits()==4).await;assert_eq!(revision(&app).await,before);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn final_actual_writer_self_guard_rolls_back_and_final_projection_uses_new_revision() {
    let (_root,app)=fixture("good",true).await;let view=list(&app).await;let before=revision(&app).await;let gate=checkpoint(&app,"folders_writer_check",2);let caller=pending(app.clone(),view["value"]["context"].clone());gate.reached().await;
    control(&app,"new-self").await;wait(||app.core.host().account("folder_fixture","owner").is_some_and(|info|info.me.is_some_and(|me|me.id=="changed-self"))).await;gate.release();failed(&caller.await.unwrap());clear(&app);assert_eq!(revision(&app).await,before);app.shutdown().await;
    let (_root,app)=fixture("good",true).await;let view=list(&app).await;let gate=checkpoint(&app,"folders_projection",1);let caller=pending(app.clone(),view["value"]["context"].clone());gate.reached().await;
    seed(&app,json!([{"id":"later","title":"Later actual cache"}])).await;let newer=revision(&app).await;gate.release();failed(&caller.await.unwrap());clear(&app);assert_eq!(revision(&app).await,newer);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn real_stop_during_actual_candidate_traversal_refuses_partial_prefix_and_stops_visiting_rows() {
    let (_root,app)=fixture("good",false).await;
    seed(&app,json!([{"id":"f","title":"All explicit","matching":"telegram","chat_ids":["include","pin","exclude","unknown","local"]}])).await;let view=list(&app).await;
    let gate=Arc::new(Gate::default());let visits=Arc::new(AtomicUsize::new(0));let actual_gate=gate.clone();let actual_visits=visits.clone();
    *app.pinned.checkpoint.lock().unwrap()=Some(Arc::new(move|phase| {
        if phase=="folders_membership_row"&&actual_visits.fetch_add(1,Ordering::SeqCst)==1 {actual_gate.hold();}
    }));
    let release=Checkpoint {gate};let caller={let app=app.clone();let context=view["value"]["context"].clone();tokio::spawn(async move{chats(&app,"f",&context,"").await})};release.reached().await;
    assert_eq!(visits.load(Ordering::SeqCst),2,"one known match has already been processed before the held real second row");
    let closing={let app=app.clone();tokio::spawn(async move{app.shutdown().await})};wait(||app.pinned.stop.is_cancelled()).await;assert!(!closing.is_finished());assert_eq!(app.pinned.slots.available_permits(),3);
    release.release();failed(&caller.await.unwrap());step("actual stopped reader drain",closing).await.unwrap();assert_eq!(visits.load(Ordering::SeqCst),2,"no third candidate is read after actual stop");assert_eq!(app.pinned.slots.available_permits(),4);clear(&app);
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_escaped_query_envelope_is_budgeted_before_adding_a_truthful_prefix() {
    let (_root,app)=fixture("good",false).await;let query="\0".repeat(4096);let body=query.clone();
    app.core.ingest().with_ingest(move|ing|->ch_db::Result<()> {
        let tx=ing.db().transaction()?;let per_item=(1024*1024-16384)/40;
        for index in 0..40 {
            let mut row=ConversationRow {account_id:"owner".into(),chat_id:format!("sized{index}"),kind:"dm".into(),title:Some("Sized".into()),last_message_preview:Some(body.clone()),..Default::default()};
            let bytes=serde_json::to_vec(&json!({"chat":projection::chat(row.clone()),"folderPinned":false})).unwrap().len();
            row.last_message_preview=Some(format!("{body}{}","x".repeat(per_item-bytes)));ch_db::insert_conversation(&tx,&row)?;
        }
        tx.commit()?;Ok(())
    }).await.unwrap().unwrap();
    seed(&app,json!([{"id":"sized","title":"Sized","matching":"telegram","chat_ids":(0..40).map(|index|format!("sized{index}")).collect::<Vec<_>>() }])).await;
    let view=list(&app).await;let result=chats(&app,"sized",&view["value"]["context"],&query).await;
    assert_eq!(result["ok"],true,"escaped query bytes must reduce the prefix, not fail after building it");assert_eq!(result["value"]["stats"]["known"],"40");assert_eq!(result["value"]["truncated"],true);assert!(!result["value"]["items"].as_array().unwrap().is_empty());assert!(serde_json::to_vec(&result["value"]).unwrap().len()<=1024*1024);app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn observed_native_default_middle_position_survives_refresh_and_cached_read() {
    let (_root,app)=fixture("default-middle",true).await;let before=list(&app).await;let refreshed=refresh(&app,&before["value"]["context"]).await;assert_eq!(refreshed["ok"],true,"{refreshed}");
    for view in [refreshed,list(&app).await] {
        let rows=view["value"]["items"].as_array().unwrap();assert_eq!(rows.iter().map(|row|row["folderId"].as_str().unwrap()).collect::<Vec<_>>(),["native","0","shared"]);
        let default=rows.iter().find(|row|row["folderId"]=="0").unwrap();assert_eq!(default["position"],"1");assert_eq!(default["title"],"");assert_eq!(default["kind"],"default");
    }
    assert_eq!(calls(&app),1);app.shutdown().await;
}

#[tokio::test]
async fn cached_folder_members_use_the_same_chat_row_without_searching_drafts() {
    let (_root, app) = fixture("good", false).await;
    seed(&app, json!([{"id":"f","title":"Explicit","matching":"telegram","chat_ids":["include"]}])).await;
    app.read(|db| {
        let chat = ch_db::get_conversation(db.conn(), "owner", "include")?.unwrap();
        ch_db::set_draft(db.conn(), &ch_db::DraftRow {
            conversation_id: chat.id, topic_id: String::new(), text: "Some  cached\n draft".into(),
            updated_at: 1, entities: None, reply_to: None, ext: None,
        })?;
        Ok(())
    }).await.unwrap();
    let view = list(&app).await;
    let context = &view["value"]["context"];
    let result = chats(&app, "f", context, "").await;
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(result["value"]["items"][0]["chat"]["draftPreview"], "Some cached draft");
    let filtered = chats(&app, "f", context, "Some cached draft").await;
    assert_eq!(filtered["value"]["items"], json!([]));
    assert_eq!(filtered["value"]["stats"], result["value"]["stats"]);
    assert_eq!(calls(&app), 0);
    app.shutdown().await;
}
