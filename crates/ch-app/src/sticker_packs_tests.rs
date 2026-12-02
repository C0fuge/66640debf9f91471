//! Actual NDJSON pack reads and genuine returned-document purpose proofs, isolated only.
use super::*;
use crate::{App,CachedMediaRequest};
use ch_core::{host::MemorySecretStore,runtime::{CoreConfig,DataDirectoryLock,NewAccount,SpecDefaults}};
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
    for mode in ["good","huge-count","missing-count"] {let (_temp,app)=fixture(mode).await;let packs=list(&app).await;assert_eq!(packs["ok"],true,"{packs}");assert_eq!(packs["value"].as_object().unwrap().len(),4);let summary=&packs["value"]["items"][0];assert_eq!(summary.as_object().unwrap().len(),5);assert_eq!(summary["count"],match mode {"huge-count"=>json!("18446744073709551615"),"missing-count"=>Value::Null,_=>json!("1")});let choices=detail(&app,&packs,false).await;assert_eq!(choices["ok"],true,"{choices}");assert_eq!(choices["value"].as_object().unwrap().len(),9);assert_eq!(choices["value"]["pack"]["packId"],"issued.pack");assert_eq!(choices["value"]["pack"]["title"],"Detail <literal>");assert_eq!(choices["value"]["pack"]["installed"],if mode=="missing-count"{Value::Null}else{json!(false)});assert!(choices["value"]["actionContext"].is_null());assert!(choices["value"]["sendContext"].is_null());assert!(choices["value"]["previewContext"].is_string());assert_eq!(choices["value"]["items"][0].as_object().unwrap().len(),5);assert!(!choices.to_string().contains("reissued.pack"));assert_eq!(calls(&app,"stickers.recent"),0);assert_eq!(calls(&app,"stickers.favorites"),0);app.shutdown().await;}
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

