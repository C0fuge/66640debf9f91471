//! Isolated actual Host and owned-callback regressions; no messenger or credentials.
use super::*;
#[test]
fn exact_wire_requires_known_source_and_explicit_boolean_without_membership_fabrication() {
    assert!(serde_json::from_value::<crate::wire::Request>(json!({"method":"listStickerChoices","params":{"accountId":"owner","source":"recent"}})).is_ok());
    for params in [json!({"accountId":"owner"}),json!({"accountId":"owner","source":null}),json!({"accountId":"owner","source":"packs"})] {assert!(serde_json::from_value::<crate::wire::Request>(json!({"method":"listStickerChoices","params":params})).is_err());}
    for params in [json!({"accountId":"owner","stickerId":"issued","actionContext":"context"}),json!({"accountId":"owner","stickerId":"issued","actionContext":"context","favorite":null}),json!({"accountId":"owner","stickerId":"issued","actionContext":"context","favorite":true,"isFavorite":false})] {assert!(serde_json::from_value::<crate::wire::Request>(json!({"method":"setStickerFavorite","params":params})).is_err());}
}

use crate::App;
use ch_core::{host::MemorySecretStore,runtime::{CoreConfig,NewAccount,SpecDefaults}};
use std::{path::{Path,PathBuf},sync::{Condvar,atomic::AtomicUsize}};
fn config(root:&Path)->CoreConfig {
    let mut config=CoreConfig::new(root,Arc::new(MemorySecretStore::new()));config.host.env.insert("CH_STICKERS_TRACE".into(),root.join("trace.jsonl").to_string_lossy().into_owned());
    for key in ["CH_DATA_DIR","HOME","XDG_CONFIG_HOME","XDG_DATA_HOME","XDG_STATE_HOME","XDG_CACHE_HOME","XDG_RUNTIME_DIR"] {let path=root.join(key);std::fs::create_dir_all(&path).unwrap();config.host.env.insert(key.into(),path.to_string_lossy().into_owned());}config
}
async fn fixture(mode:&str)->(PathBuf,Arc<App>) {
    let temp=tempfile::tempdir().unwrap();let root=temp.path().to_owned();let folder=root.join("plugins/stickers_fixture");std::fs::create_dir_all(&folder).unwrap();let script=Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/sticker_favorites_plugin.py");
    std::fs::write(folder.join("plugin.json"),json!({"id":"stickers_fixture","name":"Synthetic sticker metadata","version":"0.0.1","api_version":"1.0.0","entry":["python3","-B","-s",script,mode],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
    let app=Arc::new(App::open(config(&root),Some(temp)).await.unwrap());app.core.accounts().set_spec_defaults(SpecDefaults {ghost:true,..Default::default()});let mut startup=app.core.subscribe();app.core.accounts().add(NewAccount::new("stickers_fixture").id("owner")).await.unwrap();
    wait_for(||app.core.host().account("stickers_fixture","owner").is_some_and(|info|info.state==AccountState::Connected&&(mode=="unknown-self"||info.me.is_some()))).await;
    let known=mode!="unknown-self";
    step("actual committed status",async {loop {
        if let ch_core::runtime::CoreChange::Ingested {plugin_id,applied}=startup.recv().await.expect("fixture status bus")
            &&plugin_id=="stickers_fixture"&&applied.account_id=="owner"&&applied.event=="status"
            &&applied.changes.iter().any(|change|matches!(change,ch_core::ingest::Change::AccountStatus {state,me,..} if state=="connected"&&me.as_deref()==if known {Some("self")}else{None})) {break;}
    }}).await;
    seed(&app).await;(root,app)
}
async fn seed(app:&App) {
    app.core.ingest().with_ingest(|ingest|->ch_db::Result<()> {
        let tx=ingest.db().transaction()?;
        let chat=ch_db::insert_conversation(&tx,&ConversationRow {account_id:"owner".into(),chat_id:"unchanged-chat".into(),kind:"dm".into(),title:Some("Literal <chat>".into()),created_at:1,..Default::default()})?;
        ch_db::insert_message(&tx,&ch_db::MessageRow {conversation_id:chat,message_id:"unchanged-message".into(),direction:"in".into(),text:Some("Literal <body>".into()),sent_at:1,created_at:1,..Default::default()})?;
        tx.commit()?;Ok(())
    }).await.unwrap().unwrap();
}
async fn call(app:&App,method:&str,params:Value)->Value {app.request(json!({"method":method,"params":params})).await}
async fn list(app:&App,source:&str)->Value {call(app,"listStickerChoices",json!({"accountId":"owner","source":source})).await}
async fn set(app:&App,context:&Value,id:&str,favorite:bool)->Value {call(app,"setStickerFavorite",json!({"accountId":"owner","stickerId":id,"actionContext":context,"favorite":favorite})).await}
fn pending_list(app:Arc<App>,source:&'static str)->JoinHandle<Value> {tokio::spawn(async move{list(&app,source).await})}
fn pending_set(app:Arc<App>,context:Value,id:&'static str,favorite:bool)->JoinHandle<Value> {tokio::spawn(async move{set(&app,&context,id,favorite).await})}
async fn control(app:&App,command:&str) {let _:Value=app.core.host().call("stickers_fixture","messages.fetch_recent",&json!({"account_id":"owner","chat_id":command,"limit":1})).await.unwrap();}
fn trace(app:&App)->Vec<Value> {std::fs::read_to_string(app.core.data_dir().join("trace.jsonl")).unwrap_or_default().lines().map(|line|serde_json::from_str(line).unwrap()).collect()}
fn calls(app:&App,method:&str)->usize {trace(app).iter().filter(|row|row["method"]==method).count()}
async fn wait_for(mut condition:impl FnMut()->bool) {step("native observation",async {while !condition() {tokio::task::yield_now().await;}}).await;}
async fn step<T>(name:&str,future:impl std::future::Future<Output=T>)->T {tokio::time::timeout(Duration::from_secs(5),future).await.unwrap_or_else(|_|panic!("sticker fixture step timed out: {name}"))}
#[derive(Default)] struct Gate {count:AtomicUsize,open:Mutex<bool>,wake:Condvar}
impl Gate {fn hold(&self) {self.count.fetch_add(1,Ordering::SeqCst);let mut open=lock(&self.open);while !*open {open=self.wake.wait(open).unwrap_or_else(std::sync::PoisonError::into_inner);}}fn release(&self) {*lock(&self.open)=true;self.wake.notify_all();}async fn reached(&self) {wait_for(||self.count.load(Ordering::SeqCst)>0).await;}}
struct Checkpoint {gate:Arc<Gate>}
impl std::ops::Deref for Checkpoint {type Target=Gate;fn deref(&self)->&Gate {&self.gate}}
impl Drop for Checkpoint {fn drop(&mut self) {self.gate.release();}}
fn checkpoint(app:&App,phase:&'static str,nth:usize)->Checkpoint {let gate=Arc::new(Gate::default());let actual=gate.clone();let seen=AtomicUsize::new(0);*app.pinned.checkpoint.lock().unwrap()=Some(Arc::new(move|at|if at==phase&&seen.fetch_add(1,Ordering::SeqCst)+1==nth {actual.hold();}));Checkpoint {gate}}
fn clear(app:&App) {*app.pinned.checkpoint.lock().unwrap()=None;}
fn failed(value:&Value,unknown:bool) {assert_eq!(value["ok"],false,"{value}");assert_eq!(value["error"]["outcomeUnknown"]==true,unknown,"{value}");assert!(value.get("value").is_none());assert!(!value.to_string().contains("private-secret"));}
async fn snapshot(app:&App)->(Vec<ch_db::HandleRow>,ConversationRow,ch_db::MessageRow) {
    app.read(|db| {let chat=ch_db::get_conversation(db.conn(),"owner","unchanged-chat")?.unwrap();let message=ch_db::get_message(db.conn(),chat.id,"unchanged-message")?.unwrap();
        for table in ["outbox","message_version","message_reaction","folder","topic","draft"] {let count:i64=db.conn().query_row(&format!("SELECT count(*) FROM {table}"),[],|row|row.get(0)).map_err(ch_db::Error::from)?;assert_eq!(count,0,"{table}");}
        assert_eq!(db.conn().query_row("SELECT count(*) FROM message",[],|row|row.get::<_,i64>(0)).map_err(ch_db::Error::from)?,1);assert_eq!(db.conn().query_row("SELECT count(*) FROM conversation",[],|row|row.get::<_,i64>(0)).map_err(ch_db::Error::from)?,1);Ok((ch_db::list_handles(db.conn(),"owner")?,chat,message))
    }).await.unwrap()
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_recent_and_favorites_project_only_five_literal_nullable_fields_without_io_or_cache_writes() {
    let (_root,app)=fixture("good").await;let before=snapshot(&app).await;
    let recent=list(&app,"recent").await;assert_eq!(recent["ok"],true,"{recent}");let view=&recent["value"];assert_eq!(view.as_object().unwrap().len(),9);assert_eq!(view["accountId"],"owner");assert_eq!(view["source"],"recent");assert_eq!(view["coverage"],"prefix");assert!(view["actionContext"].is_string());assert!(view["previewContext"].is_string());
    assert_eq!(view["items"][0],json!({"stickerId":"issued.static","emoji":"Literal <emoji> & text","format":"static","width":0,"height":512}));assert_eq!(view["items"][1],json!({"stickerId":"issued.animated","emoji":null,"format":"animated","width":null,"height":null}));assert_eq!(view["items"][2],json!({"stickerId":"issued.video","emoji":"","format":"video","width":1,"height":1}));
    for item in view["items"].as_array().unwrap() {assert_eq!(item.as_object().unwrap().len(),5);for forbidden in ["isFavorite","favorite","premium","packId","path","thumbPath","cachedContext"] {assert!(item.get(forbidden).is_none());}}
    for secret in ["private-secret","/private/","private-pack"] {assert!(!recent.to_string().contains(secret));}
    let favorites=list(&app,"favorites").await;assert_eq!(favorites["ok"],true);assert_eq!(favorites["value"]["items"].as_array().unwrap().len(),1);assert_eq!(favorites["value"]["source"],"favorites");
    let requests=trace(&app);assert_eq!(requests.len(),2);assert_eq!(requests[0],json!({"method":"stickers.recent","params":{"account_id":"owner","limit":200}}));assert_eq!(requests[1],json!({"method":"stickers.favorites","params":{"account_id":"owner"}}));assert_eq!(snapshot(&app).await,before);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn fixed_prefix_is_not_a_complete_list_and_hidden_suffix_rows_are_still_validated() {
    let (_root,app)=fixture("prefix").await;for source in ["recent","favorites"] {let view=list(&app,source).await;assert_eq!(view["ok"],true,"{view}");assert_eq!(view["value"]["coverage"],"prefix");assert_eq!(view["value"]["items"].as_array().unwrap().len(),200);let context=&view["value"]["actionContext"];assert_eq!(lock(&app.pinned.sticker_favorites).entries.get(context.as_str().unwrap()).unwrap().issued.len(),200);failed(&set(&app,context,"issued.200",source=="recent").await,false);assert_eq!(calls(&app,"stickers.set_favorite"),0);}app.shutdown().await;
    for mode in ["late-duplicate","late-unknown"] {let (_root,app)=fixture(mode).await;failed(&list(&app,"favorites").await,false);assert!(lock(&app.pinned.sticker_favorites).entries.is_empty());app.shutdown().await;}
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn observed_empty_and_unknown_self_or_capability_return_read_only_metadata_without_fake_membership() {
    for mode in ["empty","unknown-self","recent-only"] {let (_root,app)=fixture(mode).await;let view=list(&app,"recent").await;assert_eq!(view["ok"],true,"{mode}: {view}");assert!(view["value"]["actionContext"].is_null());assert!(lock(&app.pinned.sticker_favorites).entries.is_empty());if mode=="empty" {assert_eq!(view["value"]["items"],json!([]));}assert_eq!(calls(&app,"stickers.set_favorite"),0);app.shutdown().await;}
    let (_root,app)=fixture("no-caps").await;for source in ["recent","favorites"] {failed(&list(&app,source).await,false);}assert!(trace(&app).is_empty());app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn whole_malformed_oversized_or_unknown_native_dto_never_yields_a_partial_catalog_or_proof() {
    for mode in ["missing","null","duplicate","empty-id","wide-id","unknown-format","bad-width","wide-width","negative-height","wide-emoji","too-many","native-bytes","projection-bytes","read-denied"] {let (_root,app)=fixture(mode).await;failed(&list(&app,"recent").await,false);assert!(lock(&app.pinned.sticker_favorites).entries.is_empty(),"{mode}");assert_eq!(calls(&app,"stickers.recent"),1);app.shutdown().await;}
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn only_exact_issued_ids_and_source_specific_desired_state_can_consume_a_context() {
    let (_root,app)=fixture("good").await;let recent=list(&app,"recent").await;let context=&recent["value"]["actionContext"];
    for (id,favorite) in [("123",true),("issued.foreign",true),("issued.static",false)] {failed(&set(&app,context,id,favorite).await,false);assert!(lock(&app.pinned.sticker_favorites).entries.contains_key(context.as_str().unwrap()));}
    assert_eq!(calls(&app,"stickers.set_favorite"),0);let before=recent.clone();assert_eq!(set(&app,context,"issued.static",true).await["ok"],true);assert_eq!(recent,before);assert_eq!(calls(&app,"stickers.recent"),1);assert_eq!(calls(&app,"stickers.favorites"),0);assert_eq!(calls(&app,"stickers.set_favorite"),1);failed(&set(&app,context,"issued.static",true).await,false);
    let actual=trace(&app).into_iter().find(|row|row["method"]=="stickers.set_favorite").unwrap();assert_eq!(actual["params"],json!({"account_id":"owner","sticker_id":"issued.static","favorite":true}));
    let favorites=list(&app,"favorites").await;let context=&favorites["value"]["actionContext"];failed(&set(&app,context,"issued.animated",true).await,false);assert_eq!(set(&app,context,"issued.animated",false).await["ok"],true);assert_eq!(calls(&app,"stickers.favorites"),1);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn successful_native_empty_attestation_preserves_all_local_rows_and_never_refreshes_or_patches_old_view() {
    for mode in ["good","object-extension"] {let (_root,app)=fixture(mode).await;let before=snapshot(&app).await;let recent=list(&app,"recent").await;let old=recent.clone();let result=set(&app,&recent["value"]["actionContext"],"issued.static",true).await;assert_eq!(result,json!({"ok":true,"value":null}));assert_eq!(recent,old);assert_eq!(calls(&app,"stickers.recent"),1);assert_eq!(calls(&app,"stickers.favorites"),0);assert_eq!(snapshot(&app).await,before);assert!(lock(&app.pinned.sticker_favorites).entries.is_empty());app.shutdown().await;}
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn definite_refusal_and_unknown_marker_or_malformed_empty_never_rearm_or_replay_a_consumed_proof() {
    for mode in ["denied","unknown-marker","bad-empty","null-empty","array-empty"] {let (_root,app)=fixture(mode).await;let view=list(&app,"recent").await;let context=&view["value"]["actionContext"];failed(&set(&app,context,"issued.static",true).await,mode!="denied");failed(&set(&app,context,"issued.static",true).await,false);assert_eq!(calls(&app,"stickers.set_favorite"),1);assert_eq!(calls(&app,"stickers.recent"),1);assert!(lock(&app.pinned.sticker_favorites).entries.is_empty());app.shutdown().await;}
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn registry_is_128_fixed_lifetime_no_live_eviction_and_capacity_is_read_only() {
    let (_root,app)=fixture("good").await;let mut first=Value::Null;
    for index in 0..128 {let view=list(&app,"recent").await;assert_eq!(view["ok"],true,"{view}");assert!(view["value"]["actionContext"].is_string(),"{index}");if index==0 {first=view["value"]["actionContext"].clone();}}
    let expires=lock(&app.pinned.sticker_favorites).entries.get(first.as_str().unwrap()).unwrap().expires;let view=list(&app,"recent").await;assert_eq!(view["ok"],true);assert!(view["value"]["actionContext"].is_null());assert_eq!(lock(&app.pinned.sticker_favorites).entries.len(),128);assert_eq!(lock(&app.pinned.sticker_favorites).entries.get(first.as_str().unwrap()).unwrap().expires,expires);
    assert_eq!(set(&app,&first,"issued.static",true).await["ok"],true);assert!(lock(&app.pinned.sticker_favorites).entries.is_empty());app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn expired_foreign_run_caps_and_self_proofs_fail_without_native_write() {
    for change in ["expired","foreign","run","caps","self"] {let (_root,app)=fixture("good").await;let view=list(&app,"recent").await;let context=&view["value"]["actionContext"];
        match change {"expired"=>lock(&app.pinned.sticker_favorites).entries.get_mut(context.as_str().unwrap()).unwrap().expires=Instant::now()-Duration::from_secs(1),"run"=>{app.core.host().stop_account("stickers_fixture","owner").await.unwrap();app.core.accounts().start("owner").await.unwrap();},"caps"=>{let old=lock(&app.pinned.sticker_favorites).entries.get(context.as_str().unwrap()).unwrap().original.flight.caps.clone();app.core.host().restart_plugin("stickers_fixture").await.unwrap();wait_for(||app.core.host().plugin_state("stickers_fixture").and_then(|state|state.capabilities().cloned()).is_some_and(|caps|!Arc::ptr_eq(&old,&caps))).await;},"self"=>{control(&app,"fixture-new-self").await;wait_for(||me(&app.pinned,"stickers_fixture","owner").as_deref()==Some("replacement-self")).await;},_=>{}}
        let result=if change=="foreign" {call(&app,"setStickerFavorite",json!({"accountId":"foreign","stickerId":"issued.static","actionContext":context,"favorite":true})).await}else{set(&app,context,"issued.static",true).await};failed(&result,false);assert_eq!(calls(&app,"stickers.set_favorite"),0);app.shutdown().await;
    }
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn four_actual_lost_callers_hold_the_shared_pool_and_busy_admission_preserves_live_proof() {
    let (_root,app)=fixture("good").await;let view=list(&app,"recent").await;let context=&view["value"]["actionContext"];control(&app,"fixture-hold-lists").await;let mut callers=Vec::new();for source in ["recent","favorites","recent","favorites"] {callers.push(pending_list(app.clone(),source));}wait_for(||calls(&app,"stickers.recent")+calls(&app,"stickers.favorites")==5).await;
    for caller in callers {caller.abort();let _=caller.await;}assert_eq!(app.pinned.slots.available_permits(),0);assert_eq!(set(&app,context,"issued.static",true).await["error"]["code"],"conflict");assert!(lock(&app.pinned.sticker_favorites).entries.contains_key(context.as_str().unwrap()));assert_eq!(calls(&app,"stickers.set_favorite"),0);control(&app,"fixture-release").await;wait_for(||app.pinned.slots.available_permits()==4).await;assert_eq!(set(&app,context,"issued.static",true).await["ok"],true);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_account_write_revokes_old_list_adoption_and_other_proofs_without_queued_reads() {
    let (_root,app)=fixture("good").await;let first=list(&app,"recent").await;let other=list(&app,"favorites").await;control(&app,"fixture-hold-lists").await;let old=pending_list(app.clone(),"recent");wait_for(||calls(&app,"stickers.recent")==2).await;
    control(&app,"fixture-hold-write").await;let write=pending_set(app.clone(),first["value"]["actionContext"].clone(),"issued.static",true);wait_for(||calls(&app,"stickers.set_favorite")==1).await;assert_eq!(list(&app,"favorites").await["error"]["code"],"conflict");failed(&set(&app,&other["value"]["actionContext"],"issued.animated",false).await,false);assert_eq!(lock(&app.pinned.sticker_favorites).writing.len(),1);
    control(&app,"fixture-release").await;failed(&old.await.unwrap(),false);assert_eq!(write.await.unwrap()["ok"],true);assert!(lock(&app.pinned.sticker_favorites).entries.is_empty());assert!(lock(&app.pinned.sticker_favorites).writing.is_empty());assert_eq!(calls(&app,"stickers.favorites"),1);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn original_unknown_self_is_not_healed_during_a_held_list_and_explicit_fresh_read_is_required() {
    let (_root,app)=fixture("unknown-self").await;control(&app,"fixture-hold-lists").await;let old=pending_list(app.clone(),"recent");wait_for(||calls(&app,"stickers.recent")==1).await;control(&app,"fixture-known-self").await;wait_for(||me(&app.pinned,"stickers_fixture","owner").as_deref()==Some("self")).await;control(&app,"fixture-release").await;failed(&old.await.unwrap(),false);assert!(lock(&app.pinned.sticker_favorites).entries.is_empty());let fresh=list(&app,"recent").await;assert!(fresh["value"]["actionContext"].is_string());app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn old_opaque_receipt_after_native_catalog_reconnect_must_refuse_without_fallback_or_replay() {
    let (_root,app)=fixture("good").await;let old=list(&app,"recent").await;control(&app,"fixture-native-reconnect").await;let before=snapshot(&app).await;let result=set(&app,&old["value"]["actionContext"],"issued.static",true).await;failed(&result,false);assert_eq!(result["error"]["code"],"not_found");assert_eq!(calls(&app,"stickers.set_favorite"),1);assert!(trace(&app).iter().any(|row|row["preflight_refused"]==true));assert_eq!(snapshot(&app).await,before);assert_eq!(calls(&app,"stickers.recent"),1);
    let fresh=list(&app,"recent").await;assert_eq!(fresh["value"]["items"][0]["stickerId"],"reissued.static");assert_eq!(set(&app,&fresh["value"]["actionContext"],"reissued.static",true).await["ok"],true);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_list_and_empty_reply_recheck_equal_birth_recreated_original_owner() {
    for write in [false,true] {let (_root,app)=fixture("good").await;let view=list(&app,"recent").await;let original=app.core.accounts().storage_observation_for("owner").await.unwrap();let birth=original.owner().created_at;let gate=checkpoint(&app,"sticker_favorite_reply",1);let caller=if write {pending_set(app.clone(),view["value"]["actionContext"].clone(),"issued.static",true)}else{pending_list(app.clone(),"recent")};gate.reached().await;
        step("remove original",app.core.accounts().remove("owner")).await.unwrap();let mut started=app.core.subscribe();app.core.accounts().add(NewAccount::new("stickers_fixture").id("owner")).await.unwrap();
        step("replacement actual status",async {loop {if let ch_core::runtime::CoreChange::Ingested {plugin_id,applied}=started.recv().await.unwrap()
            &&plugin_id=="stickers_fixture"&&applied.account_id=="owner"&&applied.event=="status"
            &&applied.changes.iter().any(|change|matches!(change,ch_core::ingest::Change::AccountStatus {state,me,..} if state=="connected"&&me.as_deref()==Some("self"))) {break;}}}).await;
        seed(&app).await;
        app.core.ingest().with_ingest(move|ingest|->ch_db::Result<()> {
            ingest.db().conn().execute("UPDATE account SET created_at=?1 WHERE account_id='owner'",[birth])?;
            Ok(())
        }).await.unwrap().unwrap();
        let new=app.core.accounts().storage_observation_for("owner").await.unwrap();
        assert_eq!(new.owner().created_at,original.owner().created_at);
        assert_ne!(new,original);
        gate.release();
        failed(&caller.await.unwrap(),write);
        clear(&app);
        let old_context=view["value"]["actionContext"].as_str().unwrap();
        {
            let controls=lock(&app.pinned.sticker_favorites);
            if write {
                assert!(controls.entries.is_empty(),"write admission revoked all previous proofs");
            }else{
                // The first, independent read issued this metadata-only proof.
                // Revocation is checked immediately, but registry cleanup is
                // deliberately lazy; the failed held read must issue no new one.
                assert_eq!(controls.entries.len(),1);
                let retained=controls.entries.get(old_context).unwrap();
                assert_eq!(retained.original.owner,original);
                assert!(retained.original.owner.is_revoked());
            }
        }
        let writes=calls(&app,"stickers.set_favorite");
        assert_eq!(writes,usize::from(write));
        failed(&set(&app,&view["value"]["actionContext"],"issued.static",true).await,false);
        assert_eq!(calls(&app,"stickers.set_favorite"),writes,"old original proof never dispatches against replacement");
        assert!(lock(&app.pinned.sticker_favorites).entries.is_empty(),"next admission prunes revoked metadata");
        let fresh=list(&app,"recent").await;
        assert_eq!(fresh["ok"],true,"replacement supports a genuine new read");
        let fresh_context=fresh["value"]["actionContext"].as_str().unwrap();
        assert_ne!(fresh_context,old_context);
        {
            let controls=lock(&app.pinned.sticker_favorites);
            assert_eq!(controls.entries.len(),1);
            let proof=controls.entries.get(fresh_context).unwrap();
            assert_eq!(proof.original.owner,new);
            assert!(!proof.original.owner.is_revoked());
        }
        // Even after a fresh proof exists, the old context cannot adopt it or
        // consume it through equal account ID/birth and identical sticker fields.
        failed(&set(&app,&view["value"]["actionContext"],"issued.static",true).await,false);
        assert_eq!(calls(&app,"stickers.set_favorite"),writes);
        assert!(lock(&app.pinned.sticker_favorites).entries.contains_key(fresh_context));
        app.shutdown().await;
    }
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn final_projection_retains_actual_metadata_binding_and_slot_after_lost_caller() {
    let (_root,app)=fixture("good").await;let original=app.core.accounts().storage_observation_for("owner").await.unwrap();let gate=checkpoint(&app,"sticker_favorite_projection",1);let caller=pending_list(app.clone(),"recent");gate.reached().await;caller.abort();let _=caller.await;
    let removing={let core=app.core.clone();tokio::spawn(async move{core.accounts().remove("owner").await})};step("owner revocation",original.revocation().cancelled()).await;assert!(!removing.is_finished());assert_eq!(app.pinned.slots.available_permits(),3);gate.release();step("actual binding drain",removing).await.unwrap().unwrap();clear(&app);wait_for(||app.pinned.slots.available_permits()==4).await;app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn final_write_callback_and_post_projection_original_checks_are_not_skipped() {
    for write in [false,true] {let (_root,app)=fixture("good").await;let view=list(&app,"recent").await;let gate=checkpoint(&app,if write {"sticker_favorite_checked"}else{"sticker_favorite_projected"},if write {2}else{1});let caller=if write {pending_set(app.clone(),view["value"]["actionContext"].clone(),"issued.static",true)}else{pending_list(app.clone(),"recent")};gate.reached().await;
        control(&app,"fixture-new-self").await;wait_for(||me(&app.pinned,"stickers_fixture","owner").as_deref()==Some("replacement-self")).await;gate.release();failed(&caller.await.unwrap(),write);clear(&app);app.shutdown().await;
    }
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn genuine_final_storage_failure_is_unknown_only_after_the_write_dispatch() {
    for write in [false,true] {let (_root,app)=fixture("good").await;let view=list(&app,"recent").await;let gate=checkpoint(&app,"sticker_favorite_reply",1);let caller=if write {pending_set(app.clone(),view["value"]["actionContext"].clone(),"issued.static",true)}else{pending_list(app.clone(),"recent")};gate.reached().await;
        app.core.ingest().with_ingest(|ingest|->ch_db::Result<()> {ingest.db().conn().execute("ALTER TABLE account RENAME TO unavailable_account",[])?;Ok(())}).await.unwrap().unwrap();gate.release();failed(&caller.await.unwrap(),write);clear(&app);
        app.core.ingest().with_ingest(|ingest|->ch_db::Result<()> {ingest.db().conn().execute("ALTER TABLE unavailable_account RENAME TO account",[])?;Ok(())}).await.unwrap().unwrap();app.shutdown().await;
    }
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn lost_native_write_and_shutdown_waiter_keep_actual_account_guard_and_directory_until_settlement() {
    let (root,app)=fixture("good").await;let demo=app._demo.clone();let view=list(&app,"recent").await;control(&app,"fixture-hold-write").await;let caller=pending_set(app.clone(),view["value"]["actionContext"].clone(),"issued.static",true);wait_for(||calls(&app,"stickers.set_favorite")==1).await;caller.abort();let _=caller.await;
    let closing={let app=app.clone();tokio::spawn(async move{app.shutdown().await})};wait_for(||trace(&app).iter().any(|row|row.get("cancel").is_some())).await;assert!(!closing.is_finished());closing.abort();let _=closing.await;assert_eq!(app.pinned.slots.available_permits(),3);assert_eq!(lock(&app.pinned.sticker_favorites).writing.len(),1);assert!(App::open(config(&root),None).await.is_err());control(&app,"fixture-release").await;
    step("actual owned shutdown",app.shutdown()).await;assert_eq!(app.pinned.slots.available_permits(),4);assert!(lock(&app.pinned.sticker_favorites).writing.is_empty());drop(app);let reopened=App::open(config(&root),None).await.unwrap();reopened.shutdown().await;drop(reopened);drop(demo);
}


#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn proof_expiry_during_preflight_does_not_dispatch_or_restore_an_admitted_write() {
    let (_root,app)=fixture("good").await;let view=list(&app,"recent").await;let context=view["value"]["actionContext"].clone();
    // Use the same admission path and a real shared slot, then expire only the
    // lease-free admitted proof before running its actual bound DB preflight.
    let mut job=Job {intent:Intent::Set {account:"owner".into(),sticker:"issued.static".into(),context:context.as_str().unwrap().into(),favorite:true},proof:None,guard:None,deadline:tokio::time::Instant::now()+DEADLINE};
    let slot=app.pinned.slots.clone().try_acquire_owned().unwrap();job=job.admit(&app.pinned).unwrap();job.proof.as_mut().unwrap().expires=Instant::now()-Duration::from_secs(1);
    let life=Arc::new(Life {_slot:slot,_directory:app.pinned.directory.clone()});let result=app.pinned.sticker_favorite_work(job,life).await.unwrap_err();failed(&result.reply(),false);
    assert_eq!(calls(&app,"stickers.set_favorite"),0);assert!(lock(&app.pinned.sticker_favorites).entries.is_empty());assert!(lock(&app.pinned.sticker_favorites).writing.is_empty());failed(&set(&app,&context,"issued.static",true).await,false);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn finite_write_deadline_cancels_but_retains_the_actual_host_call_guard_until_settlement() {
    let (_root,app)=fixture("good").await;let view=list(&app,"recent").await;control(&app,"fixture-hold-write").await;
    let job=Job {intent:Intent::Set {account:"owner".into(),sticker:"issued.static".into(),context:view["value"]["actionContext"].as_str().unwrap().into(),favorite:true},proof:None,guard:None,deadline:tokio::time::Instant::now()+Duration::from_secs(5)};
    let caller={let service=app.pinned.clone();tokio::spawn(async move{service.admit(crate::pinned::Job::StickerFavorite(Box::new(job))).await})};wait_for(||calls(&app,"stickers.set_favorite")==1).await;
    tokio::time::timeout(Duration::from_secs(10),async {while !trace(&app).iter().any(|row|row.get("cancel").is_some()) {tokio::task::yield_now().await;}}).await.expect("whole deadline cancellation");
    assert!(!caller.is_finished());assert_eq!(app.pinned.slots.available_permits(),3);assert_eq!(lock(&app.pinned.sticker_favorites).writing.len(),1);control(&app,"fixture-release").await;
    let failure=step("actual timed Host settlement",caller).await.unwrap().unwrap_err();failed(&failure.reply(),true);wait_for(||app.pinned.slots.available_permits()==4).await;assert!(lock(&app.pinned.sticker_favorites).writing.is_empty());app.shutdown().await;
}

#[cfg(target_os="linux")]
mod thumbnail_tests {
    include!(concat!(env!("CARGO_MANIFEST_DIR"),"/src/sticker_favorites_tests/thumbnail_tests.rs"));
}

#[cfg(target_os="linux")]
#[path="sticker_favorites_tests/clip_tests.rs"]
mod clip_tests;
