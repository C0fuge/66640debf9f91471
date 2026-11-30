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
    let temp=tempfile::tempdir().unwrap();let root=temp.path().to_owned();let folder=root.join("plugins/users_fixture");std::fs::create_dir_all(&folder).unwrap();let script=Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/contact_management_plugin.py");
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
    let thread=Thread {account_id:"owner".into(),chat_id:"chat".into(),topic_id:Some("topic".into())};let selection=seed(&app,&thread,if mode=="self-sender" {"self"} else {"peer"}).await;(root,app,thread,selection)
}
async fn seed(app:&App,thread:&Thread,user:&str)->Value {
    let scope=thread.clone();let sender=user.to_owned();let row=app.core.ingest().with_ingest(move|ingest|->ch_db::Result<i64> {
        let tx=ingest.db().transaction()?;
        let chat=ch_db::insert_conversation(&tx,&ConversationRow {account_id:scope.account_id,chat_id:scope.chat_id,kind:"group".into(),created_at:1,..Default::default()})?;
        ch_db::insert_topic(&tx,&TopicRow {conversation_id:chat,topic_id:"topic".into(),title:"Closed".into(),closed:true,created_at:1,..Default::default()})?;
        let row=ch_db::insert_message(&tx,&ch_db::MessageRow {conversation_id:chat,message_id:"message".into(),topic_id:Some("topic".into()),direction:"in".into(),sender_id:Some(sender),sent_at:1,created_at:1,..Default::default()})?;
        tx.commit().map_err(ch_db::Error::from)?;Ok(row)
    }).await.expect("synthetic contact seed writer admission").expect("synthetic contact seed transaction");let history=call(app,"history",json!({"thread":thread,"window":{"kind":"latest"},"limit":32})).await;assert_eq!(history["ok"],true,"{history}");json!({"messageId":"message","rowKey":row.to_string(),"ownerContext":history["value"]["ownerContext"]})
}
async fn call(app:&App,method:&str,params:Value)->Value {app.request(json!({"method":method,"params":params})).await}
async fn sender(app:&App,thread:&Thread,selection:&Value)->Value {call(app,"getSenderProfile",json!({"thread":thread,"selection":selection})).await}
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

