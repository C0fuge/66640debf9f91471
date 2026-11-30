//! Actual NDJSON pack reads and genuine returned-document purpose proofs, isolated only.
use super::*;
use crate::{App,CachedMediaRequest};
use ch_core::{host::MemorySecretStore,runtime::{CoreConfig,NewAccount,SpecDefaults}};
use ch_db::ConversationRow;
use std::{path::Path,sync::{Condvar,atomic::{AtomicUsize,Ordering}}};
pub(in crate::pinned) async fn step<T>(work:impl std::future::Future<Output=T>)->T {tokio::time::timeout(Duration::from_secs(5),work).await.expect("pack fixture deadline")}
pub(in crate::pinned) async fn wait(mut check:impl FnMut()->bool){step(async{while !check(){tokio::task::yield_now().await;}}).await;}
pub(in crate::pinned) fn config(root:&Path)->CoreConfig {let mut config=CoreConfig::new(root,Arc::new(MemorySecretStore::new()));config.host.env.insert("CH_STICKER_SEND_TRACE".into(),root.join("trace.jsonl").to_string_lossy().into_owned());for key in ["CH_DATA_DIR","HOME","XDG_CONFIG_HOME","XDG_DATA_HOME","XDG_STATE_HOME","XDG_CACHE_HOME","XDG_RUNTIME_DIR"] {let path=root.join(key);std::fs::create_dir_all(&path).unwrap();config.host.env.insert(key.into(),path.to_string_lossy().into_owned());}config}
pub(in crate::pinned) async fn fixture(mode:&str)->(tempfile::TempDir,Arc<App>) {
    let temp=tempfile::tempdir().unwrap();let plugin=temp.path().join("plugins/sticker_send_fixture");std::fs::create_dir_all(&plugin).unwrap();let script=Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/sticker_pack_plugin.py");std::fs::write(plugin.join("plugin.json"),json!({"id":"sticker_send_fixture","name":"Synthetic pack reader","version":"0.0.1","api_version":"1.3.0","entry":["python3","-B","-s",script,mode],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
    let app=Arc::new(App::open(config(temp.path()),None).await.unwrap());app.core.accounts().set_spec_defaults(SpecDefaults {ghost:true,..Default::default()});let mut bus=app.core.subscribe();app.core.accounts().add(NewAccount::new("sticker_send_fixture").id("owner")).await.unwrap();step(async{loop {if let ch_core::runtime::CoreChange::Ingested {applied,..}=bus.recv().await.unwrap()&&applied.account_id=="owner"&&applied.event=="status"{break;}}}).await;
    wait(||app.core.host().account("sticker_send_fixture","owner").is_some_and(|a|a.state==ch_protocol::events::AccountState::Connected)).await;
    app.core.ingest().with_ingest(|ing|->ch_db::Result<()> {let tx=ing.db().transaction()?;ch_db::insert_conversation(&tx,&ConversationRow {account_id:"owner".into(),chat_id:"chat".into(),kind:"group".into(),title:Some("Literal <destination>".into()),created_at:10,..Default::default()})?;tx.commit()?;Ok(())}).await.unwrap().unwrap();(temp,app)
}
pub(in crate::pinned) async fn call(app:&App,method:&str,params:Value)->Value{app.request(json!({"method":method,"params":params})).await}
async fn list(app:&App)->Value {call(app,"listInstalledStickerPacks",json!({"accountId":"owner"})).await}
fn target()->Value {json!({"thread":{"accountId":"owner","chatId":"chat","topicId":null},"replyTo":null})}
async fn detail(app:&App,view:&Value,send:bool)->Value {let mut params=json!({"accountId":"owner","packId":view["value"]["items"][0]["packId"],"packContext":view["value"]["packContext"]});
        if send{params["sendTarget"]=target();}call(app,"getStickerPackChoices",params).await}
