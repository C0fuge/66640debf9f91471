//! Real isolated Host/SQLite tests for issued-user authority and actual drain.
use super::*;
use crate::App;
use ch_core::{host::MemorySecretStore,runtime::{CoreConfig,NewAccount,SpecDefaults}};
use std::{path::{Path,PathBuf},sync::{Condvar,atomic::AtomicUsize}};
fn config(root:&Path)->CoreConfig {
    let mut config=CoreConfig::new(root,Arc::new(MemorySecretStore::new()));config.host.env.insert("CH_USERS_TRACE".into(),root.join("trace.jsonl").to_string_lossy().into_owned());
    for key in ["CH_DATA_DIR","HOME","XDG_CONFIG_HOME","XDG_DATA_HOME","XDG_STATE_HOME","XDG_CACHE_HOME","XDG_RUNTIME_DIR"] {let path=root.join(key);std::fs::create_dir_all(&path).unwrap();config.host.env.insert(key.into(),path.to_string_lossy().into_owned());}config
}
async fn fixture(mode:&str)->(PathBuf,Arc<App>,Thread,Value) {
    let temp=tempfile::tempdir().unwrap();let root=temp.path().to_owned();let folder=root.join("plugins/users_fixture");std::fs::create_dir_all(&folder).unwrap();let script=Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/contacts_controls_plugin.py");
    std::fs::write(folder.join("plugin.json"),json!({"id":"users_fixture","name":"User controls fixture","version":"0.0.1","api_version":"1.0.0","entry":["python3","-B","-s",script,mode],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
    let app=Arc::new(App::open(config(&root),Some(temp)).await.unwrap());let mut startup=app.core.subscribe();app.core.accounts().set_spec_defaults(SpecDefaults {ghost:true,..Default::default()});app.core.accounts().add(NewAccount::new("users_fixture").id("owner")).await.unwrap();
    wait_for(||app.core.host().account("users_fixture","owner").is_some_and(|info|info.state==AccountState::Connected && (mode=="unknown-self" || info.me.is_some()))).await;
    let known_self=mode!="unknown-self";
    tokio::time::timeout(Duration::from_secs(5),async {loop {
        if let ch_core::runtime::CoreChange::Ingested {plugin_id,applied}=startup.recv().await.expect("startup ingest bus")
            && plugin_id=="users_fixture"&&applied.account_id=="owner"&&applied.event=="status"
            && applied.changes.iter().any(|change|matches!(change,ch_core::ingest::Change::AccountStatus {state,me,..}
                if state=="connected"&&me.as_deref()==if known_self {Some("self")}else{None})) {break;}
    }}).await.expect("actual committed synthetic status ingest");
    let thread=Thread {account_id:"owner".into(),chat_id:"chat".into(),topic_id:Some("topic".into())};let selection=seed(&app,&thread,if mode=="self-sender" {"self"} else {"peer"},mode).await;(root,app,thread,selection)
}
async fn seed(app:&App,thread:&Thread,user:&str,fixture_mode:&str)->Value {
    let scope=thread.clone();let sender=user.to_owned();
    // Do not erase the actual SQLite error through Failure::Internal. The
    // fixture writes only synthetic rows; return its typed error as data so a
    // failed gate identifies the exact statement and transaction state.
    let seeded=app.core.ingest().with_ingest(move|ingest|->std::result::Result<i64,(&'static str,ch_db::Error)> {
            let tx=ingest.db().transaction().map_err(|error|("begin_immediate",error))?;
            assert!(!ingest.db().conn().is_autocommit(),"synthetic seed owns the actual writer transaction");
            let chat=ch_db::insert_conversation(&tx,&ConversationRow {account_id:scope.account_id,chat_id:scope.chat_id,kind:"group".into(),created_at:1,..Default::default()})
                .map_err(|error|("insert_conversation",error))?;
            ch_db::insert_topic(&tx,&TopicRow {conversation_id:chat,topic_id:"topic".into(),title:"Closed".into(),closed:true,created_at:1,..Default::default()})
                .map_err(|error|("insert_topic",error))?;
            let row=ch_db::insert_message(&tx,&ch_db::MessageRow {conversation_id:chat,message_id:"message".into(),topic_id:Some("topic".into()),direction:"in".into(),sender_id:Some(sender),sent_at:1,created_at:1,..Default::default()})
                .map_err(|error|("insert_message",error))?;
            tx.commit().map_err(|error|("commit",ch_db::Error::from(error)))?;Ok(row)
    }).await.unwrap_or_else(|error|panic!("synthetic contacts fixture {fixture_mode}: actual seed writer failed: {error:?}"));
    let row=seeded.unwrap_or_else(|(statement,error)|panic!("synthetic contacts fixture {fixture_mode}: {statement} transaction failed: {error:?}"));
    let history=call(app,"history",json!({"thread":thread,"window":{"kind":"latest"},"limit":32})).await;
    assert_eq!(history["ok"],true,"synthetic contacts fixture {fixture_mode}: {history}");
    json!({"messageId":"message","rowKey":row.to_string(),"ownerContext":history["value"]["ownerContext"]})
}
async fn call(app:&App,method:&str,params:Value)->Value {app.request(json!({"method":method,"params":params})).await}
async fn sender(app:&App,thread:&Thread,selection:&Value)->Value {call(app,"getSenderProfile",json!({"thread":thread,"selection":selection})).await}
async fn common(app:&App,context:&Value)->Value {call(app,"listCommonChats",json!({"accountId":"owner","userContext":context,"limit":32})).await}
async fn page(app:&App,cursor:&Value)->Value {call(app,"listBlockedUsers",json!({"accountId":"owner","limit":32,"cursor":cursor})).await}
async fn set(app:&App,user:&str,context:&Value,blocked:bool)->Value {call(app,"setUserBlocked",json!({"accountId":"owner","userId":user,"userContext":context,"blocked":blocked})).await}
async fn control(app:&App,chat:&str) {let _:Value=app.core.host().call("users_fixture","messages.fetch_recent",&json!({"account_id":"owner","chat_id":chat,"limit":1})).await.unwrap();}
fn trace(app:&App)->Vec<Value> {std::fs::read_to_string(app.core.data_dir().join("trace.jsonl")).unwrap_or_default().lines().map(|line|serde_json::from_str(line).unwrap()).collect()}
fn calls(app:&App,method:&str)->usize {trace(app).iter().filter(|row|row["method"]==method).count()}
async fn wait_for(mut condition:impl FnMut()->bool) {tokio::time::timeout(Duration::from_secs(5),async {while !condition() {tokio::time::sleep(Duration::from_millis(5)).await;}}).await.unwrap();}
#[derive(Default)]
struct Gate {count:AtomicUsize,open:Mutex<bool>,wake:Condvar}
impl Gate {fn hold(&self) {self.count.fetch_add(1,Ordering::SeqCst);let mut open=lock(&self.open);while !*open {open=self.wake.wait(open).unwrap_or_else(|error|error.into_inner());}}fn release(&self) {*lock(&self.open)=true;self.wake.notify_all();}async fn reached(&self) {wait_for(||self.count.load(Ordering::SeqCst)>0).await;}}
struct Checkpoint {gate:Arc<Gate>}
impl std::ops::Deref for Checkpoint {type Target=Gate;fn deref(&self)->&Gate {&self.gate}}
impl Drop for Checkpoint {fn drop(&mut self) {self.gate.release();}}
fn checkpoint(app:&App,phase:&'static str)->Checkpoint {let gate=Arc::new(Gate::default());let actual=gate.clone();*app.pinned.checkpoint.lock().unwrap()=Some(Arc::new(move|at|if at==phase {actual.hold();}));Checkpoint {gate}}
fn clear(app:&App) {*app.pinned.checkpoint.lock().unwrap()=None;}
fn pending_common(app:Arc<App>,context:Value)->JoinHandle<Value> {tokio::spawn(async move{common(&app,&context).await})}
fn pending_set(app:Arc<App>,user:String,context:Value,blocked:bool)->JoinHandle<Value> {tokio::spawn(async move{set(&app,&user,&context,blocked).await})}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_profile_and_blocked_page_proofs_allow_only_exact_user_without_private_projection_or_cache_writes() {
    let (_root,app,thread,selection)=fixture("good").await;let profile=sender(&app,&thread,&selection).await;assert_eq!(profile["ok"],true,"{profile}");let context=profile["value"]["userContext"].clone();assert!(context.is_string());
    let prefix=common(&app,&context).await;assert_eq!(prefix["ok"],true,"{prefix}");assert_eq!(prefix["value"]["coverage"],"prefix");assert_eq!(prefix["value"]["userId"],"peer");assert!(prefix["value"].get("complete").is_none());assert!(prefix["value"].get("nextCursor").is_none());assert_eq!(prefix["value"]["items"][0]["title"],"Literal <group>");
    let first=page(&app,&Value::Null).await;assert_eq!(first["ok"],true,"{first}");assert!(first["value"]["userContext"].is_string());assert_eq!(first["value"]["items"][0]["userId"],"peer");
    for value in [&prefix,&first] {for forbidden in ["private-phone","private-secret","/fixture/private","avatar","access_hash"] {assert!(!value.to_string().contains(forbidden));}}
    assert_eq!(set(&app,"foreign",&context,false).await["ok"],false);assert_eq!(calls(&app,"blocked.set"),0);
    let value=set(&app,"peer",&context,false).await;assert_eq!(value["ok"],true,"{value}");assert!(value["value"].is_null());assert_eq!(set(&app,"peer",&context,false).await["ok"],false);
    assert_eq!(page(&app,&first["value"]["nextCursor"]).await["ok"],false,"mutation revokes old continuation");
    app.read(|db| {let chat=ch_db::conversation_rowid(db.conn(),"owner","chat")?.unwrap();let message=ch_db::get_message(db.conn(),chat,"message")?.unwrap();assert!(message.text.is_none());assert!(ch_db::list_message_versions(db.conn(),message.id)?.is_empty());assert!(ch_db::get_conversation(db.conn(),"owner","group")?.is_none());Ok(())}).await.unwrap();app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn self_unknown_self_missing_caps_and_unknown_blocked_never_create_toggle_authority() {
    for mode in ["self-sender","unknown-self","no-caps","unknown-blocked"] {
        let (_root,app,thread,selection)=fixture(mode).await;let profile=sender(&app,&thread,&selection).await;assert_eq!(profile["ok"],true,"{mode}: {profile}");let context=&profile["value"]["userContext"];
        if mode=="unknown-blocked" {assert!(context.is_string());assert_eq!(common(&app,context).await["ok"],true);assert_eq!(set(&app,"peer",context,true).await["ok"],false);}else {assert!(context.is_null(),"{mode}: {profile}");}
        assert_eq!(calls(&app,"blocked.set"),0);let own=call(&app,"getOwnProfile",json!({"accountId":"owner"})).await;assert!(own["value"]["userContext"].is_null());
        if mode=="unknown-self" {let list=page(&app,&Value::Null).await;assert_eq!(list["ok"],true,"{list}");assert!(list["value"]["userContext"].is_null());assert!(list["value"]["nextCursor"].is_string());}
        app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn main_list_minimal_users_and_short_empty_pages_preserve_real_continuation_and_limits() {
    for mode in ["minimal","empty-more"] {
        let (_root,app,_,_)=fixture(mode).await;let first=page(&app,&Value::Null).await;assert_eq!(first["ok"],true,"{first}");assert!(first["value"]["nextCursor"].is_string());
        if mode=="minimal" {for key in ["displayName","firstName","lastName","username","isDeleted","isBot"] {assert!(first["value"]["items"][0][key].is_null());}}else {assert_eq!(first["value"]["items"],json!([]));}
        let cursor=first["value"]["nextCursor"].clone();let second=page(&app,&cursor).await;assert_eq!(second["ok"],true,"{second}");assert!(second["value"]["nextCursor"].is_string());assert_eq!(page(&app,&cursor).await["ok"],false,"continuation is one-use, never native replay");
        let end=page(&app,&second["value"]["nextCursor"]).await;assert_eq!(end["ok"],true,"{end}");assert_eq!(end["value"]["items"],json!([]));assert!(end["value"]["nextCursor"].is_null());app.shutdown().await;
    }
    let (_root,app,_,_)=fixture("infinite").await;let mut cursor=Value::Null;for _ in 0..8 {let result=page(&app,&cursor).await;assert_eq!(result["ok"],true,"{result}");cursor=result["value"]["nextCursor"].clone();assert!(cursor.is_string());}assert_eq!(page(&app,&cursor).await["error"]["code"],"conflict");assert_eq!(calls(&app,"blocked.list"),8);app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn self_malformed_or_nonuser_whole_pages_and_repeated_native_membership_fail_honestly() {
    for mode in ["list-self","non-user","duplicate-page","bad-common"] {
        let (_root,app,thread,selection)=fixture(mode).await;
        if mode=="bad-common" {let profile=sender(&app,&thread,&selection).await;assert_eq!(common(&app,&profile["value"]["userContext"]).await["ok"],false);}
        else {let first=page(&app,&Value::Null).await;if mode=="duplicate-page" {assert_eq!(first["ok"],true);assert_eq!(page(&app,&first["value"]["nextCursor"]).await["ok"],false);}else {assert_eq!(first["ok"],false,"{mode}: {first}");assert_ne!(first["error"]["outcomeUnknown"],true);}}
        app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn proof_expiry_capacity_foreign_account_and_extra_fields_never_fall_back_to_ids() {
    let (_root,app,thread,selection)=fixture("good").await;let profile=sender(&app,&thread,&selection).await;let context=profile["value"]["userContext"].clone();let id=context.as_str().unwrap().to_owned();
    assert_eq!(call(&app,"listCommonChats",json!({"accountId":"foreign","userContext":context,"limit":32})).await["ok"],false);
    for params in [json!({"accountId":"owner","userContext":null,"limit":32}),json!({"accountId":"owner","userContext":context,"limit":0}),json!({"accountId":"owner","userContext":context,"limit":32,"userId":"forged"})] {assert_eq!(call(&app,"listCommonChats",params).await["error"]["code"],"invalid_request");}
    {let mut registry=lock(&app.pinned.user_controls);registry.entries.get_mut(&id).unwrap().expires=Instant::now()-Duration::from_secs(1);}
    assert_eq!(common(&app,&context).await["ok"],false);assert_eq!(calls(&app,"contacts.common_chats"),0);
    let profile=sender(&app,&thread,&selection).await;let id=profile["value"]["userContext"].as_str().unwrap().to_owned();
    {let mut registry=lock(&app.pinned.user_controls);let seed=registry.entries[&id].clone();registry.entries.clear();for index in 0..CONTEXTS {registry.entries.insert(format!("entry-{index}"),seed.clone());}}
    let readonly=sender(&app,&thread,&selection).await;assert_eq!(readonly["ok"],true,"{readonly}");assert!(readonly["value"]["userContext"].is_null());assert_eq!(lock(&app.pinned.user_controls).entries.len(),CONTEXTS);
    assert_eq!(page(&app,&Value::Null).await["error"]["code"],"conflict","no false terminal page when capacity cannot represent next");app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn issued_original_run_caps_self_and_sender_target_cannot_be_replaced_before_dispatch() {
    for change in ["run","caps","self","sender","row","topic","parent"] {
        let (_root,app,thread,selection)=fixture("good").await;let profile=sender(&app,&thread,&selection).await;let context=profile["value"]["userContext"].clone();
        match change {
            "run"=>{app.core.host().stop_account("users_fixture","owner").await.unwrap();app.core.accounts().start("owner").await.unwrap();},
            "caps"=>{app.core.host().restart_plugin("users_fixture").await.unwrap();},
            "self"=>{control(&app,"fixture-new-self").await;wait_for(||app.core.host().account("users_fixture","owner").and_then(|info|info.me).is_some_and(|me|me.id=="different-self")).await;},
            _=>app.read(move|db| {let sql=match change {"sender"=>"UPDATE message SET sender_id='different'","row"=>"UPDATE message SET created_at=2","topic"=>"UPDATE topic SET created_at=2",_=>"UPDATE conversation SET created_at=2"};db.conn().execute(sql,[]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap(),
        }
        assert_eq!(common(&app,&context).await["ok"],false,"{change}");let value=set(&app,"peer",&context,false).await;assert_eq!(value["ok"],false,"{change}: {value}");assert_ne!(value["error"]["outcomeUnknown"],true);assert_eq!(calls(&app,"blocked.set"),0);assert_eq!(calls(&app,"contacts.common_chats"),0);app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn received_common_page_and_set_replies_refuse_original_equal_birth_owner_replacement() {
    for method in ["common","list","set"] {
        let (_root,app,thread,selection)=fixture("good").await;let profile=sender(&app,&thread,&selection).await;let context=profile["value"]["userContext"].clone();let old=app.core.accounts().storage_observation_for("owner").await.unwrap();let birth=old.owner().created_at;
        let gate=checkpoint(&app,"user_control_reply");let caller=match method {"common"=>pending_common(app.clone(),context),"set"=>pending_set(app.clone(),"peer".into(),context,false),_=>{let app=app.clone();tokio::spawn(async move{page(&app,&Value::Null).await})}};gate.reached().await;
        tokio::time::timeout(Duration::from_secs(5),app.core.accounts().remove("owner")).await.unwrap().unwrap();app.core.accounts().add(NewAccount::new("users_fixture").id("owner").no_start()).await.unwrap();
        app.read(move|db| {db.conn().execute("UPDATE account SET created_at=?1 WHERE account_id='owner'",[birth]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap();let _=seed(&app,&thread,"replacement","equal-birth replacement").await;
        let fresh=app.core.accounts().storage_observation_for("owner").await.unwrap();assert_ne!(old,fresh);assert_eq!(old.owner().created_at,fresh.owner().created_at);gate.release();let value=caller.await.unwrap();clear(&app);
        assert_eq!(value["ok"],false,"{method}: {value}");assert_eq!(value["error"]["outcomeUnknown"]==true,method=="set");assert!(lock(&app.pinned.user_controls).entries.values().all(|proof|proof.original.owner.is_revoked()));app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_shared_four_jobs_keep_lost_callers_and_fifth_busy_does_not_consume_write_proof() {
    let (_root,app,thread,selection)=fixture("hold:contacts.common_chats").await;let profile=sender(&app,&thread,&selection).await;let context=profile["value"]["userContext"].clone();let mut callers=Vec::new();
    for _ in 0..4 {callers.push(pending_common(app.clone(),context.clone()));}wait_for(||calls(&app,"contacts.common_chats")==4).await;for caller in callers {caller.abort();let _=caller.await;}
    assert_eq!(app.pinned.slots.available_permits(),0);assert_eq!(set(&app,"peer",&context,false).await["error"]["code"],"conflict");assert_eq!(calls(&app,"blocked.set"),0);
    control(&app,"fixture-release").await;wait_for(||app.pinned.slots.available_permits()==4).await;assert_eq!(set(&app,"peer",&context,false).await["ok"],true);assert_eq!(calls(&app,"blocked.set"),1);app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn profile_and_list_same_user_actual_guard_is_nonwaiting_and_rejection_preserves_new_proof() {
    let (_root,app,thread,selection)=fixture("hold:blocked.set").await;let profile=sender(&app,&thread,&selection).await;let caller=pending_set(app.clone(),"peer".into(),profile["value"]["userContext"].clone(),false);wait_for(||calls(&app,"blocked.set")==1).await;caller.abort();let _=caller.await;
    let list=page(&app,&Value::Null).await;assert_eq!(list["ok"],true,"{list}");let context=list["value"]["userContext"].clone();assert_eq!(set(&app,"peer",&context,false).await["error"]["code"],"conflict");assert_eq!(calls(&app,"blocked.set"),1);
    assert!(lock(&app.pinned.user_controls).entries.contains_key(context.as_str().unwrap()));assert_eq!(lock(&app.pinned.user_controls).users.len(),1);
    control(&app,"fixture-release").await;wait_for(||lock(&app.pinned.user_controls).users.is_empty()).await;let caller=pending_set(app.clone(),"peer".into(),context,false);wait_for(||calls(&app,"blocked.set")==2).await;control(&app,"fixture-release").await;assert_eq!(caller.await.unwrap()["ok"],true);app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn empty_attestation_validation_and_marker_first_errors_never_optimistically_patch_profile() {
    for (mode,unknown) in [("good",false),("extended-empty",false),("bad-empty",true),("unknown-marker",true),("denied",false)] {
        let (_root,app,thread,selection)=fixture(mode).await;let profile=sender(&app,&thread,&selection).await;let context=profile["value"]["userContext"].clone();let value=set(&app,"peer",&context,false).await;
        if matches!(mode,"good"|"extended-empty") {assert_eq!(value["ok"],true,"{mode}: {value}");assert!(value["value"].is_null());}else {assert_eq!(value["ok"],false);assert_eq!(value["error"]["outcomeUnknown"]==true,unknown,"{mode}: {value}");}
        assert!(!value.to_string().contains("Private user"));assert_eq!(set(&app,"peer",&context,false).await["ok"],false);assert_eq!(calls(&app,"blocked.set"),1);assert_eq!(calls(&app,"contacts.info"),1,"no automatic post-action profile RPC");assert_eq!(profile["value"]["profile"]["isBlocked"],true);
        app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn ignored_native_cancel_and_lost_shutdown_waiter_retain_actual_user_slot_and_directory() {
    let (root,app,thread,selection)=fixture("hold:blocked.set").await;let demo=app._demo.clone();let profile=sender(&app,&thread,&selection).await;let caller=pending_set(app.clone(),"peer".into(),profile["value"]["userContext"].clone(),false);wait_for(||calls(&app,"blocked.set")==1).await;caller.abort();let _=caller.await;
    let closing={let app=app.clone();tokio::spawn(async move{app.shutdown().await})};wait_for(||trace(&app).iter().any(|row|row.get("cancel").is_some())).await;assert!(!closing.is_finished());closing.abort();let _=closing.await;
    assert_eq!(app.pinned.slots.available_permits(),3);assert_eq!(lock(&app.pinned.user_controls).users.len(),1);assert!(App::open(config(&root),None).await.is_err());control(&app,"fixture-release").await;
    tokio::time::timeout(Duration::from_secs(5),app.shutdown()).await.unwrap();assert_eq!(app.pinned.slots.available_permits(),4);assert!(lock(&app.pinned.user_controls).users.is_empty());drop(app);
    let reopened=App::open(config(&root),None).await.unwrap();reopened.shutdown().await;drop(reopened);drop(demo);
}

fn nth_checkpoint(app:&App,phase:&'static str,nth:usize)->Checkpoint {let gate=Arc::new(Gate::default());let actual=gate.clone();let seen=AtomicUsize::new(0);*app.pinned.checkpoint.lock().unwrap()=Some(Arc::new(move|at|if at==phase&&seen.fetch_add(1,Ordering::SeqCst)+1==nth {actual.hold();}));Checkpoint {gate}}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn final_bound_read_retains_actual_user_guard_binding_and_directory_during_owner_removal() {
    let (_root,app,thread,selection)=fixture("good").await;let profile=sender(&app,&thread,&selection).await;let owner=app.core.accounts().storage_observation_for("owner").await.unwrap();let directory=app.core.host().config().state_dir("owner").parent().unwrap().to_owned();
    let gate=nth_checkpoint(&app,"user_control_check",2);let caller=pending_set(app.clone(),"peer".into(),profile["value"]["userContext"].clone(),false);gate.reached().await;caller.abort();let _=caller.await;
    let removing={let app=app.clone();tokio::spawn(async move{app.core.accounts().remove("owner").await})};tokio::time::timeout(Duration::from_secs(5),owner.revocation().cancelled()).await.unwrap();assert!(!removing.is_finished());assert!(directory.is_dir());assert_eq!(app.pinned.slots.available_permits(),3);assert_eq!(lock(&app.pinned.user_controls).users.len(),1);
    gate.release();tokio::time::timeout(Duration::from_secs(5),removing).await.unwrap().unwrap().unwrap();clear(&app);wait_for(||app.pinned.slots.available_permits()==4).await;assert!(!directory.exists());app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn after_actual_final_snapshot_control_loss_is_unknown_and_old_run_reply_never_adopts_new_run() {
    for phase in ["user_control_checked","user_control_reply"] {
        let (_root,app,thread,selection)=fixture("good").await;let profile=sender(&app,&thread,&selection).await;let gate=if phase=="user_control_checked" {nth_checkpoint(&app,phase,2)}else{checkpoint(&app,phase)};
        let caller=pending_set(app.clone(),"peer".into(),profile["value"]["userContext"].clone(),false);gate.reached().await;app.core.host().stop_account("users_fixture","owner").await.unwrap();app.core.accounts().start("owner").await.unwrap();
        gate.release();let value=caller.await.unwrap();clear(&app);assert_eq!(value["error"]["outcomeUnknown"],true,"{phase}: {value}");assert_eq!(calls(&app,"blocked.set"),1);app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_final_blocking_projection_does_not_release_on_cancelled_shutdown_waiter() {
    let (root,app,_,_)=fixture("good").await;let gate=checkpoint(&app,"user_control_projection");let caller={let app=app.clone();tokio::spawn(async move{page(&app,&Value::Null).await})};gate.reached().await;
    let closing={let app=app.clone();tokio::spawn(async move{app.shutdown().await})};tokio::time::timeout(Duration::from_secs(5),app.pinned.stop.cancelled()).await.unwrap();assert!(!closing.is_finished());closing.abort();let _=closing.await;
    assert_eq!(app.pinned.slots.available_permits(),3);assert!(App::open(config(&root),None).await.is_err());gate.release();let value=caller.await.unwrap();clear(&app);assert_eq!(value["ok"],false);assert_ne!(value["error"]["outcomeUnknown"],true);
    tokio::time::timeout(Duration::from_secs(5),app.shutdown()).await.unwrap();assert_eq!(app.pinned.slots.available_permits(),4);
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn whole_chat_sender_proof_binds_its_actual_topic_incarnation() {
    let (_root,app,topic,selection)=fixture("good").await;let whole=Thread {topic_id:None,..topic};let profile=sender(&app,&whole,&selection).await;assert_eq!(profile["ok"],true,"{profile}");let context=profile["value"]["userContext"].clone();assert!(context.is_string());
    app.read(|db| {db.conn().execute("UPDATE topic SET created_at=2 WHERE topic_id='topic'",[]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap();
    assert_eq!(common(&app,&context).await["ok"],false);assert_eq!(set(&app,"peer",&context,false).await["ok"],false);assert_eq!(calls(&app,"blocked.set"),0);app.shutdown().await;
}
