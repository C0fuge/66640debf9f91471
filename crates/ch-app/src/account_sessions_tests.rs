//! Real isolated Host, original metadata bindings and finite completion ownership.
use super::*;
use crate::App;
use ch_core::{host::MemorySecretStore,runtime::{CoreConfig,NewAccount}};
use std::{path::{Path,PathBuf},sync::{Condvar,atomic::AtomicUsize}};
fn config(root:&Path)->CoreConfig {
    let mut config=CoreConfig::new(root,Arc::new(MemorySecretStore::new()));config.host.env.insert("CH_SESSIONS_TRACE".into(),root.join("trace.jsonl").to_string_lossy().into_owned());
    for key in ["CH_DATA_DIR","HOME","XDG_CONFIG_HOME","XDG_DATA_HOME","XDG_STATE_HOME","XDG_CACHE_HOME","XDG_RUNTIME_DIR"] {let path=root.join(key);std::fs::create_dir_all(&path).unwrap();config.host.env.insert(key.into(),path.to_string_lossy().into_owned());}config
}
async fn fixture(mode:&str)->(PathBuf,Arc<App>) {
    let temp=tempfile::tempdir().unwrap();let root=temp.path().to_owned();let plugin=root.join("plugins/sessions_fixture");std::fs::create_dir_all(&plugin).unwrap();let script=Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/account_sessions_plugin.py");
    std::fs::write(plugin.join("plugin.json"),json!({"id":"sessions_fixture","name":"Synthetic sessions","version":"0.0.1","api_version":"1.0.0","entry":["python3","-B","-s",script,mode],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
    let app=Arc::new(App::open(config(&root),Some(temp)).await.unwrap());let mut startup=app.core.subscribe();app.core.accounts().add(NewAccount::new("sessions_fixture").id("owner")).await.unwrap();
    wait_for(||app.core.host().account("sessions_fixture","owner").is_some_and(|info|info.state==AccountState::Connected&&(mode=="unknown-self"||info.me.is_some()))).await;
    // A Host snapshot can persist state/me BEFORE the separate status ingest
    // creates its self handle. Observe the actual committed ingest, not just
    // an equal-looking account row or a completed Host handshake.
    let known_self=mode!="unknown-self";
    tokio::time::timeout(Duration::from_secs(5),async {loop {
        if let ch_core::runtime::CoreChange::Ingested {plugin_id,applied}=startup.recv().await.expect("startup ingest bus")
            && plugin_id=="sessions_fixture"&&applied.account_id=="owner"&&applied.event=="status"
            && applied.changes.iter().any(|change|matches!(change,ch_core::ingest::Change::AccountStatus {state,me,..}
                if state=="connected"&&me.as_deref()==if known_self {Some("self")}else{None})) {break;}
    }}).await.expect("actual committed synthetic status ingest");(root,app)
}
async fn call(app:&App,method:&str,params:Value)->Value {app.request(json!({"method":method,"params":params})).await}
async fn list(app:&App)->Value {call(app,"listAccountSessions",json!({"accountId":"owner"})).await}
async fn terminate(app:&App,context:&Value,target:Value)->Value {call(app,"terminateAccountSessions",json!({"accountId":"owner","sessionContext":context,"sessionId":target})).await}
fn pending_list(app:Arc<App>)->JoinHandle<Value> {tokio::spawn(async move{list(&app).await})}
fn pending_terminate(app:Arc<App>,context:Value)->JoinHandle<Value> {tokio::spawn(async move{terminate(&app,&context,Value::Null).await})}
async fn control(app:&App,chat:&str) {let _:Value=app.core.host().call("sessions_fixture","messages.fetch_recent",&json!({"account_id":"owner","chat_id":chat,"limit":1})).await.unwrap();}
fn trace(app:&App)->Vec<Value> {std::fs::read_to_string(app.core.data_dir().join("trace.jsonl")).unwrap_or_default().lines().map(|line|serde_json::from_str(line).unwrap()).collect()}
fn calls(app:&App,method:&str)->usize {trace(app).iter().filter(|row|row["method"]==method).count()}
async fn wait_for(mut condition:impl FnMut()->bool) {tokio::time::timeout(Duration::from_secs(5),async {while !condition() {tokio::time::sleep(Duration::from_millis(5)).await;}}).await.unwrap();}
#[derive(Default)] struct Gate {count:AtomicUsize,open:Mutex<bool>,wake:Condvar}
impl Gate {fn hold(&self) {self.count.fetch_add(1,Ordering::SeqCst);let mut open=lock(&self.open);while !*open {open=self.wake.wait(open).unwrap_or_else(std::sync::PoisonError::into_inner);}}fn release(&self) {*lock(&self.open)=true;self.wake.notify_all();}async fn reached(&self) {wait_for(||self.count.load(Ordering::SeqCst)>0).await;}}
struct Checkpoint {gate:Arc<Gate>}
impl std::ops::Deref for Checkpoint {type Target=Gate;fn deref(&self)->&Gate {&self.gate}}
impl Drop for Checkpoint {fn drop(&mut self) {self.gate.release();}}
fn nth_checkpoint(app:&App,phase:&'static str,nth:usize)->Checkpoint {let gate=Arc::new(Gate::default());let held=gate.clone();let seen=AtomicUsize::new(0);*app.pinned.checkpoint.lock().unwrap()=Some(Arc::new(move|at|if at==phase&&seen.fetch_add(1,Ordering::SeqCst)+1==nth {held.hold();}));Checkpoint {gate}}
fn clear(app:&App) {*app.pinned.checkpoint.lock().unwrap()=None;}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn whole_list_projects_exact_required_nullable_observations_with_no_cache_or_native_extra_calls() {
    for mode in ["good","minimal","unknown-self"] {
        let (_root,app)=fixture(mode).await;
        let known_self=mode!="unknown-self";let before=app.read(move|db| {
            let handles=ch_db::list_handles(db.conn(),"owner")?;
            assert_eq!(handles.iter().map(|row|row.user_id.as_str()).collect::<Vec<_>>(),if known_self {vec!["self"]}else{vec![]},"status.me alone owns the initial handle");
            for table in ["message","conversation","outbox"] {assert_eq!(db.conn().query_row(&format!("SELECT count(*) FROM {table}"),[],|row|row.get::<_,i64>(0)).map_err(ch_db::Error::from)?,0,"baseline {table}");}
            Ok(handles)
        }).await.unwrap();
        let value=list(&app).await;assert_eq!(value["ok"],true,"{value}");let view=&value["value"];assert_eq!(view["items"].as_array().unwrap().len(),3);
        assert_eq!(view["items"][1]["sessionId"],"-9223372036854775808");assert_eq!(view["items"][2]["sessionId"],"9223372036854775807");assert_eq!(view["items"][0].as_object().unwrap().len(),11);
        assert_eq!(view["items"][0]["platform"],"");assert_eq!(view["items"][0]["device"],"Literal <device>");assert_eq!(view["items"][0]["current"],true);assert!(!value.to_string().contains("private-secret"));
        if mode=="minimal" {for field in ["ip","country","location","createdAt","activeAt","official"] {assert!(view["items"][0][field].is_null());}}
        else {assert_eq!(view["items"][0]["createdAt"],"0");assert_eq!(view["items"][0]["official"],false);assert_eq!(view["items"][0]["ip"],"");}
        assert_eq!(view["sessionContext"].is_null(),mode=="unknown-self");assert_eq!(calls(&app,"sessions.list"),1);assert_eq!(calls(&app,"sessions.terminate"),0);
        app.read(move|db| {for table in ["message","conversation","outbox"] {assert_eq!(db.conn().query_row(&format!("SELECT count(*) FROM {table}"),[],|row|row.get::<_,i64>(0)).map_err(ch_db::Error::from)?,0,"after read {table}");}
            assert_eq!(ch_db::list_handles(db.conn(),"owner")?,before,"session read must neither add nor alter the committed self handle");Ok(())}).await.unwrap();app.shutdown().await;
    }
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn empty_duplicate_current_and_excessive_snapshots_refuse_as_a_whole() {
    for mode in ["empty","duplicate","two-current","no-current","bad-current","missing-required","too-many","too-wide","big-projection","no-caps"] {
        let (_root,app)=fixture(mode).await;let value=list(&app).await;assert_eq!(value["ok"],false,"{mode}: {value}");assert_ne!(value["error"]["outcomeUnknown"],true);assert!(lock(&app.pinned.account_sessions).entries.is_empty());app.shutdown().await;
    }
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn target_is_required_nullable_exact_issued_and_never_current_or_numeric() {
    let (_root,app)=fixture("good").await;let view=list(&app).await;let context=&view["value"]["sessionContext"];
    let omitted=call(&app,"terminateAccountSessions",json!({"accountId":"owner","sessionContext":context})).await;assert_eq!(omitted["error"]["code"],"invalid_request");
    for target in [json!("0"),json!("foreign"),json!(123)] {assert_eq!(terminate(&app,context,target).await["ok"],false);}
    assert_eq!(calls(&app,"sessions.terminate"),0);let result=terminate(&app,context,json!("-9223372036854775808")).await;assert_eq!(result["ok"],true,"{result}");
    let actual=trace(&app).into_iter().find(|row|row["method"]=="sessions.terminate").unwrap();assert_eq!(actual["params"]["session_id"],"-9223372036854775808");assert_eq!(list(&app).await["value"]["items"].as_array().unwrap().len(),2);
    assert_eq!(terminate(&app,context,Value::Null).await["ok"],false);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn explicit_null_omits_only_native_target_and_never_auto_refreshes_or_changes_old_rows() {
    for mode in ["good","current-only"] {let (_root,app)=fixture(mode).await;let view=list(&app).await;let before=view.clone();let result=terminate(&app,&view["value"]["sessionContext"],Value::Null).await;assert_eq!(result["ok"],true,"{result}");assert_eq!(view,before);assert_eq!(calls(&app,"sessions.list"),1);assert_eq!(calls(&app,"sessions.terminate"),1);
        let actual=trace(&app).into_iter().find(|row|row["method"]=="sessions.terminate").unwrap();assert!(actual["params"].get("session_id").is_none());app.shutdown().await;}
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_four_held_lists_keep_lost_callers_and_fifth_busy_preserves_issued_context() {
    let (_root,app)=fixture("good").await;let view=list(&app).await;let context=&view["value"]["sessionContext"];control(&app,"fixture-hold-list").await;
    let mut pending=Vec::new();for _ in 0..4 {pending.push(pending_list(app.clone()));}wait_for(||calls(&app,"sessions.list")==5).await;
    for caller in pending {caller.abort();let _=caller.await;}assert_eq!(app.pinned.slots.available_permits(),0);assert_eq!(terminate(&app,context,Value::Null).await["error"]["code"],"conflict");assert!(lock(&app.pinned.account_sessions).entries.contains_key(context.as_str().unwrap()));
    control(&app,"fixture-release").await;wait_for(||app.pinned.slots.available_permits()==4).await;assert_eq!(terminate(&app,context,Value::Null).await["ok"],true);assert_eq!(calls(&app,"sessions.terminate"),1);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn account_write_guard_refuses_new_lists_and_an_old_held_list_cannot_issue_new_authority() {
    let (_root,app)=fixture("good").await;let view=list(&app).await;control(&app,"fixture-hold-list").await;let old=pending_list(app.clone());wait_for(||calls(&app,"sessions.list")==2).await;
    control(&app,"fixture-hold-write").await;let write=pending_terminate(app.clone(),view["value"]["sessionContext"].clone());wait_for(||calls(&app,"sessions.terminate")==1).await;
    assert_eq!(list(&app).await["error"]["code"],"conflict");assert_eq!(calls(&app,"sessions.list"),2);assert_eq!(terminate(&app,&view["value"]["sessionContext"],Value::Null).await["ok"],false);assert_eq!(calls(&app,"sessions.terminate"),1);
    control(&app,"fixture-release").await;assert_eq!(old.await.unwrap()["ok"],false);assert_eq!(write.await.unwrap()["ok"],true);assert!(lock(&app.pinned.account_sessions).entries.is_empty());assert!(lock(&app.pinned.account_sessions).writing.is_empty());app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn real_native_refusal_unknown_markers_and_malformed_empty_never_rearm_proof() {
    for mode in ["denied","unknown-marker","bad-empty"] {let (_root,app)=fixture(mode).await;let view=list(&app).await;let result=terminate(&app,&view["value"]["sessionContext"],Value::Null).await;
        assert_eq!(result["ok"],false,"{mode}");assert_eq!(result["error"]["outcomeUnknown"]==true,mode!="denied");assert_eq!(terminate(&app,&view["value"]["sessionContext"],Value::Null).await["ok"],false);assert_eq!(calls(&app,"sessions.terminate"),1);assert_eq!(calls(&app,"sessions.list"),1);app.shutdown().await;}
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn original_account_run_caps_self_expiry_and_foreign_context_are_not_healed() {
    for change in ["run","caps","self","expired","foreign"] {let (_root,app)=fixture("good").await;let view=list(&app).await;let context=&view["value"]["sessionContext"];
        match change {
            "run"=>{app.core.host().stop_account("sessions_fixture","owner").await.unwrap();app.core.accounts().start("owner").await.unwrap();},
            "caps"=>{let previous=lock(&app.pinned.account_sessions).entries.get(context.as_str().unwrap()).unwrap().original.caps.clone();app.core.host().restart_plugin("sessions_fixture").await.unwrap();wait_for(||app.core.host().plugin_state("sessions_fixture").and_then(|state|state.capabilities().cloned()).is_some_and(|caps|!Arc::ptr_eq(&previous,&caps))).await;},
            "self"=>{control(&app,"fixture-new-self").await;wait_for(||app.core.host().account("sessions_fixture","owner").and_then(|info|info.me).is_some_and(|me|me.id=="different-self")).await;},
            "expired"=>{lock(&app.pinned.account_sessions).entries.get_mut(context.as_str().unwrap()).unwrap().expires=Instant::now()-Duration::from_secs(1);},
            _=>{},
        }
        let result=if change=="foreign" {call(&app,"terminateAccountSessions",json!({"accountId":"foreign","sessionContext":context,"sessionId":null})).await}else{terminate(&app,context,Value::Null).await};assert_eq!(result["ok"],false,"{change}");assert_ne!(result["error"]["outcomeUnknown"],true);assert_eq!(calls(&app,"sessions.terminate"),0);app.shutdown().await;
    }
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn held_native_write_and_lost_shutdown_waiter_retain_actual_account_guard_and_directory() {
    let (root,app)=fixture("good").await;let demo=app._demo.clone();let view=list(&app).await;control(&app,"fixture-hold-write").await;let pending=pending_terminate(app.clone(),view["value"]["sessionContext"].clone());wait_for(||calls(&app,"sessions.terminate")==1).await;pending.abort();let _=pending.await;
    let closing={let app=app.clone();tokio::spawn(async move{app.shutdown().await})};wait_for(||trace(&app).iter().any(|row|row.get("cancel").is_some())).await;assert!(!closing.is_finished());closing.abort();let _=closing.await;
    assert_eq!(app.pinned.slots.available_permits(),3);assert_eq!(lock(&app.pinned.account_sessions).writing.len(),1);assert!(App::open(config(&root),None).await.is_err());control(&app,"fixture-release").await;
    tokio::time::timeout(Duration::from_secs(5),app.shutdown()).await.unwrap();assert_eq!(app.pinned.slots.available_permits(),4);assert!(lock(&app.pinned.account_sessions).writing.is_empty());drop(app);
    let reopened=App::open(config(&root),None).await.unwrap();reopened.shutdown().await;drop(reopened);drop(demo);
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn received_native_list_and_empty_refuse_recreated_equal_birth_original_owner() {
    for write in [false,true] {let (_root,app)=fixture("good").await;let view=list(&app).await;let owner=app.core.accounts().storage_observation_for("owner").await.unwrap();let birth=owner.owner().created_at;
        let gate=nth_checkpoint(&app,"account_sessions_reply",1);let caller=if write {pending_terminate(app.clone(),view["value"]["sessionContext"].clone())}else{pending_list(app.clone())};gate.reached().await;
        tokio::time::timeout(Duration::from_secs(5),app.core.accounts().remove("owner")).await.unwrap().unwrap();app.core.accounts().add(NewAccount::new("sessions_fixture").id("owner").no_start()).await.unwrap();
        app.read(move|db| {db.conn().execute("UPDATE account SET created_at=?1 WHERE account_id='owner'",[birth]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap();let fresh=app.core.accounts().storage_observation_for("owner").await.unwrap();assert_eq!(owner.owner().created_at,fresh.owner().created_at);assert_ne!(owner,fresh);
        gate.release();let result=caller.await.unwrap();clear(&app);assert_eq!(result["ok"],false,"{write}: {result}");assert_eq!(result["error"]["outcomeUnknown"]==true,write);app.shutdown().await;
    }
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn final_actual_binding_and_account_guard_outlive_caller_during_removal() {
    let (_root,app)=fixture("good").await;let view=list(&app).await;let owner=app.core.accounts().storage_observation_for("owner").await.unwrap();let gate=nth_checkpoint(&app,"account_sessions_check",2);
    let caller=pending_terminate(app.clone(),view["value"]["sessionContext"].clone());gate.reached().await;caller.abort();let _=caller.await;
    let removing={let core=app.core.clone();tokio::spawn(async move{core.accounts().remove("owner").await})};tokio::time::timeout(Duration::from_secs(5),owner.revocation().cancelled()).await.unwrap();assert!(!removing.is_finished());assert_eq!(app.pinned.slots.available_permits(),3);assert_eq!(lock(&app.pinned.account_sessions).writing.len(),1);
    gate.release();tokio::time::timeout(Duration::from_secs(5),removing).await.unwrap().unwrap().unwrap();clear(&app);wait_for(||app.pinned.slots.available_permits()==4&&lock(&app.pinned.account_sessions).writing.is_empty()).await;app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn post_callback_control_loss_is_unknown_and_session_proof_capacity_never_evicts() {
    let (_root,app)=fixture("good").await;let mut first=Value::Null;
    for index in 0..CONTEXTS {let value=list(&app).await;assert_eq!(value["ok"],true);assert!(value["value"]["sessionContext"].is_string());if index==0 {first=value["value"]["sessionContext"].clone();}}
    assert!(list(&app).await["value"]["sessionContext"].is_null());assert!(lock(&app.pinned.account_sessions).entries.contains_key(first.as_str().unwrap()));
    let gate=nth_checkpoint(&app,"account_sessions_checked",2);let pending=pending_terminate(app.clone(),first);gate.reached().await;app.core.host().stop_account("sessions_fixture","owner").await.unwrap();app.core.accounts().start("owner").await.unwrap();gate.release();let result=pending.await.unwrap();clear(&app);assert_eq!(result["error"]["outcomeUnknown"],true);assert_eq!(calls(&app,"sessions.terminate"),1);app.shutdown().await;
}