pub(in crate::pinned) fn trace(app:&App)->Vec<Value> {std::fs::read_to_string(app.core.data_dir().join("trace.jsonl")).unwrap_or_default().lines().map(|s|serde_json::from_str(s).unwrap()).collect()}
pub(in crate::pinned) fn calls(app:&App,method:&str)->usize {trace(app).iter().filter(|r|r["method"]==method).count()}
pub(in crate::pinned) async fn control(app:&App,command:&str){let _:Value=app.core.host().call("sticker_send_fixture","messages.fetch_recent",&json!({"account_id":"owner","chat_id":command,"limit":1})).await.unwrap();}
#[test]
fn exact_pack_and_history_wire_shapes_preserve_required_nulls_and_reject_extra_authority() {
    assert!(serde_json::from_value::<crate::wire::Request>(json!({"method":"listInstalledStickerPacks","params":{"accountId":"owner"}})).is_ok());
    let p=json!({"accountId":"owner","packId":"p","packContext":"c"});assert!(serde_json::from_value::<crate::wire::Request>(json!({"method":"getStickerPackChoices","params":p})).is_ok());for extra in [json!({"sendTarget":null}),json!({"path":"/no"})]{let mut bad=p.clone();bad.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());assert!(serde_json::from_value::<crate::wire::Request>(json!({"method":"getStickerPackChoices","params":bad})).is_err());}
    assert!(serde_json::from_value::<crate::wire::Request>(json!({"method":"listStickerSendReceipts","params":{"accountId":"owner","limit":32,"cursor":null}})).is_ok());assert!(serde_json::from_value::<crate::wire::Request>(json!({"method":"listStickerSendReceipts","params":{"accountId":"owner","limit":32}})).is_err());
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn exact_safe_pack_shapes_preserve_u64_absence_and_actual_detail_installation_without_newp_authority() {
    for mode in ["good","huge-count","missing-count"] {let (_temp,app)=fixture(mode).await;let packs=list(&app).await;assert_eq!(packs["ok"],true,"{packs}");assert_eq!(packs["value"].as_object().unwrap().len(),4);let summary=&packs["value"]["items"][0];assert_eq!(summary.as_object().unwrap().len(),5);assert_eq!(summary["count"],match mode {"huge-count"=>json!("18446744073709551615"),"missing-count"=>Value::Null,_=>json!("1")});let choices=detail(&app,&packs,false).await;assert_eq!(choices["ok"],true,"{choices}");assert_eq!(choices["value"].as_object().unwrap().len(),7);assert_eq!(choices["value"]["pack"]["packId"],"issued.pack");assert_eq!(choices["value"]["pack"]["title"],"Detail <literal>");assert_eq!(choices["value"]["pack"]["installed"],if mode=="missing-count"{Value::Null}else{json!(false)});assert!(choices["value"]["actionContext"].is_null());assert!(choices["value"]["sendContext"].is_null());assert!(choices["value"]["previewContext"].is_string());assert_eq!(choices["value"]["items"][0].as_object().unwrap().len(),5);assert!(!choices.to_string().contains("reissued.pack"));assert_eq!(calls(&app,"stickers.recent"),0);assert_eq!(calls(&app,"stickers.favorites"),0);app.shutdown().await;}
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn malformed_suffix_and_links_fail_whole_vectors_before_any_document_proof() {
    for mode in ["pack-bad-suffix","pack-duplicate","document-bad-suffix","pack-bad-link","pack-bad-count"] {let (_temp,app)=fixture(mode).await;let packs=list(&app).await;let result=if mode.starts_with("pack-bad-suffix")||mode=="pack-duplicate" {packs}else{detail(&app,&packs,false).await};assert_eq!(result["ok"],false,"{mode}:{result}");assert_eq!(calls(&app,"stickers.thumb"),0);assert_eq!(calls(&app,"stickers.send"),0);app.shutdown().await;}
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn genuine_pack_document_can_preview_and_send_without_recent_favorite_reads_or_fake_membership() {
    let (_temp,app)=fixture("good").await;let packs=list(&app).await;let choices=detail(&app,&packs,true).await;assert_eq!(choices["ok"],true,"{choices}");assert!(choices["value"]["sendContext"].is_string());
    let cache=app.core.host().config().cache_dir("owner");std::fs::create_dir_all(&cache).unwrap();std::fs::write(cache.join("thumbnail.png"),include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"),"/../../app/src-tauri/icons/icon.png"))).unwrap();#[cfg(unix)] {use std::os::unix::fs::PermissionsExt;std::fs::set_permissions(cache.join("thumbnail.png"),std::fs::Permissions::from_mode(0o600)).unwrap();}
    let preview=call(&app,"openStickerThumbnail",json!({"accountId":"owner","stickerId":"pack.document","previewContext":choices["value"]["previewContext"]})).await;assert_eq!(preview["ok"],true,"{preview}");let session=preview["value"]["sessionId"].as_str().unwrap();assert_eq!(app.cached_media_response(CachedMediaRequest {session_id:session.into(),range:None,head:false}).await.status,200);call(&app,"closeCachedMedia",json!({"sessionId":session})).await;
    let no_favorite=call(&app,"setStickerFavorite",json!({"accountId":"owner","stickerId":"pack.document","actionContext":choices["value"]["previewContext"],"favorite":true})).await;assert_eq!(no_favorite["ok"],false);assert_eq!(calls(&app,"stickers.set_favorite"),0);
    let intent=json!({"thread":target()["thread"],"replyTo":null,"stickerId":"pack.document","sendContext":choices["value"]["sendContext"],"requestKey":"from-pack"});assert_eq!(call(&app,"enqueueSticker",intent.clone()).await["value"]["status"],"queued");let final_value=step(async{loop{let v=call(&app,"getStickerAdmission",intent.clone()).await;
        if v["value"]["status"]=="sent"{break v;}tokio::task::yield_now().await;}}).await;assert_eq!(final_value["value"]["messageId"],"42");assert_eq!(calls(&app,"stickers.recent"),0);assert_eq!(calls(&app,"stickers.favorites"),0);assert_eq!(calls(&app,"stickers.send"),1);app.shutdown().await;
}
#[derive(Default)]struct Gate {entered:AtomicUsize,open:Mutex<bool>,wake:Condvar}impl Gate {fn hold(&self){self.entered.fetch_add(1,Ordering::SeqCst);let mut opened=self.open.lock().unwrap();while !*opened{opened=self.wake.wait(opened).unwrap();}}fn release(&self){*self.open.lock().unwrap()=true;self.wake.notify_all();}}
struct Release(Arc<Gate>);impl Drop for Release {fn drop(&mut self){self.0.release();}}
fn checkpoint(app:&App,phase:&'static str)->Release{let gate=Arc::new(Gate::default());let held=gate.clone();*app.pinned.checkpoint.lock().unwrap()=Some(Arc::new(move|at|if at==phase{held.hold();}));Release(gate)}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn held_pack_read_rechecks_original_owner_self_target_and_actual_shared_four_slots() {
    let (_temp,app)=fixture("good").await;let packs=list(&app).await;control(&app,"hold").await;let mut requests=Vec::new();for _ in 0..4{let a=app.clone();let p=packs.clone();requests.push(tokio::spawn(async move{detail(&a,&p,true).await}));}wait(||calls(&app,"stickers.pack")==4).await;assert_eq!(detail(&app,&packs,true).await["error"]["code"],"conflict");control(&app,"self-change").await;wait(||app.core.host().account("sticker_send_fixture","owner").and_then(|a|a.me).is_some_and(|m|m.id=="other")).await;control(&app,"release").await;for request in requests{assert_eq!(request.await.unwrap()["ok"],false);}assert_eq!(calls(&app,"stickers.send"),0);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn reusable_pack_context_capacity_and_expiry_do_not_evict_or_extend_original_proofs() {
    let (_temp,app)=fixture("good").await;let first=list(&app).await;let token=first["value"]["packContext"].as_str().unwrap();let expiry=app.pinned.sticker_packs.lock().unwrap().0.get(token).unwrap().expires;for _ in 1..128{assert!(list(&app).await["value"]["packContext"].is_string());}let full=list(&app).await;assert!(full["value"]["packContext"].is_null());assert_eq!(app.pinned.sticker_packs.lock().unwrap().0.get(token).unwrap().expires,expiry);assert_eq!(detail(&app,&first,false).await["ok"],true);app.pinned.sticker_packs.lock().unwrap().0.get_mut(token).unwrap().expires=Instant::now()-Duration::from_secs(1);assert_eq!(detail(&app,&first,false).await["ok"],false);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_reply_boundary_owner_or_target_replacement_refuses_late_document_proof_adoption() {
    for changed in ["owner","target"] {let (_temp,app)=fixture("good").await;let packs=list(&app).await;let owner=app.core.accounts().storage_observation_for("owner").await.unwrap();let gate=checkpoint(&app,"sticker_pack_reply");let cloned=app.clone();let captured=packs.clone();let caller=tokio::spawn(async move{detail(&cloned,&captured,true).await});wait(||gate.0.entered.load(Ordering::SeqCst)>0).await;
        if changed=="owner"{owner.revocation().cancel();}else{app.core.ingest().with_ingest(|ing|ing.db().conn().execute("UPDATE conversation SET created_at=created_at+1 WHERE chat_id='chat'",[])).await.unwrap().unwrap();}
        gate.0.release();let result=caller.await.unwrap();assert_eq!(result["ok"],false,"{result}");assert_ne!(result["error"]["outcomeUnknown"],true);assert_eq!(calls(&app,"stickers.send"),0);assert_eq!(calls(&app,"stickers.thumb"),0);*app.pinned.checkpoint.lock().unwrap()=None;app.shutdown().await;
    }
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn unknown_original_self_keeps_observed_packs_but_never_issues_pack_context() {
    let (_temp,app)=fixture("unknown-self").await;let packs=list(&app).await;assert_eq!(packs["ok"],true,"{packs}");assert_eq!(packs["value"]["items"].as_array().unwrap().len(),1);assert!(packs["value"]["packContext"].is_null());assert_eq!(calls(&app,"stickers.pack"),0);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn pack_read_cannot_create_a_new_live_scope_during_an_actual_pending_favorite_mutation() {
    let (_temp,app)=fixture("good").await;let recent=call(&app,"listStickerChoices",json!({"accountId":"owner","source":"recent"})).await;assert!(recent["value"]["actionContext"].is_string());control(&app,"hold").await;let cloned=app.clone();let token=recent["value"]["actionContext"].clone();let pending=tokio::spawn(async move{call(&cloned,"setStickerFavorite",json!({"accountId":"owner","stickerId":"issued.static","actionContext":token,"favorite":true})).await});wait(||calls(&app,"stickers.set_favorite")==1).await;
    let result=list(&app).await;assert_eq!(result["error"]["code"],"conflict");assert_eq!(calls(&app,"stickers.packs"),0);control(&app,"release").await;assert_eq!(pending.await.unwrap()["ok"],true);assert_eq!(list(&app).await["ok"],true);app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn literal_pack_title_bound_is_exactly4096_utf8_bytes_in_both_projections() {
    for mode in ["title-limit","title-wide-list","title-wide-detail"] {let (_temp,app)=fixture(mode).await;let packs=list(&app).await;
        if mode=="title-wide-list" {assert_eq!(packs["ok"],false,"{packs}");assert_eq!(calls(&app,"stickers.pack"),0);}
        else {assert_eq!(packs["ok"],true,"{packs}");let choices=detail(&app,&packs,false).await;
            if mode=="title-wide-detail" {assert_eq!(choices["ok"],false,"{choices}");}
            else {assert_eq!(packs["value"]["items"][0]["title"].as_str().unwrap().len(),4096);assert_eq!(choices["ok"],true,"{choices}");assert_eq!(choices["value"]["pack"]["title"].as_str().unwrap().len(),4096);}
        }
        assert_eq!(calls(&app,"stickers.send"),0);assert_eq!(calls(&app,"stickers.thumb"),0);app.shutdown().await;
    }
}
