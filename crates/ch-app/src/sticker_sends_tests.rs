//! Actual NDJSON Host + FULL SQLite + owned App tasks, in isolated temporary namespaces.
use super::*;
use crate::App;
use ch_core::{host::MemorySecretStore,runtime::{CoreConfig,NewAccount,SpecDefaults}};
use ch_db::{ConversationRow,MessageRow};
use std::{path::Path,sync::{Condvar,atomic::{AtomicUsize,Ordering}}};
fn thread()->Value {json!({"accountId":"owner","chatId":"chat","topicId":null})}
async fn call(app:&App,method:&str,params:Value)->Value {app.request(json!({"method":method,"params":params})).await}
async fn step<T>(name:&str,work:impl std::future::Future<Output=T>)->T {tokio::time::timeout(Duration::from_secs(5),work).await.unwrap_or_else(|_|panic!("sticker send step: {name}"))}
async fn wait(mut check:impl FnMut()->bool) {step("actual observation",async{while !check(){tokio::task::yield_now().await;}}).await;}
async fn fixture(mode:&str)->Arc<App> {
    let root=tempfile::tempdir().unwrap();let plugin=root.path().join("plugins/sticker_send_fixture");std::fs::create_dir_all(&plugin).unwrap();
    let script=Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/sticker_send_plugin.py");
    std::fs::write(plugin.join("plugin.json"),json!({"id":"sticker_send_fixture","name":"Synthetic send","version":"0.0.1","api_version":"1.3.0","entry":["python3","-B","-s",script,mode],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
    let mut config=CoreConfig::new(root.path(),Arc::new(MemorySecretStore::new()));config.host.env.insert("CH_STICKER_SEND_TRACE".into(),root.path().join("trace.jsonl").to_string_lossy().into_owned());
    for key in ["HOME","CH_DATA_DIR","XDG_CONFIG_HOME","XDG_DATA_HOME","XDG_STATE_HOME","XDG_CACHE_HOME","XDG_RUNTIME_DIR"] {let path=root.path().join(key);std::fs::create_dir_all(&path).unwrap();config.host.env.insert(key.into(),path.to_string_lossy().into_owned());}
    let app=Arc::new(App::open(config,Some(root)).await.unwrap());app.core.accounts().set_spec_defaults(SpecDefaults {ghost:true,..Default::default()});
    let mut bus=app.core.subscribe();app.core.accounts().add(NewAccount::new("sticker_send_fixture").id("owner")).await.unwrap();
    step("actual committed status",async{loop {if let ch_core::runtime::CoreChange::Ingested {applied,..}=bus.recv().await.unwrap()&&applied.account_id=="owner"&&applied.event=="status"{break;}}}).await;
    wait(||app.core.host().account("sticker_send_fixture","owner").is_some_and(|a|a.state==ch_protocol::events::AccountState::Connected)).await;
    app.core.ingest().with_ingest(|ing|->ch_db::Result<()> {let tx=ing.db().transaction()?;let chat=ch_db::insert_conversation(&tx,&ConversationRow {account_id:"owner".into(),chat_id:"chat".into(),kind:"group".into(),title:Some("Literal <destination>".into()),created_at:10,..Default::default()})?;
        ch_db::insert_message(&tx,&MessageRow {conversation_id:chat,message_id:"7".into(),direction:"in".into(),text:Some("Existing draft context".into()),sent_at:10,created_at:20,..Default::default()})?;tx.commit()?;Ok(())}).await.unwrap().unwrap();app
}
async fn list(app:&App,target:bool)->Value {let mut params=json!({"accountId":"owner","source":"recent"});
        if target {params["sendTarget"]=json!({"thread":thread(),"replyTo":null});}call(app,"listStickerChoices",params).await}
fn intent(view:&Value,key:&str)->Value {json!({"thread":thread(),"stickerId":"issued.static","sendContext":view["value"]["sendContext"],"requestKey":key,"replyTo":null})}
async fn control(app:&App,command:&str) {let _:Value=app.core.host().call("sticker_send_fixture","messages.fetch_recent",&json!({"account_id":"owner","chat_id":command,"limit":1})).await.unwrap();}
fn trace(app:&App)->Vec<Value> {std::fs::read_to_string(app.core.data_dir().join("trace.jsonl")).unwrap_or_default().lines().map(|r|serde_json::from_str(r).unwrap()).collect()}
fn calls(app:&App,method:&str)->usize {trace(app).iter().filter(|r|r["method"]==method).count()}
async fn terminal(app:&App,params:&Value)->Value {step("terminal receipt",async{loop {let result=call(app,"getStickerAdmission",params.clone()).await;
        if matches!(result["value"]["status"].as_str(),Some("sent"|"refused"|"unknown")){return result;}tokio::task::yield_now().await;}}).await}
async fn counts(app:&App)->(i64,i64,i64) {app.read(|db|Ok((db.conn().query_row("SELECT count(*) FROM message",[],|r|r.get(0)).map_err(ch_db::Error::from)?,db.conn().query_row("SELECT count(*) FROM outbox",[],|r|r.get(0)).map_err(ch_db::Error::from)?,db.conn().query_row("SELECT count(*) FROM sticker_send",[],|r|r.get(0)).map_err(ch_db::Error::from)?))).await.unwrap()}
#[test]
fn both_operations_require_same_exact_identity_and_explicit_nullable_reply() {
    let params=json!({"thread":thread(),"stickerId":"s","sendContext":"c","requestKey":"k","replyTo":null});
    for method in ["enqueueSticker","getStickerAdmission"] {assert!(serde_json::from_value::<crate::wire::Request>(json!({"method":method,"params":params})).is_ok());for field in ["thread","stickerId","sendContext","requestKey","replyTo"] {let mut bad=params.clone();bad.as_object_mut().unwrap().remove(field);assert!(serde_json::from_value::<crate::wire::Request>(json!({"method":method,"params":bad})).is_err(),"{field}");}}
    assert!(serde_json::from_value::<crate::wire::Request>(json!({"method":"listStickerChoices","params":{"accountId":"owner","source":"recent","sendTarget":null}})).is_err());
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn source_is_seven_fields_and_target_owns_independent_send_permission_only_when_known() {
    for mode in ["good","unknown-self","no-send"] {let app=fixture(mode).await;let plain=list(&app,false).await;assert_eq!(plain["value"].as_object().unwrap().len(),7);assert!(plain["value"]["sendContext"].is_null());let targeted=list(&app,true).await;assert_eq!(targeted["ok"],true,"{targeted}");assert_eq!(targeted["value"]["sendContext"].is_string(),mode=="good");
        if mode=="good"{assert_ne!(targeted["value"]["sendContext"],targeted["value"]["previewContext"]);}assert_eq!(counts(&app).await,(1,0,0));app.shutdown().await;}
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_single_attempt_duplicate_lookup_and_unknown_absence_never_create_echo_or_second_send() {
    let app=fixture("good").await;let view=list(&app,true).await;let params=intent(&view,"stable-key");let first=call(&app,"enqueueSticker",params.clone()).await;assert_eq!(first["value"]["status"],"queued","{first}");assert_eq!(first["value"].as_object().unwrap().len(),5);let end=terminal(&app,&params).await;assert_eq!(end["value"]["status"],"sent","{end}");assert_eq!(end["value"]["messageId"],"42");assert_eq!(counts(&app).await,(2,0,1));assert_eq!(calls(&app,"stickers.send"),1);
    assert_eq!(call(&app,"enqueueSticker",params.clone()).await["value"],end["value"]);let mut changed=params.clone();changed["stickerId"]=json!("other");assert_eq!(call(&app,"getStickerAdmission",changed).await["error"]["code"],"conflict");let mut absent=params.clone();absent["requestKey"]=json!("never-admitted");assert_eq!(call(&app,"getStickerAdmission",absent.clone()).await["value"],json!({"requestKey":"never-admitted","status":"unknown","sendId":null,"messageId":null,"errorCode":"outcomeUnknown"}));assert_eq!(call(&app,"enqueueSticker",absent).await["value"]["status"],"unknown");assert_eq!(calls(&app,"stickers.send"),1);
    let wire=trace(&app).into_iter().find(|r|r["method"]=="stickers.send").unwrap();assert_eq!(wire["params"],json!({"account_id":"owner","chat_id":"chat","sticker_id":"issued.static"}));app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn malformed_or_foreign_confirmations_are_unknown_and_native_unknown_marker_wins() {
    for mode in ["wrong-peer","wrong-topic","wrong-reply","wrong-kind","bad-id","oversize","unknown-marker","denied","channel-sender"] {let app=fixture(mode).await;let params=intent(&list(&app,true).await,"attempt");assert_eq!(call(&app,"enqueueSticker",params.clone()).await["ok"],true);let result=terminal(&app,&params).await;let expected=match mode {"denied"=>"refused","channel-sender"=>"sent",_=>"unknown"};assert_eq!(result["value"]["status"],expected,"{mode}: {result}");assert_eq!(calls(&app,"stickers.send"),1);assert_eq!(counts(&app).await,(if expected=="sent"{2}else{1},0,1));assert!(!result.to_string().contains("private-detail"));app.shutdown().await;}
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn held_native_job_keeps_account_lane_and_all_four_real_slots_without_consuming_busy_proof() {
    let app=fixture("good").await;let a=intent(&list(&app,true).await,"a");let b=intent(&list(&app,true).await,"b");control(&app,"hold").await;assert_eq!(call(&app,"enqueueSticker",a.clone()).await["value"]["status"],"queued");wait(||calls(&app,"stickers.send")==1).await;assert_eq!(call(&app,"enqueueSticker",b.clone()).await["error"]["code"],"conflict");
    let mut reads=Vec::new();for _ in 0..3 {let cloned=app.clone();reads.push(tokio::spawn(async move{list(&cloned,false).await}));}wait(||calls(&app,"stickers.recent")==5).await;assert_eq!(call(&app,"enqueueSticker",b.clone()).await["error"]["code"],"conflict");assert_eq!(counts(&app).await,(1,0,1));control(&app,"release").await;for read in reads {assert_eq!(read.await.unwrap()["ok"],true);}assert_eq!(terminal(&app,&a).await["value"]["status"],"sent");wait(||!app.pinned.sticker_sends.lock().unwrap().writing.contains("owner")).await;assert_eq!(call(&app,"enqueueSticker",b.clone()).await["ok"],true);assert_eq!(terminal(&app,&b).await["value"]["status"],"sent");assert_eq!(calls(&app,"stickers.send"),2);app.shutdown().await;
}
#[derive(Default)]struct Gate {entered:AtomicUsize,open:Mutex<bool>,wake:Condvar}
impl Gate {fn hold(&self){self.entered.fetch_add(1,Ordering::SeqCst);let mut open=self.open.lock().unwrap();while !*open{open=self.wake.wait(open).unwrap();}}fn release(&self){*self.open.lock().unwrap()=true;self.wake.notify_all();}}
struct Release(Arc<Gate>);impl Drop for Release {fn drop(&mut self){self.0.release();}}
fn checkpoint(app:&App,phase:&'static str)->Release {let gate=Arc::new(Gate::default());let held=gate.clone();*app.pinned.checkpoint.lock().unwrap()=Some(Arc::new(move|at|if at==phase{held.hold();}));Release(gate)}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn genuine_pending_reservation_is_not_missing_and_lost_caller_never_releases_owned_work() {
    let app=fixture("good").await;let params=intent(&list(&app,true).await,"pending");let gate=checkpoint(&app,"sticker_send_before_lookup");let cloned=app.clone();let request=params.clone();let caller=tokio::spawn(async move{call(&cloned,"enqueueSticker",request).await});wait(||gate.0.entered.load(Ordering::SeqCst)==1).await;
    assert_eq!(counts(&app).await,(1,0,0));let pending=call(&app,"getStickerAdmission",params.clone()).await;assert_eq!(pending["value"],json!({"requestKey":"pending","status":"pending","sendId":null,"messageId":null,"errorCode":null}));assert_eq!(call(&app,"enqueueSticker",params.clone()).await["value"],pending["value"]);caller.abort();gate.0.release();*app.pinned.checkpoint.lock().unwrap()=None;assert_eq!(terminal(&app,&params).await["value"]["status"],"sent");assert_eq!(calls(&app,"stickers.send"),1);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn same_original_self_change_after_actual_dispatch_is_unknown_without_history_ingestion() {
    let app=fixture("good").await;let params=intent(&list(&app,true).await,"held");control(&app,"hold").await;call(&app,"enqueueSticker",params.clone()).await;wait(||calls(&app,"stickers.send")==1).await;control(&app,"self-change").await;wait(||app.core.host().account("sticker_send_fixture","owner").and_then(|a|a.me).is_some_and(|me|me.id=="other")).await;control(&app,"release").await;assert_eq!(terminal(&app,&params).await["value"]["status"],"unknown");assert_eq!(counts(&app).await,(1,0,1));app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_shutdown_waits_for_cancellation_resistant_native_work_after_lost_waiter() {
    let app=fixture("good").await;let params=intent(&list(&app,true).await,"shutdown");control(&app,"hold").await;call(&app,"enqueueSticker",params).await;wait(||calls(&app,"stickers.send")==1).await;let closed=app.clone();let waiter=tokio::spawn(async move{closed.shutdown().await});wait(||trace(&app).iter().any(|r|r.get("cancel").is_some())).await;assert!(!waiter.is_finished());waiter.abort();control(&app,"release").await;step("actual close",app.shutdown()).await;assert_eq!(calls(&app,"stickers.send"),1);
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_forum_no_bare_reply_accepts_topic_header_and_rejects_wrong_header() {
    for mode in ["good","wrong-reply"] {let app=fixture(mode).await;app.core.ingest().with_ingest(|ing|->ch_db::Result<()> {let tx=ing.db().transaction()?;let chat=ch_db::get_conversation(&tx,"owner","chat")?.unwrap();ch_db::insert_topic(&tx,&ch_db::TopicRow {conversation_id:chat.id,topic_id:"99".into(),title:"Actual topic".into(),created_at:30,..Default::default()})?;tx.commit()?;Ok(())}).await.unwrap().unwrap();
        let scope=json!({"accountId":"owner","chatId":"chat","topicId":"99"});let view=call(&app,"listStickerChoices",json!({"accountId":"owner","source":"recent","sendTarget":{"thread":scope,"replyTo":null}})).await;assert_eq!(view["ok"],true,"{view}");let mut params=intent(&view,"topic");params["thread"]=scope;assert_eq!(call(&app,"enqueueSticker",params.clone()).await["ok"],true);let receipt=terminal(&app,&params).await;assert_eq!(receipt["value"]["status"],if mode=="good"{"sent"}else{"unknown"},"{receipt}");assert_eq!(calls(&app,"stickers.send"),1);app.shutdown().await;
    }
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn retained_completed_identity_keeps_original_owner_negative_fence_before_and_after_query() {
    for held in [false,true] {let app=fixture("good").await;let params=intent(&list(&app,true).await,"retained");call(&app,"enqueueSticker",params.clone()).await;assert_eq!(terminal(&app,&params).await["value"]["status"],"sent");wait(||!app.pinned.sticker_sends.lock().unwrap().writing.contains("owner")).await;
        let owner=app.core.accounts().storage_observation_for("owner").await.unwrap();let birth=owner.owner().created_at;let mut gate=None;let mut caller=None;
        if held {let blocked=checkpoint(&app,"sticker_send_lookup_reply");let cloned=app.clone();let request=params.clone();caller=Some(tokio::spawn(async move{call(&cloned,"getStickerAdmission",request).await}));wait(||blocked.0.entered.load(Ordering::SeqCst)>0).await;gate=Some(blocked);}
        // Revoke the ACTUAL issuer token while keeping the SQL account/journal with equal birth.
        // This is precisely the negative state of an interrupted/failed owner removal.
        owner.revocation().cancel();let stored=app.read(|db|Ok(ch_db::get_account(db.conn(),"owner")?.unwrap())).await.unwrap();assert_eq!(stored.created_at,birth);assert_eq!(counts(&app).await,(2,0,1));
        if let Some(gate)=gate {gate.0.release();}*app.pinned.checkpoint.lock().unwrap()=None;
        let result=if let Some(caller)=caller {caller.await.unwrap()}else{call(&app,"getStickerAdmission",params.clone()).await};assert_eq!(result["value"]["status"],"unknown","{result}");assert!(result["value"]["sendId"].is_null());assert_eq!(call(&app,"enqueueSticker",params).await["value"]["status"],"unknown");assert_eq!(calls(&app,"stickers.send"),1);app.shutdown().await;
    }
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn terminal_keys_live_only_in_durable_journal_and_owner_memory_is_bounded_per_account() {
    let app=fixture("good").await;
    for n in 0..6 {let params=intent(&list(&app,true).await,&format!("key-{n}"));assert_eq!(call(&app,"enqueueSticker",params.clone()).await["ok"],true);assert_eq!(terminal(&app,&params).await["value"]["status"],"sent");wait(||!app.pinned.sticker_sends.lock().unwrap().writing.contains("owner")).await;let controls=app.pinned.sticker_sends.lock().unwrap();assert_eq!(controls.attempts.len(),0);assert_eq!(controls.owners.len(),1);}
    assert_eq!(counts(&app).await,(2,0,6));let owner=app.core.accounts().storage_observation_for("owner").await.unwrap();assert!(!owner.is_revoked());step("actual account removal",app.core.accounts().remove("owner")).await.unwrap();wait(||app.pinned.sticker_sends.lock().unwrap().owners.is_empty()).await;assert!(owner.is_revoked());assert_eq!(counts(&app).await,(0,0,0));app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn opaque_stamp_is_only_a_bounded_negative_fence_and_never_a_proof_or_cold_hash_bypass() {
    let app=fixture("good").await;let view=list(&app,true).await;let context=view["value"]["sendContext"].as_str().unwrap();assert_eq!(context.len(),98);let params=intent(&view,"sealed");call(&app,"enqueueSticker",params.clone()).await;assert_eq!(terminal(&app,&params).await["value"]["status"],"sent");wait(||!app.pinned.sticker_sends.lock().unwrap().writing.contains("owner")).await;
    let mut forged=params.clone();let mut segments=context.split('.').map(str::to_owned).collect::<Vec<_>>();segments[0]="e".repeat(32);forged["sendContext"]=json!(segments.join("."));assert_eq!(call(&app,"getStickerAdmission",forged.clone()).await["error"]["code"],"conflict");assert_eq!(call(&app,"enqueueSticker",forged).await["error"]["code"],"conflict");assert_eq!(calls(&app,"stickers.send"),1);
    // Exercise negative parsing using two ACTUAL issued observations, with no dispatch or grant
    // from this metadata-only registry. The second fixture stands for a genuinely rearmed owner.
    let fresh=fixture("good").await;let fresh_view=list(&fresh,true).await;let proof=fresh.pinned.sticker_sends.lock().unwrap().entries.get(fresh_view["value"]["sendContext"].as_str().unwrap()).unwrap().clone();
    let old=app.pinned.sticker_sends.lock().unwrap().owners.get("owner").unwrap().owner.clone();old.revocation().cancel();
    {let mut controls=app.pinned.sticker_sends.lock().unwrap();assert!(controls.lookup_owner("owner",context).is_err());let renewed=controls.issue(proof.proof,proof.target,proof.rows).unwrap();assert_ne!(renewed,context);assert_eq!(renewed.split('.').next(),context.split('.').next());assert!(controls.lookup_owner("owner",context).is_err());assert!(controls.lookup_owner("owner",&renewed).unwrap().is_some());assert_eq!(controls.owners.len(),1);}
    assert_eq!(call(&app,"getStickerAdmission",params).await["value"]["status"],"unknown");assert_eq!(calls(&app,"stickers.send"),1);app.shutdown().await;fresh.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn revocation_between_current_check_and_reservation_leaves_no_phantom_pending_or_busy_lane() {
    let app=fixture("good").await;let view=list(&app,true).await;let params=intent(&view,"reservation-race");let owner=app.core.accounts().storage_observation_for("owner").await.unwrap();
    let gate=checkpoint(&app,"sticker_send_before_reservation");let cloned=app.clone();let request=params.clone();let caller=tokio::spawn(async move{call(&cloned,"enqueueSticker",request).await});wait(||gate.0.entered.load(Ordering::SeqCst)>0).await;
    owner.revocation().cancel();gate.0.release();assert_eq!(caller.await.unwrap()["error"]["code"],"conflict");*app.pinned.checkpoint.lock().unwrap()=None;
    {let controls=app.pinned.sticker_sends.lock().unwrap();assert!(controls.attempts.is_empty());assert!(controls.writing.is_empty());assert!(controls.entries.contains_key(view["value"]["sendContext"].as_str().unwrap()));}
    {let slots=app.pinned.slots.clone().try_acquire_many_owned(4).expect("all actual slots released");drop(slots);}
    assert_eq!(counts(&app).await,(1,0,0));assert_eq!(calls(&app,"stickers.send"),0);assert_eq!(call(&app,"getStickerAdmission",params).await["value"]["status"],"unknown");
    // Actual committed removal/addition yields a genuine new owner and target read, never healing
    // the old context. Old pending/guard state must not block this explicit new intent.
    step("remove original owner",app.core.accounts().remove("owner")).await.unwrap();let mut bus=app.core.subscribe();app.core.accounts().add(NewAccount::new("sticker_send_fixture").id("owner")).await.unwrap();step("replacement status",async{loop{if let ch_core::runtime::CoreChange::Ingested {applied,..}=bus.recv().await.unwrap()&&applied.account_id=="owner"&&applied.event=="status"{break;}}}).await;
    app.core.ingest().with_ingest(|ing|->ch_db::Result<()> {let tx=ing.db().transaction()?;ch_db::insert_conversation(&tx,&ConversationRow {account_id:"owner".into(),chat_id:"chat".into(),kind:"group".into(),created_at:10,..Default::default()})?;tx.commit()?;Ok(())}).await.unwrap().unwrap();
    let fresh=list(&app,true).await;assert!(fresh["value"]["sendContext"].is_string(),"{fresh}");assert_ne!(fresh["value"]["sendContext"],view["value"]["sendContext"]);let next=intent(&fresh,"explicit-new-owner");assert_eq!(call(&app,"enqueueSticker",next.clone()).await["value"]["status"],"queued");assert_eq!(terminal(&app,&next).await["value"]["status"],"sent");app.shutdown().await;
}
