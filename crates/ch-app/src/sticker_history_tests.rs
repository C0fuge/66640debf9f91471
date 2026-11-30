//! Saved local journal fixtures are descriptive metadata, never native dispatch grants.
use super::*;
use crate::App;
use crate::pinned::sticker_packs::tests::{fixture,config,call,step,wait,calls};
use std::sync::{Condvar,atomic::{AtomicUsize,Ordering}};
async fn seed(app:&App,start:usize,count:usize) {
    let owner=app.core.accounts().storage_observation_for("owner").await.unwrap();let observed=owner.clone();let raw=app.core.ingest().with_ingest(move|ing|serde_json::to_string(&ch_core::sticker_sends::Target::capture(ing.db().conn(),&observed,"chat",None,None).unwrap()).unwrap()).await.unwrap();
    app.core.managed_proofs().with_transaction(move|full|->ch_db::Result<()> {for n in start..start+count {let row=ch_db::StickerSendRow {id:format!("{n:032x}"),account_id:"owner".into(),request_key:format!("history-{n}"),proof_hash:vec![1;32],intent_hash:vec![2;32],plugin_id:owner.owner().plugin_id.clone(),account_created_at:owner.owner().created_at,target_json:raw.clone(),phase:"queued".into(),message_id:None,error_code:None,created_at:1000-(n as i64),updated_at:1000-(n as i64)};ch_db::insert_sticker_send(full.transaction(),&row)?;
        if n%3!=0 {ch_db::transition_sticker_send(full.transaction(),&row.id,"queued","sending",None,None)?;
        if n%3==1 {ch_db::transition_sticker_send(full.transaction(),&row.id,"sending","sent",Some(&(1000+n).to_string()),None)?;}}
    }Ok(())}).await.unwrap().unwrap();
}
async fn page(app:&App,cursor:Value)->Value {call(app,"listStickerSendReceipts",json!({"accountId":"owner","limit":32,"cursor":cursor})).await}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn pages_use_actual_admission_order_cutoff_and_own_current_phases_without_permission_leaks() {
    let (_temp,app)=fixture("good").await;seed(&app,1,70).await;let first=page(&app,Value::Null).await;assert_eq!(first["ok"],true,"{first}");assert_eq!(first["value"].as_object().unwrap().len(),5);assert_eq!(first["value"]["source"],"cachedJournal");assert_eq!(first["value"]["historicalOnly"],true);let mut ids=first["value"]["items"].as_array().unwrap().iter().map(|r|r["sendId"].as_str().unwrap().to_owned()).collect::<Vec<_>>();assert_eq!(ids[0],format!("{:032x}",70));assert_eq!(first["value"]["items"][0]["createdAt"],"930");
    for row in first["value"]["items"].as_array().unwrap(){assert_eq!(row.as_object().unwrap().len(),8);assert_eq!(row["destinationTitle"],"Literal <destination>");}
    for private in ["requestKey","proof","intentHash","target_json","rowKey","sendContext","pack.document"] {assert!(!first.to_string().contains(private),"{private}");}
    seed(&app,71,1).await;let second=page(&app,first["value"]["nextCursor"].clone()).await;assert_eq!(second["ok"],true,"{second}");ids.extend(second["value"]["items"].as_array().unwrap().iter().map(|r|r["sendId"].as_str().unwrap().to_owned()));let last=page(&app,second["value"]["nextCursor"].clone()).await;assert_eq!(last["ok"],true,"{last}");assert!(last["value"]["nextCursor"].is_null());ids.extend(last["value"]["items"].as_array().unwrap().iter().map(|r|r["sendId"].as_str().unwrap().to_owned()));assert_eq!(ids.len(),70);assert_eq!(ids.iter().collect::<BTreeSet<_>>().len(),70);assert!(!ids.contains(&format!("{:032x}",71)));assert_eq!(page(&app,Value::Null).await["value"]["items"][0]["sendId"],format!("{:032x}",71));assert_eq!(calls(&app,"stickers.packs"),0);assert_eq!(calls(&app,"stickers.send"),0);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn real_reopen_and_disabled_owner_show_cold_refused_and_unknown_without_old_intent_keys() {
    let (temp,app)=fixture("good").await;seed(&app,1,3).await;app.shutdown().await;drop(app);let mut cold=config(temp.path());cold.autostart=false;let app=Arc::new(App::open(cold,None).await.unwrap());let view=page(&app,Value::Null).await;assert_eq!(view["ok"],true,"{view}");let rows=view["value"]["items"].as_array().unwrap();assert_eq!(rows[0]["status"],"refused");assert_eq!(rows[1]["status"],"unknown");assert_eq!(rows[2]["status"],"sent");assert!(rows.iter().all(|r|r["status"]!="pending"));app.core.accounts().set_enabled("owner",false).await.unwrap();assert_eq!(page(&app,Value::Null).await["ok"],true);assert_eq!(calls(&app,"stickers.send"),0);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn unrelated_large_and_malformed_cache_fields_are_not_decoded_but_actual_title_bound_is_strict() {
    let (_temp,app)=fixture("good").await;seed(&app,1,1).await;app.core.ingest().with_ingest(|ing|->ch_db::Result<()> {let tx=ing.db().transaction()?;tx.execute("UPDATE conversation SET about=?1,ext_json='not-json',permissions_json='not-json' WHERE chat_id='chat'",["x".repeat(1024*1024)])?;tx.commit()?;Ok(())}).await.unwrap().unwrap();let valid=page(&app,Value::Null).await;assert_eq!(valid["ok"],true,"{valid}");assert_eq!(valid["value"]["items"][0]["destinationTitle"],"Literal <destination>");
    app.core.ingest().with_ingest(|ing|ing.db().conn().execute("UPDATE conversation SET title=?1 WHERE chat_id='chat'",["я".repeat(2049)])).await.unwrap().unwrap();assert_eq!(page(&app,Value::Null).await["ok"],false);
    app.core.ingest().with_ingest(|ing|ing.db().conn().execute("UPDATE conversation SET created_at=created_at+1 WHERE chat_id='chat'",[])).await.unwrap().unwrap();let replaced=page(&app,Value::Null).await;assert_eq!(replaced["ok"],true,"{replaced}");assert!(replaced["value"]["items"][0]["destinationTitle"].is_null());app.shutdown().await;
}
#[derive(Default)]struct Gate {entered:AtomicUsize,open:Mutex<bool>,wake:Condvar}impl Gate {fn hold(&self){self.entered.fetch_add(1,Ordering::SeqCst);let mut opened=self.open.lock().unwrap();while !*opened{opened=self.wake.wait(opened).unwrap();}}fn release(&self){*self.open.lock().unwrap()=true;self.wake.notify_all();}}
struct Release(Arc<Gate>);impl Drop for Release {fn drop(&mut self){self.0.release();}}
fn checkpoint(app:&App,phase:&'static str)->Release{let gate=Arc::new(Gate::default());let held=gate.clone();*app.pinned.checkpoint.lock().unwrap()=Some(Arc::new(move|at|if at==phase{held.hold();}));Release(gate)}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn final_original_owner_loss_refuses_adoption_and_cursor_expiry_never_recaptures() {
    let (_temp,app)=fixture("good").await;seed(&app,1,34).await;let first=page(&app,Value::Null).await;let cursor=first["value"]["nextCursor"].as_str().unwrap();let expiry=app.pinned.sticker_history.lock().unwrap().0.get(cursor).unwrap().expires;let again=page(&app,json!(cursor)).await;assert_eq!(again["ok"],true);assert_eq!(app.pinned.sticker_history.lock().unwrap().0.get(cursor).unwrap().expires,expiry);
    app.pinned.sticker_history.lock().unwrap().0.get_mut(cursor).unwrap().expires=Instant::now()-Duration::from_secs(1);assert_eq!(page(&app,json!(cursor)).await["error"]["code"],"conflict");let original=app.core.accounts().storage_observation_for("owner").await.unwrap();let gate=checkpoint(&app,"sticker_history_projected");let cloned=app.clone();let caller=tokio::spawn(async move{page(&cloned,Value::Null).await});wait(||gate.0.entered.load(Ordering::SeqCst)>0).await;original.revocation().cancel();gate.0.release();assert_eq!(caller.await.unwrap()["ok"],false);*app.pinned.checkpoint.lock().unwrap()=None;assert_eq!(calls(&app,"stickers.send"),0);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn malformed_journal_owner_or_target_fails_whole_page_instead_of_fake_empty_history() {
    for malformed in ["owner","target"] {let (_temp,app)=fixture("good").await;seed(&app,1,2).await;app.core.managed_proofs().with_transaction(move|full|->ch_db::Result<()> {full.transaction().execute_batch("DROP TRIGGER sticker_send_identity;")?;full.transaction().execute(if malformed=="owner"{"UPDATE sticker_send SET account_created_at=account_created_at+1"}else{"UPDATE sticker_send SET target_json='{}'"},[])?;Ok(())}).await.unwrap().unwrap();let view=page(&app,Value::Null).await;assert_eq!(view["ok"],false,"{view}");assert!(view.get("value").is_none());app.shutdown().await;}
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_four_readers_and_lost_caller_remain_owned_until_real_shutdown_drain() {
    let (_temp,app)=fixture("good").await;seed(&app,1,34).await;let gate=checkpoint(&app,"sticker_history_page");let mut callers=Vec::new();for _ in 0..4{let cloned=app.clone();callers.push(tokio::spawn(async move{page(&cloned,Value::Null).await}));}wait(||gate.0.entered.load(Ordering::SeqCst)==4).await;assert_eq!(page(&app,Value::Null).await["error"]["code"],"conflict");callers.remove(0).abort();let cloned=app.clone();let shutdown=tokio::spawn(async move{cloned.shutdown().await});wait(||app.pinned.stop.is_cancelled()).await;assert!(!shutdown.is_finished());shutdown.abort();gate.0.release();for caller in callers{assert_eq!(caller.await.unwrap()["ok"],false);}*app.pinned.checkpoint.lock().unwrap()=None;step(app.shutdown()).await;assert_eq!(calls(&app,"stickers.send"),0);
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn cached_cursor_capacity_does_not_evict_live_boundaries_or_silently_claim_exhaustion() {
    let (_temp,app)=fixture("good").await;seed(&app,1,34).await;let first=page(&app,Value::Null).await;let token=first["value"]["nextCursor"].as_str().unwrap();let expiry=app.pinned.sticker_history.lock().unwrap().0.get(token).unwrap().expires;for _ in 1..128{assert!(page(&app,Value::Null).await["value"]["nextCursor"].is_string());}let full=page(&app,Value::Null).await;assert_eq!(full["error"]["code"],"conflict");assert!(full.get("value").is_none());assert_eq!(app.pinned.sticker_history.lock().unwrap().0.get(token).unwrap().expires,expiry);assert_eq!(page(&app,json!(token)).await["ok"],true);assert_eq!(calls(&app,"stickers.packs"),0);assert_eq!(calls(&app,"stickers.send"),0);app.shutdown().await;
}