async fn choices(app:&App,source:&str)->Value {call(app,"listStickerChoices",json!({"accountId":"owner","source":source})).await}
async fn associated(app:&App,view:&Value,sticker:&str)->Value {call(app,"getStickerChoicePack",json!({"accountId":"owner","stickerId":sticker,"choicePackContext":view["value"]["choicePackContext"]})).await}
async fn manage(app:&App,view:&Value,installed:bool)->Value {call(app,"setStickerPackInstalled",json!({"accountId":"owner","packId":view["value"]["pack"]["packId"],"managementContext":view["value"]["managementContext"],"installed":installed})).await}
fn unknown(value:&Value){assert_eq!(value["ok"],false,"{value}");assert_eq!(value["error"]["outcomeUnknown"],true,"{value}");assert!(value.get("value").is_none());}
#[test]
fn management_wire_requires_explicit_boolean_and_independent_nonnull_contexts() {
    let original=json!({"accountId":"owner","packId":"p","managementContext":"c","installed":false});assert!(serde_json::from_value::<crate::wire::Request>(json!({"method":"setStickerPackInstalled","params":original})).is_ok());
    for field in ["accountId","packId","managementContext","installed"] {for missing in [false,true]{let mut params=original.clone();if missing{params.as_object_mut().unwrap().remove(field);}else{params[field]=Value::Null;}assert!(serde_json::from_value::<crate::wire::Request>(json!({"method":"setStickerPackInstalled","params":params})).is_err());}}
    let original=json!({"accountId":"owner","stickerId":"d","choicePackContext":"c"});assert!(serde_json::from_value::<crate::wire::Request>(json!({"method":"getStickerChoicePack","params":original})).is_ok());
    for extra in [json!({"sendTarget":null}),json!({"packId":"70"}),json!({"previewContext":"c"})]{let mut params=original.clone();params.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());assert!(serde_json::from_value::<crate::wire::Request>(json!({"method":"getStickerChoicePack","params":params})).is_err());}
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn genuine_recent_and_favorite_associations_use_original_p_and_none_is_not_an_empty_pack() {
    for source in ["recent","favorites"] {for mode in ["good","choice-none"] {let (_root,app)=fixture(mode).await;let view=choices(&app,source).await;assert_eq!(view["ok"],true,"{view}");assert_eq!(view["value"].as_object().unwrap().len(),9);assert_eq!(view["value"]["items"][0].as_object().unwrap().len(),5);let found=associated(&app,&view,"issued.static").await;assert_eq!(found["ok"],true,"{found}");
        if mode=="choice-none"{assert!(found["value"].is_null());assert_eq!(calls(&app,"stickers.pack"),0);}else{assert_eq!(found["value"].as_object().unwrap().len(),9);assert_eq!(found["value"]["pack"]["packId"],"issued.pack");assert!(found["value"]["managementContext"].is_string());assert!(found["value"]["actionContext"].is_null());let sent=trace(&app);let params=&sent.iter().find(|row|row["method"]=="stickers.pack").unwrap()["params"];assert_eq!(params["pack_id"],"issued.pack");assert_eq!(calls(&app,"stickers.packs"),0);}
        let before=calls(&app,"stickers.pack");assert_eq!(associated(&app,&view,"foreign").await["ok"],false);let mut wrong=view.clone();wrong["value"]["choicePackContext"]=view["value"]["previewContext"].clone();assert_eq!(associated(&app,&wrong,"issued.static").await["ok"],false);assert_eq!(calls(&app,"stickers.pack"),before);app.shutdown().await;
    }}
    let (_root,app)=fixture("choice-bad-suffix").await;assert_eq!(choices(&app,"recent").await["ok"],false);assert!(app.pinned.sticker_packs.lock().unwrap().1.is_empty());assert_eq!(calls(&app,"stickers.pack"),0);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn management_confirms_only_target_state_and_revokes_all_old_public_proofs_without_optimistic_changes() {
    for mode in ["good","manage-extension"] {let (_root,app)=fixture(mode).await;
        for desired in [false,true,false] {let recent=choices(&app,"recent").await;let packs=list(&app).await;let view=detail(&app,&packs,false).await;let observed=view["value"]["pack"]["installed"].clone();assert!(view["value"]["managementContext"].is_string());let result=manage(&app,&view,desired).await;assert_eq!(result,json!({"ok":true,"value":null}));assert_eq!(view["value"]["pack"]["installed"],observed);assert_eq!(manage(&app,&view,desired).await["ok"],false);assert_eq!(detail(&app,&packs,false).await["ok"],false);assert_eq!(associated(&app,&recent,"issued.static").await["ok"],false);
            let fresh=list(&app).await;let fresh=detail(&app,&fresh,false).await;assert_eq!(fresh["value"]["pack"]["installed"],desired);let params=trace(&app).into_iter().rev().find(|row|row["method"]=="stickers.install").unwrap();assert_eq!(params["params"],json!({"account_id":"owner","pack_id":"issued.pack","installed":desired}));
        }
        assert_eq!(calls(&app,"stickers.install"),3);assert_eq!(calls(&app,"stickers.send"),0);assert_eq!(calls(&app,"stickers.thumb"),0);let rows=app.core.ingest().with_ingest(|ing|ing.db().conn().query_row("SELECT (SELECT count(*) FROM message)+(SELECT count(*) FROM outbox)",[],|r|r.get::<_,i64>(0))).await.unwrap().unwrap();assert_eq!(rows,0);app.shutdown().await;
    }
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn unknown_installed_self_or_capability_never_invents_management_permission() {
    for mode in ["missing-count","no-manage","unknown-self"] {let (_root,app)=fixture(mode).await;let recent=choices(&app,"recent").await;
        if mode=="unknown-self"{assert!(recent["value"]["choicePackContext"].is_null());}else{let packs=list(&app).await;let view=detail(&app,&packs,false).await;assert_eq!(view["ok"],true,"{view}");assert!(view["value"]["managementContext"].is_null());let mut forged=view.clone();forged["value"]["managementContext"]=view["value"]["previewContext"].clone();assert_eq!(manage(&app,&forged,true).await["ok"],false);}
        assert_eq!(calls(&app,"stickers.install"),0);app.shutdown().await;
    }
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn malformed_empty_after_possible_write_is_unknown_and_definite_refusal_does_not_restore_proof() {
    for mode in ["manage-false","manage-null","manage-list","manage-denied"] {let (_root,app)=fixture(mode).await;let packs=list(&app).await;let view=detail(&app,&packs,false).await;let result=manage(&app,&view,true).await;
        if mode=="manage-denied"{assert_eq!(result["ok"],false);assert_ne!(result["error"]["outcomeUnknown"],true);}else{unknown(&result);}assert_eq!(manage(&app,&view,true).await["ok"],false);assert_eq!(calls(&app,"stickers.install"),1);app.shutdown().await;
    }
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn independent_context_capacity_and_source_expiry_are_bounded_without_live_eviction_or_renewal() {
    let (_root,app)=fixture("good").await;let first=choices(&app,"recent").await;let token=first["value"]["choicePackContext"].as_str().unwrap();let expiry=app.pinned.sticker_packs.lock().unwrap().1.get(token).unwrap().expires;
    for _ in 1..128{assert!(choices(&app,"recent").await["value"]["choicePackContext"].is_string());}assert!(choices(&app,"recent").await["value"]["choicePackContext"].is_null());assert_eq!(app.pinned.sticker_packs.lock().unwrap().1.get(token).unwrap().expires,expiry);
    let detail=associated(&app,&first,"issued.static").await;let management=detail["value"]["managementContext"].as_str().unwrap();assert_eq!(app.pinned.sticker_packs.lock().unwrap().2.get(management).unwrap().proof.expires,expiry);
    for _ in 1..128{assert!(associated(&app,&first,"issued.static").await["value"]["managementContext"].is_string());}assert!(associated(&app,&first,"issued.static").await["value"]["managementContext"].is_null());assert_eq!(app.pinned.sticker_packs.lock().unwrap().2.get(management).unwrap().proof.expires,expiry);
    app.pinned.sticker_packs.lock().unwrap().2.get_mut(management).unwrap().proof.expires=Instant::now()-Duration::from_secs(1);assert_eq!(manage(&app,&detail,true).await["ok"],false);app.pinned.sticker_packs.lock().unwrap().1.get_mut(token).unwrap().expires=Instant::now()-Duration::from_secs(1);assert_eq!(associated(&app,&first,"issued.static").await["ok"],false);assert_eq!(calls(&app,"stickers.install"),0);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_four_pack_readers_refuse_management_without_consuming_its_proof_even_after_callers_are_lost() {
    let (_root,app)=fixture("good").await;let packs=list(&app).await;let view=detail(&app,&packs,false).await;control(&app,"hold").await;let mut readers=Vec::new();for _ in 0..4{let a=app.clone();let p=packs.clone();readers.push(tokio::spawn(async move{detail(&a,&p,false).await}));}wait(||calls(&app,"stickers.pack")==5).await;for reader in readers{reader.abort();let _=reader.await;}assert_eq!(app.pinned.slots.available_permits(),0);assert_eq!(manage(&app,&view,true).await["error"]["code"],"conflict");assert_eq!(calls(&app,"stickers.install"),0);control(&app,"release").await;wait(||app.pinned.slots.available_permits()==4).await;assert_eq!(manage(&app,&view,true).await["ok"],true);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_management_excludes_favorite_send_and_new_reads_before_any_native_effect() {
    let (_root,app)=fixture("good").await;let recent=call(&app,"listStickerChoices",json!({"accountId":"owner","source":"recent","sendTarget":target()})).await;let packs=list(&app).await;let view=detail(&app,&packs,false).await;control(&app,"hold").await;let a=app.clone();let v=view.clone();let writer=tokio::spawn(async move{manage(&a,&v,true).await});wait(||calls(&app,"stickers.install")==1).await;
    let favorite=call(&app,"setStickerFavorite",json!({"accountId":"owner","stickerId":"issued.static","actionContext":recent["value"]["actionContext"],"favorite":true})).await;assert_eq!(favorite["error"]["code"],"conflict");
    let intent=json!({"thread":target()["thread"],"replyTo":null,"stickerId":"issued.static","sendContext":recent["value"]["sendContext"],"requestKey":"blocked-by-manage"});assert_eq!(call(&app,"enqueueSticker",intent).await["error"]["code"],"conflict");assert_eq!(list(&app).await["error"]["code"],"conflict");assert_eq!(choices(&app,"recent").await["error"]["code"],"conflict");assert_eq!(calls(&app,"stickers.set_favorite"),0);assert_eq!(calls(&app,"stickers.send"),0);control(&app,"release").await;assert_eq!(writer.await.unwrap()["ok"],true);assert_eq!(list(&app).await["ok"],true);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_send_excludes_management_and_favorite_then_retained_management_proof_can_genuinely_succeed() {
    let (_root,app)=fixture("good").await;let recent=choices(&app,"recent").await;let packs=list(&app).await;let view=detail(&app,&packs,true).await;control(&app,"hold").await;let intent=json!({"thread":target()["thread"],"replyTo":null,"stickerId":"pack.document","sendContext":view["value"]["sendContext"],"requestKey":"hold-send"});assert_eq!(call(&app,"enqueueSticker",intent.clone()).await["value"]["status"],"queued");wait(||calls(&app,"stickers.send")==1).await;assert_eq!(manage(&app,&view,true).await["error"]["code"],"conflict");assert_eq!(call(&app,"setStickerFavorite",json!({"accountId":"owner","stickerId":"issued.static","actionContext":recent["value"]["actionContext"],"favorite":true})).await["error"]["code"],"conflict");assert_eq!(calls(&app,"stickers.install"),0);assert_eq!(calls(&app,"stickers.set_favorite"),0);control(&app,"release").await;
    step(async{loop{let receipt=call(&app,"getStickerAdmission",intent.clone()).await;if receipt["value"]["status"]=="sent"{break;}tokio::task::yield_now().await;}}).await;wait(||!app.pinned.sticker_sends.lock().unwrap().writing("owner")).await;assert_eq!(manage(&app,&view,true).await["ok"],true);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn held_management_original_owner_self_and_run_loss_are_unknown_without_cache_effects() {
    for change in ["owner","self","run"]{let (_root,app)=fixture("good").await;let packs=list(&app).await;let view=detail(&app,&packs,false).await;let owner=app.core.accounts().storage_observation_for("owner").await.unwrap();control(&app,"hold").await;let a=app.clone();let v=view.clone();let writer=tokio::spawn(async move{manage(&a,&v,true).await});wait(||calls(&app,"stickers.install")==1).await;
        match change{"owner"=>owner.revocation().cancel(),"self"=>{control(&app,"self-change").await;wait(||app.core.host().account("sticker_send_fixture","owner").and_then(|a|a.me).is_some_and(|me|me.id=="other")).await;},_=>restart_original_run(&app).await}
        control(&app,"release").await;unknown(&writer.await.unwrap());assert_eq!(calls(&app,"stickers.install"),1);assert!(!app.pinned.sticker_favorites.lock().unwrap().writing("owner"));app.shutdown().await;
    }
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_held_choice_read_and_management_cannot_adopt_after_original_fixed_ttl() {
    for write in [false,true]{let (_root,app)=fixture("good").await;let recent=choices(&app,"recent").await;let view=associated(&app,&recent,"issued.static").await;let expiry=Instant::now()+Duration::from_secs(2);
        {let mut contexts=app.pinned.sticker_packs.lock().unwrap();if write{contexts.2.get_mut(view["value"]["managementContext"].as_str().unwrap()).unwrap().proof.expires=expiry;}else{contexts.1.get_mut(recent["value"]["choicePackContext"].as_str().unwrap()).unwrap().expires=expiry;}}
        control(&app,"hold").await;let a=app.clone();let r=recent.clone();let v=view.clone();let caller=tokio::spawn(async move{if write{manage(&a,&v,true).await}else{associated(&a,&r,"issued.static").await}});wait(||calls(&app,if write{"stickers.install"}else{"stickers.pack"})==if write{1}else{2}).await;tokio::time::sleep_until(tokio::time::Instant::from_std(expiry)).await;assert!(!caller.is_finished());assert_eq!(app.pinned.slots.available_permits(),3);control(&app,"release").await;let result=caller.await.unwrap();if write{unknown(&result);}else{assert_eq!(result["ok"],false);assert_ne!(result["error"]["outcomeUnknown"],true);}wait(||app.pinned.slots.available_permits()==4).await;app.shutdown().await;
    }
}

fn management_checkpoint(app:&App,phase:&'static str,nth:usize)->Release{let gate=Arc::new(Gate::default());let held=gate.clone();let seen=AtomicUsize::new(0);*app.pinned.checkpoint.lock().unwrap()=Some(Arc::new(move|at|if at==phase&&seen.fetch_add(1,Ordering::SeqCst)+1==nth{held.hold();}));Release(gate)}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn management_final_real_bound_callback_keeps_slot_and_account_delete_drain_after_lost_caller() {
    let (_root,app)=fixture("good").await;let packs=list(&app).await;let view=detail(&app,&packs,false).await;let original=app.core.accounts().storage_observation_for("owner").await.unwrap();let gate=management_checkpoint(&app,"sticker_favorite_check",2);let a=app.clone();let caller=tokio::spawn(async move{manage(&a,&view,true).await});wait(||gate.0.entered.load(Ordering::SeqCst)==1).await;assert_eq!(calls(&app,"stickers.install"),1);caller.abort();let _=caller.await;
    let core=app.core.clone();let removing=tokio::spawn(async move{core.accounts().remove("owner").await});step(original.revocation().cancelled()).await;assert!(!removing.is_finished());assert_eq!(app.pinned.slots.available_permits(),3);gate.0.release();step(removing).await.unwrap().unwrap();wait(||app.pinned.slots.available_permits()==4).await;assert!(!app.pinned.sticker_favorites.lock().unwrap().writing("owner"));*app.pinned.checkpoint.lock().unwrap()=None;app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn management_post_callback_self_and_actual_storage_loss_refuse_adoption_as_unknown() {
    for change in ["post-callback-self","storage"]{let (_root,app)=fixture("good").await;let packs=list(&app).await;let view=detail(&app,&packs,false).await;let gate=management_checkpoint(&app,if change=="storage"{"sticker_favorite_reply"}else{"sticker_favorite_checked"},if change=="storage"{1}else{2});let a=app.clone();let caller=tokio::spawn(async move{manage(&a,&view,true).await});wait(||gate.0.entered.load(Ordering::SeqCst)==1).await;
        if change=="storage"{app.core.ingest().with_ingest(|ing|ing.db().conn().execute("ALTER TABLE account RENAME TO unavailable_account",[])).await.unwrap().unwrap();}else{control(&app,"self-change").await;wait(||app.core.host().account("sticker_send_fixture","owner").and_then(|a|a.me).is_some_and(|me|me.id=="other")).await;}
        gate.0.release();unknown(&caller.await.unwrap());*app.pinned.checkpoint.lock().unwrap()=None;
        if change=="storage"{app.core.ingest().with_ingest(|ing|ing.db().conn().execute("ALTER TABLE unavailable_account RENAME TO account",[])).await.unwrap().unwrap();}assert!(!app.pinned.sticker_favorites.lock().unwrap().writing("owner"));app.shutdown().await;
    }
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn management_lost_native_caller_and_shutdown_waiter_retain_actual_lane_and_directory() {
    let (root, app) = fixture("good").await;
    let packs = list(&app).await;
    let view = detail(&app, &packs, false).await;
    control(&app, "hold").await;
    let a = app.clone();
    let caller = tokio::spawn(async move { manage(&a, &view, true).await });
    wait(|| calls(&app, "stickers.install") == 1).await;
    caller.abort();
    let _ = caller.await;
    let a = app.clone();
    let closing = tokio::spawn(async move { a.shutdown().await });
    wait(|| trace(&app).iter().any(|row| row.get("cancel").is_some())).await;
    assert!(!closing.is_finished());
    closing.abort();
    let _ = closing.await;
    assert_eq!(app.pinned.slots.available_permits(), 3);
    assert!(app.pinned.sticker_favorites.lock().unwrap().writing("owner"));
    assert!(App::open(config(root.path()), None).await.is_err());
    control(&app, "release").await;
    step(app.shutdown()).await;
    assert_eq!(app.pinned.slots.available_permits(), 4);
    assert!(!app.pinned.sticker_favorites.lock().unwrap().writing("owner"));
    drop(app);
    // Drained work/returned permits do not certify final owner destruction.
    // Observe the actual kernel lock becoming acquirable before reopening;
    // a retained owner still fails within the fixture's original deadline.
    let released = step(async {
        loop {
            if let Ok(lock) = DataDirectoryLock::acquire(root.path()) {
                break lock;
            }
            tokio::task::yield_now().await;
        }
    }).await;
    drop(released);
    let reopened = App::open(config(root.path()), None).await.unwrap();
    reopened.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_favorite_write_uses_same_management_lane_and_global_invalidation_requires_a_new_detail() {
    let (_root,app)=fixture("good").await;let recent=choices(&app,"recent").await;let packs=list(&app).await;let view=detail(&app,&packs,false).await;let context=view["value"]["managementContext"].as_str().unwrap();control(&app,"hold").await;let a=app.clone();let old=recent.clone();let writer=tokio::spawn(async move{call(&a,"setStickerFavorite",json!({"accountId":"owner","stickerId":"issued.static","actionContext":old["value"]["actionContext"],"favorite":true})).await});wait(||calls(&app,"stickers.set_favorite")==1).await;assert_eq!(manage(&app,&view,true).await["error"]["code"],"conflict");assert!(app.pinned.sticker_packs.lock().unwrap().2.contains_key(context));assert_eq!(calls(&app,"stickers.install"),0);control(&app,"release").await;assert_eq!(writer.await.unwrap()["ok"],true);assert_eq!(manage(&app,&view,true).await["ok"],false);let packs=list(&app).await;let fresh=detail(&app,&packs,false).await;assert_eq!(manage(&app,&fresh,true).await["ok"],true);app.shutdown().await;
}

async fn search(app:&App,query:&str)->Value {call(app,"searchStickerPacks",json!({"accountId":"owner","query":query})).await}
#[test]
fn search_wire_has_exact_required_literal_query_without_extra_pagination_or_paths() {
    assert!(serde_json::from_value::<crate::wire::Request>(json!({"method":"searchStickerPacks","params":{"accountId":"owner","query":" literal "}})).is_ok());
    for params in [json!({"accountId":"owner"}),json!({"accountId":"owner","query":null}),json!({"accountId":"owner","query":7}),json!({"accountId":"owner","query":"q","cursor":null}),json!({"accountId":"owner","query":"q","path":"private"})]{assert!(serde_json::from_value::<crate::wire::Request>(json!({"method":"searchStickerPacks","params":params})).is_err());}
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn search_exact_five_fields_preserves_literal_query_and_false_installed_without_installed_membership() {
    let (_root,app)=fixture("good").await;for query in [" literal <query> \n", " ", "я"]{let view=search(&app,query).await;assert_eq!(view["ok"],true,"{view}");assert_eq!(view["value"].as_object().unwrap().len(),5);assert_eq!(view["value"]["query"],query);assert_eq!(view["value"]["coverage"],"prefix");assert_eq!(view["value"]["items"][0].as_object().unwrap().len(),5);assert_eq!(view["value"]["items"][0]["installed"],false);assert!(view["value"]["packContext"].is_string());assert!(view["value"].get("nextCursor").is_none());let record=trace(&app).into_iter().rev().find(|r|r["method"]=="stickers.search").unwrap();assert_eq!(record["params"],json!({"account_id":"owner","query":query,"limit":200}));}
    assert_eq!(calls(&app,"stickers.packs"),0);assert_eq!(calls(&app,"stickers.recent"),0);assert_eq!(calls(&app,"stickers.pack"),0);assert_eq!(calls(&app,"stickers.thumb"),0);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn literal_query_utf8_boundary_and_capability_checks_happen_before_native_dispatch() {
    let (_root,app)=fixture("good").await;let max="я".repeat(4096);assert_eq!(search(&app,&max).await["value"]["query"],max);let count=calls(&app,"stickers.search");for query in [String::new(),format!("{max}x")]{assert_eq!(search(&app,&query).await["error"]["code"],"invalid_request");}assert_eq!(calls(&app,"stickers.search"),count);app.shutdown().await;
    let (_root,app)=fixture("no-search").await;assert_eq!(search(&app,"q").await["error"]["code"],"unsupported");assert_eq!(calls(&app,"stickers.search"),0);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn search_validates_whole_hidden_suffix_and_final_envelope_before_issuing_contexts() {
    for mode in ["search-prefix","search-bad-suffix","search-duplicate","search-wide","search-empty","search-null"]{let (_root,app)=fixture(mode).await;let view=search(&app,"q").await;
        if mode=="search-prefix"{assert_eq!(view["ok"],true,"{view}");assert_eq!(view["value"]["items"].as_array().unwrap().len(),200);assert_eq!(view["value"]["coverage"],"prefix");assert!(view["value"].get("total").is_none());}else if mode=="search-empty"{assert_eq!(view["ok"],true);assert_eq!(view["value"]["items"],json!([]));assert!(view["value"]["packContext"].is_null());}else{assert_eq!(view["ok"],false,"{mode}:{view}");assert!(app.pinned.sticker_packs.lock().unwrap().0.is_empty());}
        assert_eq!(calls(&app,"stickers.pack"),0);assert_eq!(calls(&app,"stickers.thumb"),0);assert_eq!(calls(&app,"stickers.send"),0);app.shutdown().await;
    }
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn search_only_capability_or_unknown_original_self_keeps_metadata_readonly_without_a_healed_context() {
    for mode in ["search-only","unknown-self"]{let (_root,app)=fixture(mode).await;let view=search(&app,"q").await;assert_eq!(view["ok"],true,"{view}");assert!(view["value"]["packContext"].is_null());assert_eq!(view["value"]["items"][0]["installed"],false);assert_eq!(calls(&app,"stickers.pack"),0);app.shutdown().await;}
    let (_root,app)=fixture("unknown-self").await;control(&app,"hold").await;let a=app.clone();let old=tokio::spawn(async move{search(&a,"q").await});wait(||calls(&app,"stickers.search")==1).await;control(&app,"known-self").await;wait(||app.core.host().account("sticker_send_fixture","owner").and_then(|a|a.me).is_some_and(|me|me.id=="self")).await;control(&app,"release").await;assert_eq!(old.await.unwrap()["ok"],false);assert!(app.pinned.sticker_packs.lock().unwrap().0.is_empty());assert!(search(&app,"q").await["value"]["packContext"].is_string());app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn installed_and_search_share_one_capacity_without_extending_search_ttl_on_detail() {
    let (_root,app)=fixture("good").await;let original=search(&app," original literal ").await;let token=original["value"]["packContext"].as_str().unwrap();let expiry={let contexts=app.pinned.sticker_packs.lock().unwrap();let context=contexts.0.get(token).unwrap();assert!(matches!(&context.source,PackSource::Search(query) if query==" original literal "));context.expires};
    for n in 1..128{let view=if n%2==0{search(&app,"other").await}else{list(&app).await};assert!(view["value"]["packContext"].is_string());}assert_eq!(app.pinned.sticker_packs.lock().unwrap().0.len(),128);assert!(search(&app,"overflow").await["value"]["packContext"].is_null());assert!(list(&app).await["value"]["packContext"].is_null());let found=detail(&app,&original,true).await;assert_eq!(found["ok"],true,"{found}");assert_eq!(found["value"].as_object().unwrap().len(),9);assert_eq!(found["value"]["pack"]["packId"],"issued.search");assert!(found["value"]["sendContext"].is_string());assert!(found["value"]["actionContext"].is_null());let management=found["value"]["managementContext"].as_str().unwrap();assert_eq!(app.pinned.sticker_packs.lock().unwrap().2.get(management).unwrap().proof.expires,expiry);assert_eq!(app.pinned.sticker_packs.lock().unwrap().0.get(token).unwrap().expires,expiry);app.pinned.sticker_packs.lock().unwrap().0.get_mut(token).unwrap().expires=Instant::now()-Duration::from_secs(1);assert_eq!(detail(&app,&original,false).await["ok"],false);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_four_held_search_queries_retain_original_a_b_a_results_and_slots_after_lost_callers() {
    let (_root,app)=fixture("good").await;control(&app,"hold").await;let mut pending=Vec::new();for query in ["A","B","A","literal"]{let a=app.clone();pending.push(tokio::spawn(async move{search(&a,query).await}));}wait(||calls(&app,"stickers.search")==4).await;assert_eq!(search(&app,"fifth").await["error"]["code"],"conflict");let lost=pending.pop().unwrap();lost.abort();let _=lost.await;assert_eq!(app.pinned.slots.available_permits(),0);control(&app,"release").await;
    for (request,query) in pending.into_iter().zip(["A","B","A"]){let view=request.await.unwrap();assert_eq!(view["ok"],true,"{view}");assert_eq!(view["value"]["query"],query);assert_eq!(view["value"]["items"][0]["packId"],format!("issued.search.{query}"));let token=view["value"]["packContext"].as_str().unwrap();assert!(matches!(&app.pinned.sticker_packs.lock().unwrap().0.get(token).unwrap().source,PackSource::Search(value) if value==query));}
    wait(||app.pinned.slots.available_permits()==4).await;app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn admitted_favorite_revokes_held_search_and_explicit_fresh_search_is_the_only_new_authority() {
    let (_root,app)=fixture("good").await;let recent=choices(&app,"recent").await;control(&app,"hold").await;let a=app.clone();let old=tokio::spawn(async move{search(&a,"original").await});wait(||calls(&app,"stickers.search")==1).await;let a=app.clone();let writer=tokio::spawn(async move{call(&a,"setStickerFavorite",json!({"accountId":"owner","stickerId":"issued.static","actionContext":recent["value"]["actionContext"],"favorite":true})).await});wait(||calls(&app,"stickers.set_favorite")==1).await;assert_eq!(search(&app,"q").await["error"]["code"],"conflict");assert_eq!(calls(&app,"stickers.search"),1);control(&app,"release").await;assert_eq!(old.await.unwrap()["ok"],false);assert_eq!(writer.await.unwrap()["ok"],true);assert!(app.pinned.sticker_packs.lock().unwrap().0.is_empty());assert!(search(&app,"q").await["value"]["packContext"].is_string());app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn genuine_noninstalled_search_pack_can_preview_send_and_manage_without_recent_or_installed_reads() {
    let (_root,app)=fixture("good").await;let found=search(&app,"uninstalled").await;assert_eq!(found["value"]["items"][0]["installed"],false);let view=detail(&app,&found,true).await;assert_eq!(view["ok"],true,"{view}");let cache=app.core.host().config().cache_dir("owner");std::fs::create_dir_all(&cache).unwrap();std::fs::write(cache.join("thumbnail.png"),include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"),"/../../app/src-tauri/icons/icon.png"))).unwrap();#[cfg(unix)]{use std::os::unix::fs::PermissionsExt;std::fs::set_permissions(cache.join("thumbnail.png"),std::fs::Permissions::from_mode(0o600)).unwrap();}
    let preview=call(&app,"openStickerThumbnail",json!({"accountId":"owner","stickerId":"pack.document","previewContext":view["value"]["previewContext"]})).await;assert_eq!(preview["ok"],true,"{preview}");let session=preview["value"]["sessionId"].as_str().unwrap();assert_eq!(app.cached_media_response(CachedMediaRequest {session_id:session.into(),range:None,head:false}).await.status,200);call(&app,"closeCachedMedia",json!({"sessionId":session})).await;
    let intent=json!({"thread":target()["thread"],"replyTo":null,"stickerId":"pack.document","sendContext":view["value"]["sendContext"],"requestKey":"from-search"});assert_eq!(call(&app,"enqueueSticker",intent.clone()).await["value"]["status"],"queued");step(async{loop{let receipt=call(&app,"getStickerAdmission",intent.clone()).await;if receipt["value"]["status"]=="sent"{assert_eq!(receipt["value"]["messageId"],"42");break;}tokio::task::yield_now().await;}}).await;wait(||!app.pinned.sticker_sends.lock().unwrap().writing("owner")).await;assert_eq!(manage(&app,&view,true).await["ok"],true);assert_eq!(calls(&app,"stickers.search"),1);assert_eq!(calls(&app,"stickers.pack"),1);assert_eq!(calls(&app,"stickers.thumb"),1);assert_eq!(calls(&app,"stickers.send"),1);assert_eq!(calls(&app,"stickers.install"),1);assert_eq!(calls(&app,"stickers.recent"),0);assert_eq!(calls(&app,"stickers.favorites"),0);assert_eq!(calls(&app,"stickers.packs"),0);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn original_search_owner_self_run_and_caps_replacement_never_heal_an_actual_held_response() {
    for change in ["owner","self","run","caps"]{let (_root,app)=fixture("good").await;let owner=app.core.accounts().storage_observation_for("owner").await.unwrap();control(&app,"hold").await;let a=app.clone();let caller=tokio::spawn(async move{search(&a,"original").await});wait(||calls(&app,"stickers.search")==1).await;
        match change{"owner"=>owner.revocation().cancel(),"self"=>{control(&app,"self-change").await;wait(||app.core.host().account("sticker_send_fixture","owner").and_then(|a|a.me).is_some_and(|me|me.id=="other")).await;},"run"=>restart_original_run(&app).await,_=>{app.core.host().restart_plugin("sticker_send_fixture").await.unwrap();}}
        if change!="caps"{control(&app,"release").await;}let result=step(caller).await.unwrap();assert_eq!(result["ok"],false,"{change}:{result}");assert_ne!(result["error"]["outcomeUnknown"],true);assert!(app.pinned.sticker_packs.lock().unwrap().0.is_empty());assert_eq!(calls(&app,"stickers.pack"),0);app.shutdown().await;
    }
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn search_final_bound_projection_keeps_genuine_original_lease_after_caller_is_lost() {
    let (_root,app)=fixture("good").await;let original=app.core.accounts().storage_observation_for("owner").await.unwrap();let gate=checkpoint(&app,"sticker_pack_projection");let a=app.clone();let caller=tokio::spawn(async move{search(&a,"q").await});wait(||gate.0.entered.load(Ordering::SeqCst)==1).await;caller.abort();let _=caller.await;let core=app.core.clone();let removing=tokio::spawn(async move{core.accounts().remove("owner").await});step(original.revocation().cancelled()).await;assert!(!removing.is_finished());assert_eq!(app.pinned.slots.available_permits(),3);gate.0.release();step(removing).await.unwrap().unwrap();wait(||app.pinned.slots.available_permits()==4).await;assert!(app.pinned.sticker_packs.lock().unwrap().0.is_empty());*app.pinned.checkpoint.lock().unwrap()=None;app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn held_search_detail_obeys_inherited_source_expiry_and_lost_shutdown_waiter_does_not_release_actual_work() {
    let (_root,app)=fixture("good").await;let found=search(&app,"original").await;let token=found["value"]["packContext"].as_str().unwrap();let expiry=Instant::now()+Duration::from_secs(2);app.pinned.sticker_packs.lock().unwrap().0.get_mut(token).unwrap().expires=expiry;control(&app,"hold").await;let a=app.clone();let v=found.clone();let caller=tokio::spawn(async move{detail(&a,&v,false).await});wait(||calls(&app,"stickers.pack")==1).await;tokio::time::sleep_until(tokio::time::Instant::from_std(expiry)).await;control(&app,"release").await;assert_eq!(caller.await.unwrap()["ok"],false);assert!(app.pinned.sticker_packs.lock().unwrap().2.is_empty());app.shutdown().await;
    let (root,app)=fixture("good").await;control(&app,"hold").await;let a=app.clone();let caller=tokio::spawn(async move{search(&a,"held").await});wait(||calls(&app,"stickers.search")==1).await;caller.abort();let _=caller.await;let a=app.clone();let closing=tokio::spawn(async move{a.shutdown().await});wait(||trace(&app).iter().any(|row|row.get("cancel").is_some())).await;assert!(!closing.is_finished());closing.abort();let _=closing.await;assert_eq!(app.pinned.slots.available_permits(),3);assert!(App::open(config(root.path()),None).await.is_err());control(&app,"release").await;step(app.shutdown()).await;assert_eq!(app.pinned.slots.available_permits(),4);drop(app);let reopened=App::open(config(root.path()),None).await.unwrap();reopened.shutdown().await;
}


async fn restart_original_run(app:&App){
    // A token returned by running_account_token is a child observer. Cancelling
    // it would NOT revoke the separately captured Flight.run. Exercise the real
    // supervisor stop/start transition, preserving the same cached account row.
    let original=app.core.host().running_account_token("sticker_send_fixture","owner").unwrap();
    step(app.core.host().stop_account("sticker_send_fixture","owner")).await.unwrap();
    assert!(original.is_cancelled(),"actual stop must revoke the original parent run");
    step(app.core.accounts().start("owner")).await.unwrap();
    wait(||app.core.host().account("sticker_send_fixture","owner").is_some_and(|row|row.phase==ch_core::host::AccountPhase::Running&&row.state==ch_protocol::events::AccountState::Connected&&row.me.is_some_and(|me|me.id=="self"))).await;
    assert!(original.is_cancelled());assert!(!app.core.host().running_account_token("sticker_send_fixture","owner").unwrap().is_cancelled());
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn genuine_installed_and_search_video_detail_clip_inherits_source_expiry_without_history() {
    use std::{time::{Duration,Instant},os::unix::fs::PermissionsExt};
    for search in [false,true] {let (_temp,app)=fixture("video").await;let cache=app.core.host().config().cache_dir("owner");std::fs::create_dir_all(&cache).unwrap();let path=cache.join("clip.webm");let bytes=crate::cached_media::sticker_clip_test_bytes();std::fs::write(&path,&bytes).unwrap();std::fs::set_permissions(path,std::fs::Permissions::from_mode(0o600)).unwrap();
        let packs=if search {call(&app,"searchStickerPacks",json!({"accountId":"owner","query":"video"})).await}else{list(&app).await};assert_eq!(packs["ok"],true,"{packs}");let token=packs["value"]["packContext"].as_str().unwrap();let expires=Instant::now()+Duration::from_secs(3);app.pinned.sticker_packs.lock().unwrap().0.get_mut(token).unwrap().expires=expires;
        let view=detail(&app,&packs,false).await;assert_eq!(view["ok"],true,"{view}");assert_eq!(view["value"].as_object().unwrap().len(),9);assert!(view["value"]["clipContext"].is_string());assert_eq!(view["value"]["items"][0]["format"],"video");
        let params=json!({"accountId":"owner","stickerId":"pack.document","clipContext":view["value"]["clipContext"]});let opened=call(&app,"openStickerClip",params.clone()).await;assert_eq!(opened["ok"],true,"{opened}");let id=opened["value"]["sessionId"].as_str().unwrap();assert_eq!(app.cached_media_response(CachedMediaRequest {session_id:id.into(),range:None,head:false}).await.body,bytes);call(&app,"closeCachedMedia",json!({"sessionId":id})).await;
        tokio::time::sleep_until(tokio::time::Instant::from_std(expires)+Duration::from_millis(20)).await;assert_eq!(call(&app,"openStickerClip",params).await["ok"],false);assert_eq!(calls(&app,"stickers.clip"),1);assert_eq!(calls(&app,"stickers.recent"),0);assert_eq!(calls(&app,"stickers.favorites"),0);
        let count=app.core.ingest().with_ingest(|ing|ing.db().conn().query_row("SELECT (SELECT count(*) FROM message)+(SELECT count(*) FROM outbox)",[],|row|row.get::<_,i64>(0))).await.unwrap().unwrap();assert_eq!(count,0);app.shutdown().await;
    }
}