async fn lookup(app:&App,by_phone:bool)->Value {call(app,if by_phone {"lookupPhone"}else{"lookupUsername"},if by_phone {json!({"accountId":"owner","phone":"+1234567890"})}else{json!({"accountId":"owner","username":"@LiteralAlias"})}).await}
fn preserve()->Value {json!({"firstName":{"kind":"preserve"},"lastName":{"kind":"preserve"},"phone":{"kind":"preserve"}})}
fn add()->Value {json!({"kind":"add","fields":preserve()})}
async fn change(app:&App,context:&Value,intent:Value)->Value {call(app,"setContact",json!({"accountId":"owner","userId":"peer","contactContext":context,"change":intent})).await}
fn pending_change(app:Arc<App>,context:Value,intent:Value)->JoinHandle<Value> {tokio::spawn(async move{change(&app,&context,intent).await})}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn lookup_preserves_actual_nullable_aliases_and_issues_only_private_minimal_authority() {
    for by_phone in [false,true] {
        let (_root,app,_,_)=fixture("good").await;
        let before=app.read(|db| {
            let handles=ch_db::list_handles(db.conn(),"owner")?;assert_eq!(handles.iter().map(|row|row.user_id.as_str()).collect::<Vec<_>>(),vec!["self"],"startup status creates only the actual self contact");
            let parent=ch_db::get_conversation(db.conn(),"owner","chat")?.unwrap();let topic=ch_db::get_topic(db.conn(),parent.id,"topic")?.unwrap();let message=ch_db::get_message(db.conn(),parent.id,"message")?.unwrap();
            assert_eq!(db.conn().query_row("SELECT count(*) FROM outbox",[],|row|row.get::<_,i64>(0)).map_err(ch_db::Error::from)?,0);
            Ok((handles,parent,topic,message))
        }).await.unwrap();
        let value=lookup(&app,by_phone).await;assert_eq!(value["ok"],true,"{value}");let result=&value["value"];
        assert_eq!(result["contact"]["userId"],"peer");assert_eq!(result["contact"]["username"],"observed-alias");assert!(result["contact"]["phone"].is_null());assert_eq!(result["contact"]["lastName"],"");assert_eq!(result["contact"]["isContact"],false);assert!(result["contactContext"].is_string());assert!(result["conversation"].is_null());
        for private in ["private-secret","avatar","+1234567890","@LiteralAlias"] {assert!(!value.to_string().contains(private),"{private}");}
        {let registry=lock(&app.pinned.user_controls);let proof=registry.contact_entries.values().next().unwrap();assert_eq!(proof.user,"peer");assert!(!proof.membership);assert!(proof.source.is_none());}
        assert_eq!(calls(&app,"contacts.set"),0);app.read(move|db| {
            assert!(ch_db::get_conversation(db.conn(),"owner","group")?.is_none());
            assert_eq!(ch_db::list_handles(db.conn(),"owner")?,before.0,"lookup must neither import its contact nor alter self");
            assert_eq!(ch_db::get_conversation(db.conn(),"owner","chat")?,Some(before.1.clone()));
            assert_eq!(ch_db::get_topic(db.conn(),before.1.id,"topic")?,Some(before.2));
            assert_eq!(ch_db::get_message(db.conn(),before.1.id,"message")?,Some(before.3));
            assert_eq!(db.conn().query_row("SELECT count(*) FROM outbox",[],|row|row.get::<_,i64>(0)).map_err(ch_db::Error::from)?,0);Ok(())
        }).await.unwrap();app.shutdown().await;
    }
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn branch_shapes_and_self_unknown_membership_deleted_missing_caps_remain_honest() {
    for mode in ["conversation","both-result","bad-kind","bad-id","empty-result","self-result","unknown-self","unknown-membership","deleted-result","no-caps"] {
        let (_root,app,_,_)=fixture(mode).await;let value=lookup(&app,false).await;
        if matches!(mode,"both-result"|"bad-kind"|"bad-id") {assert_eq!(value["ok"],false,"{mode}: {value}");}
        else {assert_eq!(value["ok"],true,"{mode}: {value}");assert!(value["value"]["contactContext"].is_null(),"{mode}: {value}");}
        if mode=="conversation" {let chat=&value["value"]["conversation"];assert_eq!(chat.as_object().unwrap().len(),5);assert!(chat["isForum"].is_null());assert_eq!(lookup(&app,true).await["ok"],false,"phone must not adopt conversation");}
        if mode=="empty-result" {assert!(value["value"]["contact"].is_null());assert!(value["value"]["conversation"].is_null());}
        app.shutdown().await;
    }
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn explicit_field_intents_omit_preserved_native_fields_and_never_copy_query_phone() {
    for (mode,intent,expected) in [("good",add(),json!({"account_id":"owner","user_id":"peer","add":true})),
        ("existing",json!({"kind":"remove"}),json!({"account_id":"owner","user_id":"peer","add":false})),
        ("existing",json!({"kind":"edit","fields":{"firstName":{"kind":"set","value":" Literal name "},"lastName":{"kind":"preserve"},"phone":{"kind":"set","value":"+1234567890"}}}),json!({"account_id":"owner","user_id":"peer","add":true,"first_name":" Literal name ","phone":"+1234567890"}))] {
        let (_root,app,_,_)=fixture(mode).await;let value=lookup(&app,false).await;let context=&value["value"]["contactContext"];
        assert_eq!(change(&app,context,intent.clone()).await["ok"],true);let actual=trace(&app).into_iter().find(|row|row["method"]=="contacts.set").unwrap();assert_eq!(actual["params"],expected);
        assert_eq!(change(&app,context,intent).await["ok"],false,"single-use even successful Empty");assert_eq!(calls(&app,"contacts.set"),1);app.shutdown().await;
    }
}
#[test]
fn strict_field_intents_reject_clear_extra_fields_empty_names_invalid_phone_and_no_change_edit() {
    for bad in [json!({"kind":"remove","fields":preserve()}),json!({"kind":"clear"}),json!({"kind":"add","fields":{"firstName":null,"lastName":{"kind":"preserve"},"phone":{"kind":"preserve"}}}),json!({"kind":"add","fields":{"firstName":{"kind":"preserve","value":"ignored"},"lastName":{"kind":"preserve"},"phone":{"kind":"preserve"}}})] {assert!(serde_json::from_value::<Change>(bad).is_err());}
    for (field,value) in [("firstName",""),("lastName","  "),("phone",""),("phone","１２３"),("phone","+123-456")] {
        let mut fields=preserve();fields[field]=json!({"kind":"set","value":value});let change:Change=serde_json::from_value(json!({"kind":"edit","fields":fields})).unwrap();assert!(change.params("owner","peer",true).is_err());
    }
    let no_change:Change=serde_json::from_value(json!({"kind":"edit","fields":preserve()})).unwrap();assert!(no_change.params("owner","peer",true).is_err());
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn sender_proof_is_independent_from_blocking_and_binds_whole_chat_actual_topic() {
    let (_root,app,thread,selection)=fixture("good").await;let whole=Thread {topic_id:None,..thread};let view=sender(&app,&whole,&selection).await;assert!(view["value"]["contactContext"].is_string());assert_ne!(view["value"]["contactContext"],view["value"]["userContext"]);
    let own=call(&app,"getOwnProfile",json!({"accountId":"owner"})).await;assert!(own["value"]["contactContext"].is_null());
    app.read(|db| {db.conn().execute("UPDATE topic SET created_at=created_at+1 WHERE topic_id='topic'",[]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap();assert_eq!(change(&app,&view["value"]["contactContext"],add()).await["ok"],false);assert_eq!(calls(&app,"contacts.set"),0);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn native_refusal_unsupported_hidden_preserve_and_unknown_empty_are_not_fake_success() {
    for mode in ["denied","hidden-existing","unknown-marker","bad-empty"] {
        let (_root,app,_,_)=fixture(mode).await;let value=lookup(&app,false).await;
        let intent=if mode=="hidden-existing" {let mut fields=preserve();fields["firstName"]=json!({"kind":"set","value":"Updated"});json!({"kind":"edit","fields":fields})}else{add()};
        let result=change(&app,&value["value"]["contactContext"],intent.clone()).await;assert_eq!(result["ok"],false,"{mode}");assert_eq!(result["error"]["outcomeUnknown"]==true,matches!(mode,"unknown-marker"|"bad-empty"));
        assert_eq!(change(&app,&value["value"]["contactContext"],intent).await["ok"],false);assert_eq!(calls(&app,"contacts.set"),1);app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn real_shared_four_lookups_keep_lost_callers_and_busy_write_does_not_consume_proof() {
    let (_root,app,thread,selection)=fixture("hold:lookup.username").await;let profile=sender(&app,&thread,&selection).await;let context=profile["value"]["contactContext"].clone();assert!(context.is_string());
    let mut reads=Vec::new();for _ in 0..4 {let app=app.clone();reads.push(tokio::spawn(async move{lookup(&app,false).await}));}wait_for(||calls(&app,"lookup.username")==4).await;
    for read in reads {read.abort();let _=read.await;}assert_eq!(change(&app,&context,add()).await["error"]["code"],"conflict");assert!(lock(&app.pinned.user_controls).contact_entries.contains_key(context.as_str().unwrap()));
    control(&app,"fixture-release").await;wait_for(||app.pinned.slots.available_permits()==4).await;assert_eq!(change(&app,&context,add()).await["ok"],true);assert_eq!(calls(&app,"contacts.set"),1);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_contact_and_block_writes_share_one_nonwaiting_user_guard_and_cross_invalidate() {
    for held in ["contacts.set","blocked.set"] {
        let (_root,app,thread,selection)=fixture(&format!("hold:{held}")).await;let profile=sender(&app,&thread,&selection).await;let old_contact=profile["value"]["contactContext"].clone();let old_user=profile["value"]["userContext"].clone();
        let first=if held=="contacts.set" {pending_change(app.clone(),old_contact.clone(),add())}else{let app=app.clone();let context=old_user.clone();tokio::spawn(async move{set(&app,"peer",&context,false).await})};wait_for(||calls(&app,held)==1).await;
        if held=="contacts.set" {assert_eq!(set(&app,"peer",&old_user,false).await["ok"],false);}else{assert_eq!(change(&app,&old_contact,add()).await["ok"],false);}
        let fresh=sender(&app,&thread,&selection).await;let context=if held=="contacts.set" {fresh["value"]["userContext"].clone()}else{fresh["value"]["contactContext"].clone()};
        let busy=if held=="contacts.set" {set(&app,"peer",&context,false).await}else{change(&app,&context,add()).await};assert_eq!(busy["error"]["code"],"conflict");
        {let registry=lock(&app.pinned.user_controls);assert!(registry.entries.contains_key(context.as_str().unwrap())||registry.contact_entries.contains_key(context.as_str().unwrap()),"same-user contention consumes no proof");}
        control(&app,"fixture-release").await;assert_eq!(first.await.unwrap()["ok"],true);wait_for(||lock(&app.pinned.user_controls).users.is_empty()).await;
        let next=if held=="contacts.set" {set(&app,"peer",&context,false).await}else{change(&app,&context,add()).await};assert_eq!(next["ok"],true,"{held}: {next}");app.shutdown().await;
    }
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn original_run_self_and_exact_capability_identity_are_not_recaptured_on_redeem() {
    for change_kind in ["run","self","caps","expired"] {
        let (_root,app,_,_)=fixture("good").await;let found=lookup(&app,false).await;let context=&found["value"]["contactContext"];
        match change_kind {
            "run"=>{app.core.host().stop_account("users_fixture","owner").await.unwrap();app.core.accounts().start("owner").await.unwrap();},
            "self"=>{control(&app,"fixture-new-self").await;wait_for(||app.core.host().account("users_fixture","owner").and_then(|info|info.me).is_some_and(|me|me.id=="different-self")).await;},
            "caps"=>{let previous=lock(&app.pinned.user_controls).contact_entries.get(context.as_str().unwrap()).unwrap().original.caps.clone();app.core.host().restart_plugin("users_fixture").await.unwrap();wait_for(||app.core.host().plugin_state("users_fixture").and_then(|state|state.capabilities().cloned()).is_some_and(|caps|!Arc::ptr_eq(&previous,&caps))).await;},
            _=>{let mut registry=lock(&app.pinned.user_controls);registry.contact_entries.get_mut(context.as_str().unwrap()).unwrap().expires=Instant::now()-Duration::from_secs(1);},
        }
        assert_eq!(change(&app,context,add()).await["ok"],false,"{change_kind}");assert_eq!(calls(&app,"contacts.set"),0);app.shutdown().await;
    }
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_contact_reply_after_original_run_control_loss_is_unknown_without_cache_patch() {
    let (_root,app,_,_)=fixture("good").await;let found=lookup(&app,false).await;let gate=checkpoint(&app,"user_control_reply");let pending=pending_change(app.clone(),found["value"]["contactContext"].clone(),add());gate.reached().await;
    app.core.host().stop_account("users_fixture","owner").await.unwrap();app.core.accounts().start("owner").await.unwrap();gate.release();let value=pending.await.unwrap();clear(&app);assert_eq!(value["error"]["outcomeUnknown"],true);assert_eq!(calls(&app,"contacts.set"),1);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn held_contact_caller_and_shutdown_waiter_loss_retain_real_job_guard_and_directory() {
    let (root,app,_,_)=fixture("hold:contacts.set").await;let demo=app._demo.clone();let found=lookup(&app,false).await;let pending=pending_change(app.clone(),found["value"]["contactContext"].clone(),add());wait_for(||calls(&app,"contacts.set")==1).await;pending.abort();let _=pending.await;
    let closing={let app=app.clone();tokio::spawn(async move{app.shutdown().await})};wait_for(||trace(&app).iter().any(|row|row.get("cancel").is_some())).await;assert!(!closing.is_finished());closing.abort();let _=closing.await;
    assert_eq!(app.pinned.slots.available_permits(),3);assert_eq!(lock(&app.pinned.user_controls).users.len(),1);assert!(App::open(config(&root),None).await.is_err());control(&app,"fixture-release").await;
    tokio::time::timeout(Duration::from_secs(5),app.shutdown()).await.unwrap();assert_eq!(app.pinned.slots.available_permits(),4);assert!(lock(&app.pinned.user_controls).users.is_empty());drop(app);
    let reopened=App::open(config(&root),None).await.unwrap();reopened.shutdown().await;drop(reopened);drop(demo);
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn received_lookup_and_contact_empty_cannot_adopt_recreated_equal_birth_owner() {
    for write in [false,true] {
        let (_root,app,thread,_selection)=fixture("good").await;let found=lookup(&app,false).await;let owner=app.core.accounts().storage_observation_for("owner").await.unwrap();let birth=owner.owner().created_at;
        let gate=checkpoint(&app,"user_control_reply");let pending=if write {pending_change(app.clone(),found["value"]["contactContext"].clone(),add())}else{let app=app.clone();tokio::spawn(async move{lookup(&app,false).await})};gate.reached().await;
        tokio::time::timeout(Duration::from_secs(5),app.core.accounts().remove("owner")).await.unwrap().unwrap();app.core.accounts().add(NewAccount::new("users_fixture").id("owner").no_start()).await.unwrap();
        app.read(move|db| {db.conn().execute("UPDATE account SET created_at=?1 WHERE account_id='owner'",[birth]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap();let _fresh_selection=seed(&app,&thread,"replacement").await;
        let fresh=app.core.accounts().storage_observation_for("owner").await.unwrap();assert_eq!(owner.owner().created_at,fresh.owner().created_at);assert_ne!(owner,fresh);
        gate.release();let value=pending.await.unwrap();clear(&app);assert_eq!(value["ok"],false,"{write}: {value}");assert_eq!(value["error"]["outcomeUnknown"]==true,write);assert!(owner.is_revoked());app.shutdown().await;
    }
}
fn nth_checkpoint(app:&App,phase:&'static str,nth:usize)->Checkpoint {let gate=Arc::new(Gate::default());let held=gate.clone();let seen=AtomicUsize::new(0);*app.pinned.checkpoint.lock().unwrap()=Some(Arc::new(move|at|if at==phase&&seen.fetch_add(1,Ordering::SeqCst)+1==nth {held.hold();}));Checkpoint {gate}}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_final_contact_snapshot_holds_guard_and_binding_after_caller_loss() {
    let (_root,app,thread,selection)=fixture("good").await;let view=sender(&app,&thread,&selection).await;let owner=app.core.accounts().storage_observation_for("owner").await.unwrap();
    let gate=nth_checkpoint(&app,"contact_check",2);let pending=pending_change(app.clone(),view["value"]["contactContext"].clone(),add());gate.reached().await;pending.abort();let _=pending.await;
    let removing={let core=app.core.clone();tokio::spawn(async move{core.accounts().remove("owner").await})};tokio::time::timeout(Duration::from_secs(5),owner.revocation().cancelled()).await.unwrap();
    assert!(!removing.is_finished());assert_eq!(app.pinned.slots.available_permits(),3);assert_eq!(lock(&app.pinned.user_controls).users.len(),1);
    gate.release();tokio::time::timeout(Duration::from_secs(5),removing).await.unwrap().unwrap().unwrap();clear(&app);wait_for(||app.pinned.slots.available_permits()==4&&lock(&app.pinned.user_controls).users.is_empty()).await;assert_eq!(calls(&app,"contacts.set"),1);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_final_contact_completion_rechecks_control_after_callback_settles() {
    let (_root,app,_,_)=fixture("good").await;let found=lookup(&app,false).await;let gate=nth_checkpoint(&app,"contact_checked",2);let pending=pending_change(app.clone(),found["value"]["contactContext"].clone(),add());gate.reached().await;
    app.core.host().stop_account("users_fixture","owner").await.unwrap();app.core.accounts().start("owner").await.unwrap();gate.release();let value=pending.await.unwrap();clear(&app);assert_eq!(value["error"]["outcomeUnknown"],true);assert_eq!(calls(&app,"contacts.set"),1);app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn held_lookup_cannot_issue_contact_authority_after_contact_or_block_write_epoch_changes() {
    for write_contact in [false,true] {
        let (_root,app,thread,selection)=fixture("hold:lookup.username").await;let view=sender(&app,&thread,&selection).await;
        let pending={let app=app.clone();tokio::spawn(async move{lookup(&app,false).await})};wait_for(||calls(&app,"lookup.username")==1).await;
        let result=if write_contact {change(&app,&view["value"]["contactContext"],add()).await}else{set(&app,"peer",&view["value"]["userContext"],false).await};assert_eq!(result["ok"],true,"{result}");
        control(&app,"fixture-release").await;let stale=pending.await.unwrap();assert_eq!(stale["ok"],false);assert_ne!(stale["error"]["outcomeUnknown"],true);assert!(lock(&app.pinned.user_controls).contact_entries.is_empty());app.shutdown().await;
    }
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn contact_context_capacity_returns_readonly_results_without_live_eviction() {
    let (_root,app,_,_)=fixture("good").await;let mut first=Value::Null;
    for index in 0..CONTEXTS {let value=lookup(&app,false).await;assert_eq!(value["ok"],true);assert!(value["value"]["contactContext"].is_string());if index==0 {first=value["value"]["contactContext"].clone();}}
    let value=lookup(&app,false).await;assert_eq!(value["ok"],true);assert!(value["value"]["contactContext"].is_null());assert_eq!(value["value"]["contact"]["userId"],"peer");
    assert_eq!(lock(&app.pinned.user_controls).contact_entries.len(),CONTEXTS);assert_eq!(change(&app,&first,add()).await["ok"],true,"first live proof is never evicted for a later read");app.shutdown().await;
}
