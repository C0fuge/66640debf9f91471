//! Real isolated FULL writer and actual Host frame fences, no platform account.
use super::*;
use crate::{host::MemorySecretStore,runtime::{CoreConfig,NewAccount,SpecDefaults}};
use serde_json::json;
use std::{path::Path,time::Duration,sync::{Condvar,Mutex,atomic::AtomicUsize}};
async fn wait(mut check:impl FnMut()->bool) {tokio::time::timeout(Duration::from_secs(5),async{while !check(){tokio::task::yield_now().await;}}).await.expect("actual sticker Core observation");}
async fn fixture()->(tempfile::TempDir,Arc<Core>,AccountStorageObservation,Target) {
    let temp=tempfile::tempdir().unwrap();let folder=temp.path().join("plugins/sticker_send_fixture");std::fs::create_dir_all(&folder).unwrap();let script=Path::new(env!("CARGO_MANIFEST_DIR")).join("../ch-app/tests/fixtures/sticker_send_plugin.py");
    std::fs::write(folder.join("plugin.json"),json!({"id":"sticker_send_fixture","name":"Synthetic send","version":"0.0.1","api_version":"1.3.0","entry":["python3","-B","-s",script,"good"],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();let mut config=CoreConfig::new(temp.path(),Arc::new(MemorySecretStore::new()));config.host.env.insert("CH_STICKER_SEND_TRACE".into(),temp.path().join("trace.jsonl").to_string_lossy().into_owned());
    for key in ["HOME","CH_DATA_DIR","XDG_CONFIG_HOME","XDG_DATA_HOME","XDG_STATE_HOME","XDG_CACHE_HOME","XDG_RUNTIME_DIR"]{let dir=temp.path().join(key);std::fs::create_dir_all(&dir).unwrap();config.host.env.insert(key.into(),dir.to_string_lossy().into_owned());}
    let core=Arc::new(Core::open(config).await.unwrap());core.accounts().set_spec_defaults(SpecDefaults {ghost:true,..Default::default()});let mut bus=core.subscribe();core.accounts().add(NewAccount::new("sticker_send_fixture").id("owner")).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5),async{loop{if let crate::runtime::CoreChange::Ingested {applied,..}=bus.recv().await.unwrap()&&applied.account_id=="owner"&&applied.event=="status"{break;}}}).await.unwrap();
    wait(||core.host().account("sticker_send_fixture","owner").and_then(|a|a.me).is_some()).await;let owner=core.accounts().storage_observation_for("owner").await.unwrap();let original=owner.clone();
    let target=core.ingest().with_ingest(move|ing|->Result<Target>{let tx=ing.db().transaction()?;ch_db::insert_conversation(&tx,&ch_db::ConversationRow {account_id:"owner".into(),chat_id:"chat".into(),kind:"group".into(),created_at:11,..Default::default()})?;let result=Target::capture(&tx,&original,"chat",None,None)?;tx.commit().map_err(ch_db::Error::from)?;Ok(result)}).await.unwrap().unwrap();(temp,core,owner,target)
}
fn id(key:&str)->Identity {Identity {account:"owner".into(),key:key.into(),proof:[1;32],intent:[2;32]}}
fn authority(core:&Core,owner:AccountStorageObservation,target:Target)->Arc<Authority> {Authority::new(owner,target,"issued.static",CancellationToken::new(),Instant::now()+Duration::from_secs(300),Arc::new(||true),core.host().running_account_token("sticker_send_fixture","owner").unwrap()).unwrap()}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn full_duplicate_lookup_never_reissues_grant_and_cold_recovery_never_dispatches() {
    let (_temp,core,owner,target)=fixture().await;assert!(recover(&core).await);let a=authority(&core,owner,target);let fresh=admit(&core,id("one"),a.clone()).await.unwrap();assert!(fresh.grant.is_some());let again=admit(&core,id("one"),a).await.unwrap();assert!(again.grant.is_none());assert_eq!(fresh.receipt.send_id,again.receipt.send_id);drop(fresh.grant);
    core.managed_proofs().with_transaction(|full|->ch_db::Result<()> {let mode:String=full.transaction().query_row("PRAGMA journal_mode",[],|r|r.get(0))?;let sync:i64=full.transaction().query_row("PRAGMA synchronous",[],|r|r.get(0))?;assert_eq!(mode.to_lowercase(),"wal");assert_eq!(sync,2);Ok(())}).await.unwrap().unwrap();
    assert!(recover(&core).await);assert_eq!(lookup(&core,id("one")).await.unwrap().status,"refused");let mut changed=id("one");changed.intent=[3;32];assert!(matches!(lookup(&core,changed).await,Err(Error::Conflict)));let db=core.open_db().unwrap();assert_eq!(db.conn().query_row("SELECT count(*) FROM outbox",[],|r|r.get::<_,i64>(0)).unwrap(),0);assert_eq!(db.conn().query_row("SELECT count(*) FROM message",[],|r|r.get::<_,i64>(0)).unwrap(),0);core.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_pre_frame_sql_refusal_sends_no_frame_and_keeps_plugin_healthy() {
    for changed in ["chat","expiry","run"] {let (temp,core,owner,target)=fixture().await;let mut a=authority(&core,owner.clone(),target);let admission=admit(&core,id("one"),a.clone()).await.unwrap();let row=admission.grant.unwrap().row;
        let row_id=row.id.clone();core.managed_proofs().with_transaction(move|full|ch_db::transition_sticker_send(full.transaction(),&row_id,"queued","sending",None,None)).await.unwrap().unwrap();
        if changed=="chat" {core.ingest().with_ingest(|ing|ing.db().conn().execute("UPDATE conversation SET created_at=created_at+1 WHERE chat_id='chat'",[])).await.unwrap().unwrap();}
        if changed=="expiry" {Arc::get_mut(&mut a).expect("only grant authority retained here").expires=Instant::now()-Duration::from_secs(1);}
        if changed=="run" {a.run.cancel();}
        let binding=core.accounts().storage_binding_for_observation(&owner).await.unwrap();let published=Arc::new(AtomicBool::new(false));
        let send=core.ingest().with_ingest(|i|i.ordinary_send_fence().send("owner","chat").unwrap()).await.unwrap();
        let permit=StickerFramePermit {core:core.clone(),authority:a,row,published:published.clone(),_binding:binding,_send:Arc::new(send)};
        let result=core.host().call_sticker_once(permit,CancellationToken::new()).await;assert!(result.is_err());assert!(!published.load(Ordering::SeqCst));assert!(core.host().plugin_state("sticker_send_fixture").is_some_and(|s|s.is_running()));let value:Value=core.host().call("sticker_send_fixture","messages.fetch_recent",&json!({"account_id":"owner","chat_id":"probe","limit":1})).await.unwrap();assert_eq!(value,json!({"messages":[]}));assert!(!std::fs::read_to_string(temp.path().join("trace.jsonl")).unwrap_or_default().contains("stickers.send"));core.shutdown().await;
    }
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn one_owned_full_result_keeps_earlier_native_id_row_metadata_and_does_not_create_stub() {
    let (_temp,core,owner,target)=fixture().await;let a=authority(&core,owner,target);let admission=admit(&core,id("one"),a.clone()).await.unwrap();let row=admission.grant.unwrap().row;let row_id=row.id.clone();
    core.managed_proofs().with_transaction(move|full|ch_db::transition_sticker_send(full.transaction(),&row_id,"queued","sending",None,None)).await.unwrap().unwrap();
    let actual:Message=serde_json::from_value(json!({"id":"42","chat_id":"chat","direction":"out","sent_at":"2026-11-30T00:00:00Z","media":{"kind":"sticker","sticker":{"format":"static"}}})).unwrap();let echo=actual.clone();
    core.ingest().with_ingest(move|ing|{let applied=ing.apply("sticker_send_fixture",ch_protocol::events::Event::MessagesUpsert(ch_protocol::events::MessagesUpsertEvent {live:false,account_id:"owner".into(),messages:vec![echo]}));assert!(applied.is_ok());let conn=ing.db().conn();conn.execute("UPDATE message SET sender_name='New label',views=99,text='Current body' WHERE message_id='42'",[]).unwrap();}).await.unwrap();
    assert_eq!(settle(&core,&row,&a,"sent",None,Some(&actual),true).await.unwrap().status,"sent");let db=core.open_db().unwrap();let stored=ch_db::get_message(db.conn(),a.target.chat.id,"42").unwrap().unwrap();assert_eq!(stored.sender_name.as_deref(),Some("New label"));assert_eq!(stored.text.as_deref(),Some("Current body"));assert_eq!(stored.views,Some(99));assert_eq!(db.conn().query_row("SELECT count(*) FROM message_version",[],|r|r.get::<_,i64>(0)).unwrap(),0);core.shutdown().await;
}
#[derive(Default)]struct Gate {entered:AtomicUsize,open:Mutex<bool>,wake:Condvar}
impl Gate {fn hold(&self){self.entered.fetch_add(1,Ordering::SeqCst);let mut opened=self.open.lock().unwrap();while !*opened{opened=self.wake.wait(opened).unwrap();}}fn release(&self){*self.open.lock().unwrap()=true;self.wake.notify_all();}}
struct Release(Arc<Gate>);impl Drop for Release {fn drop(&mut self){self.0.release();}}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn lost_admission_waiter_retains_actual_full_worker_and_original_guard_until_commit() {
    let (_temp,core,owner,target)=fixture().await;let gate=Release(Arc::new(Gate::default()));let blocked=gate.0.clone();let mut a=authority(&core,owner,target);Arc::get_mut(&mut a).unwrap().live=Arc::new(move||{blocked.hold();true});let c=core.clone();let caller=tokio::spawn(async move{admit(&c,id("one"),a).await});wait(||gate.0.entered.load(Ordering::SeqCst)>0).await;caller.abort();gate.0.release();
    let row=tokio::time::timeout(Duration::from_secs(5),async{loop {if let Ok(receipt)=lookup(&core,id("one")).await&&receipt.send_id.is_some(){break receipt;}tokio::task::yield_now().await;}}).await.unwrap();assert_eq!(row.status,"queued");assert!(recover(&core).await);assert_eq!(lookup(&core,id("one")).await.unwrap().status,"refused");core.shutdown().await;
}
