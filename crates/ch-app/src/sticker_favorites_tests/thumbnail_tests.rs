// Genuine issued purpose proofs, actual Host PathResult and original account FD.
use super::*;
use std::os::unix::fs::PermissionsExt;
const PNG:&[u8]=include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"),"/../../app/src-tauri/icons/icon.png"));
async fn seeded(mode:&str)->(PathBuf,Arc<App>,Value) {
    let (root,app)=fixture(mode).await;let cache=app.core.host().config().cache_dir("owner");std::fs::create_dir_all(&cache).unwrap();std::fs::write(cache.join("thumbnail.png"),PNG).unwrap();std::fs::set_permissions(cache.join("thumbnail.png"),std::fs::Permissions::from_mode(0o600)).unwrap();
    let view=list(&app,if mode=="favorite-only" {"favorites"}else{"recent"}).await;assert_eq!(view["ok"],true,"{view}");(root,app,view)
}
async fn open(app:&App,view:&Value,id:&str)->Value {call(app,"openStickerThumbnail",json!({"accountId":"owner","stickerId":id,"previewContext":view["value"]["previewContext"]})).await}
async fn close(app:&App,id:&str)->Value {call(app,"closeCachedMedia",json!({"sessionId":id})).await}
async fn read(app:&App,id:&str)->crate::CachedMediaResponse {app.cached_media_response(crate::CachedMediaRequest {session_id:id.into(),range:None,head:false}).await}
fn session(value:&Value)->String {assert_eq!(value["ok"],true,"{value}");value["value"]["sessionId"].as_str().unwrap().into()}
fn pending_thumb(app:Arc<App>,view:Value)->JoinHandle<Value> {tokio::spawn(async move{open(&app,&view,"issued.static").await})}
fn media_checkpoint(app:&App,phase:&'static str)->Checkpoint {
    let gate=Arc::new(Gate::default());let held=gate.clone();app.cached_media.test_checkpoint(Some(Arc::new(move|at|if at==phase {held.hold();})));Checkpoint {gate}
}
#[test]
fn exact_thumbnail_wire_requires_separate_nonnullable_purpose_token_and_no_paths() {
    for params in [json!({"accountId":"owner","stickerId":"issued"}),json!({"accountId":"owner","stickerId":"issued","previewContext":null}),json!({"accountId":"owner","stickerId":"issued","previewContext":"proof","path":"/no"}),json!({"accountId":"owner","stickerId":"issued","previewContext":"proof","actionContext":"wrong"})] {assert!(serde_json::from_value::<crate::wire::Request>(json!({"method":"openStickerThumbnail","params":params})).is_err());}
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn six_field_null_independence_base_cap_and_unknown_original_self_are_exact() {
    for mode in ["good","recent-only","favorite-only","unknown-self","empty"] {let (_root,app,view)=seeded(mode).await;assert_eq!(view["value"].as_object().unwrap().len(),8);
        for row in view["value"]["items"].as_array().unwrap() {assert_eq!(row.as_object().unwrap().len(),5);}
        assert_eq!(view["value"]["previewContext"].is_string(),matches!(mode,"good"|"recent-only"),"{mode}");assert_eq!(view["value"]["actionContext"].is_string(),matches!(mode,"good"|"favorite-only"),"{mode}");assert_eq!(calls(&app,"stickers.thumb"),0);app.shutdown().await;
    }
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_static_thumbnail_is_reusable_and_uses_no_history_or_database_media_rows() {
    let (_root,app,view)=seeded("recent-only").await;let before=snapshot(&app).await;assert!(view["value"]["actionContext"].is_null());
    let first=open(&app,&view,"issued.static").await;let id=session(&first);assert_eq!(first["value"].as_object().unwrap().len(),4);assert_eq!(first["value"]["kind"],"image");assert_eq!(first["value"]["mime"],"image/png");assert_eq!(first["value"]["byteLength"],PNG.len().to_string());assert_eq!(read(&app,&id).await.body,PNG);
    close(&app,&id).await;assert_eq!(read(&app,&id).await.status,404);let second=session(&open(&app,&view,"issued.animated").await);assert_ne!(id,second);assert_eq!(read(&app,&second).await.status,200);close(&app,&second).await;
    assert_eq!(calls(&app,"stickers.thumb"),2);assert_eq!(calls(&app,"stickers.set_favorite"),0);assert_eq!(snapshot(&app).await,before);assert!(!first.to_string().contains("thumbnail.png"));app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn purpose_confusion_foreign_ids_hidden_prefix_and_expiry_refuse_before_native_io() {
    let (_root,app,view)=seeded("good").await;
    let mut wrong=view.clone();wrong["value"]["previewContext"]=view["value"]["actionContext"].clone();failed(&open(&app,&wrong,"issued.static").await,false);
    failed(&set(&app,&view["value"]["previewContext"],"issued.static",true).await,false);failed(&open(&app,&view,"foreign").await,false);assert_eq!(calls(&app,"stickers.thumb"),0);assert_eq!(calls(&app,"stickers.set_favorite"),0);
    let token=view["value"]["previewContext"].as_str().unwrap();lock(&app.pinned.sticker_favorites).preview_entries.get_mut(token).unwrap().expires=Instant::now()-Duration::from_secs(1);failed(&open(&app,&view,"issued.static").await,false);assert_eq!(calls(&app,"stickers.thumb"),0);app.shutdown().await;
    let (_root,app,view)=seeded("prefix").await;failed(&open(&app,&view,"issued.200").await,false);assert_eq!(calls(&app,"stickers.thumb"),0);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn private_path_results_and_real_fd_size_type_root_symlink_inode_and_mode_invariants_are_checked() {
    for mode in ["thumb-missing","thumb-malformed","thumb-foreign"] {let (_root,app,view)=seeded(mode).await;
        if mode=="thumb-foreign" {let outside=app.core.host().config().cache_dir("owner").parent().unwrap().join("outside.png");std::fs::write(outside,PNG).unwrap();}
        failed(&open(&app,&view,"issued.static").await,false);assert_eq!(calls(&app,"stickers.thumb"),1);app.shutdown().await;
    }
    for change in ["symlink","hardlink","empty","size","container","replace","mode"] {let (_root,app,view)=seeded("good").await;let file=app.core.host().config().cache_dir("owner").join("thumbnail.png");
        match change {"symlink"=>{let target=file.with_file_name("real.png");std::fs::rename(&file,&target).unwrap();std::os::unix::fs::symlink(target,&file).unwrap();},"hardlink"=>std::fs::hard_link(&file,file.with_file_name("link.png")).unwrap(),"empty"=>std::fs::write(&file,[]).unwrap(),"size"=>std::fs::OpenOptions::new().write(true).open(&file).unwrap().set_len(2*1024*1024+1).unwrap(),"container"=>std::fs::write(&file,b"not an image").unwrap(),_=>{}}
        if matches!(change,"replace"|"mode") {let id=session(&open(&app,&view,"issued.static").await);
            if change=="replace" {let replacement=file.with_file_name("replacement.png");std::fs::write(&replacement,PNG).unwrap();std::fs::rename(replacement,&file).unwrap();}else{std::fs::set_permissions(&file,std::fs::Permissions::from_mode(0o400)).unwrap();}
            assert_ne!(read(&app,&id).await.status,200);close(&app,&id).await;
        }else{failed(&open(&app,&view,"issued.static").await,false);}
        app.shutdown().await;
    }
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn independent_registry_capacity_and_fixed_lifetime_do_not_borrow_favorite_authority() {
    let (_root,app,first)=seeded("good").await;for _ in 1..128 {assert!(list(&app,"recent").await["value"]["previewContext"].is_string());}
    let token=first["value"]["previewContext"].as_str().unwrap();let expiry=lock(&app.pinned.sticker_favorites).preview_entries.get(token).unwrap().expires;
    let full=list(&app,"recent").await;assert!(full["value"]["previewContext"].is_null());assert_eq!(lock(&app.pinned.sticker_favorites).preview_entries.len(),128);assert_eq!(lock(&app.pinned.sticker_favorites).preview_entries.get(token).unwrap().expires,expiry);
    let favorite_proofs=lock(&app.pinned.sticker_favorites).entries.clone();
    lock(&app.pinned.sticker_favorites).entries.clear();let favorite_only=list(&app,"recent").await;assert!(favorite_only["value"]["actionContext"].is_string());assert!(favorite_only["value"]["previewContext"].is_null());
    {let mut controls=lock(&app.pinned.sticker_favorites);controls.preview_entries.clear();controls.entries=favorite_proofs;}
    let preview_only=list(&app,"recent").await;assert!(preview_only["value"]["actionContext"].is_null());assert!(preview_only["value"]["previewContext"].is_string());app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn thumbnail_and_real_history_viewer_share_the_same_two_sessions_without_eviction() {
    let (_root,app,view)=seeded("good").await;let path=app.core.host().config().cache_dir("owner").join("thumbnail.png");
    app.core.ingest().with_ingest(move|ing|->ch_db::Result<()> {let tx=ing.db().transaction()?;let chat=ch_db::conversation_rowid(&tx,"owner","unchanged-chat")?.unwrap();let mut row=ch_db::get_message(&tx,chat,"unchanged-message")?.unwrap();row.media=Some(serde_json::from_value(json!({"kind":"photo","path":path})).unwrap());ch_db::update_message(&tx,&row)?;tx.commit()?;Ok(())}).await.unwrap().unwrap();
    let thread=json!({"accountId":"owner","chatId":"unchanged-chat","topicId":null});let history=call(&app,"history",json!({"thread":thread,"window":{"kind":"latest"},"limit":32})).await;assert_eq!(history["ok"],true);let row=&history["value"]["items"][0]["message"];
    let original=call(&app,"openCachedMedia",json!({"thread":thread,"selection":{"messageId":row["messageId"],"rowKey":row["rowKey"],"ownerContext":history["value"]["ownerContext"]}})).await;let original=session(&original);
    let thumb=session(&open(&app,&view,"issued.static").await);failed(&open(&app,&view,"issued.animated").await,false);assert_eq!(read(&app,&original).await.status,200);assert_eq!(read(&app,&thumb).await.status,200);close(&app,&original).await;close(&app,&thumb).await;app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn favorite_admission_revokes_original_preview_proof_and_open_session_without_turning_it_into_a_write_token() {
    let (_root,app,view)=seeded("good").await;let id=session(&open(&app,&view,"issued.static").await);assert_eq!(set(&app,&view["value"]["actionContext"],"issued.static",true).await["ok"],true);
    assert_ne!(read(&app,&id).await.status,200);failed(&open(&app,&view,"issued.static").await,false);assert_eq!(calls(&app,"stickers.set_favorite"),1);assert_eq!(calls(&app,"stickers.thumb"),1);close(&app,&id).await;
    let fresh=list(&app,"recent").await;let new=session(&open(&app,&fresh,"issued.static").await);close(&app,&new).await;app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_lost_thumb_caller_holds_shared_metadata_admission_then_closes_undelivered_session() {
    let (_root,app,view)=seeded("good").await;control(&app,"fixture-hold-thumbs").await;let thumb=pending_thumb(app.clone(),view.clone());wait_for(||calls(&app,"stickers.thumb")==1).await;thumb.abort();let _=thumb.await;assert_eq!(app.pinned.slots.available_permits(),3);
    control(&app,"fixture-hold-lists").await;let mut readers=Vec::new();for _ in 0..3 {readers.push(pending_list(app.clone(),"recent"));}wait_for(||calls(&app,"stickers.recent")==4).await;assert_eq!(app.pinned.slots.available_permits(),0);
    failed(&open(&app,&view,"issued.static").await,false);assert_eq!(calls(&app,"stickers.thumb"),1);for reader in readers {reader.abort();let _=reader.await;}control(&app,"fixture-release").await;wait_for(||app.pinned.slots.available_permits()==4).await;
    let first=session(&open(&app,&view,"issued.static").await);let second=session(&open(&app,&view,"issued.animated").await);close(&app,&first).await;close(&app,&second).await;app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn held_real_file_read_rechecks_actual_proof_expiry_and_leaks_no_session() {
    let (_root,app,view)=seeded("good").await;let context=view["value"]["previewContext"].as_str().unwrap();let expires=Instant::now()+Duration::from_secs(3);lock(&app.pinned.sticker_favorites).preview_entries.get_mut(context).unwrap().expires=expires;
    let gate=media_checkpoint(&app,"thumbnail_chunk");let caller=pending_thumb(app.clone(),view);gate.reached().await;assert!(app.core.bind_data_directory_lock(&app._lock).is_err(),"real anchored cache reader holds negative source accounting");
    wait_for(||Instant::now()>=expires).await;gate.release();failed(&caller.await.unwrap(),false);app.cached_media.test_checkpoint(None);wait_for(||app.pinned.slots.available_permits()==4).await;
    let fresh=list(&app,"recent").await;let first=session(&open(&app,&fresh,"issued.static").await);let second=session(&open(&app,&fresh,"issued.animated").await);close(&app,&first).await;close(&app,&second).await;app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn held_real_file_read_keeps_original_binding_after_caller_loss_and_owner_revocation() {
    let (_root,app,view)=seeded("good").await;let owner=app.core.accounts().storage_observation_for("owner").await.unwrap();let gate=media_checkpoint(&app,"thumbnail_chunk");let caller=pending_thumb(app.clone(),view);gate.reached().await;caller.abort();let _=caller.await;
    let removing={let core=app.core.clone();tokio::spawn(async move{core.accounts().remove("owner").await})};step("actual thumbnail owner revoke",owner.revocation().cancelled()).await;assert!(!removing.is_finished());assert_eq!(app.pinned.slots.available_permits(),3);gate.release();step("actual thumbnail FD drain",removing).await.unwrap().unwrap();app.cached_media.test_checkpoint(None);wait_for(||app.pinned.slots.available_permits()==4).await;app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn original_native_thumb_reply_rechecks_self_run_and_actual_caps_arc_before_any_descriptor() {
    for change in ["self","run","caps"] {let (_root,app,view)=seeded("good").await;let gate=checkpoint(&app,"sticker_thumbnail_reply",1);let caller=pending_thumb(app.clone(),view);gate.reached().await;
        match change {"self"=>{control(&app,"fixture-new-self").await;wait_for(||me(&app.pinned,"stickers_fixture","owner").as_deref()==Some("replacement-self")).await;},"run"=>{app.core.host().stop_account("stickers_fixture","owner").await.unwrap();app.core.accounts().start("owner").await.unwrap();},_=>{let caps=app.core.host().plugin_state("stickers_fixture").and_then(|state|state.capabilities().cloned()).unwrap();app.core.host().restart_plugin("stickers_fixture").await.unwrap();wait_for(||app.core.host().plugin_state("stickers_fixture").and_then(|state|state.capabilities().cloned()).is_some_and(|current|!Arc::ptr_eq(&caps,&current))).await;}}
        gate.release();failed(&caller.await.unwrap(),false);clear(&app);assert_eq!(calls(&app,"stickers.thumb"),1);assert_eq!(calls(&app,"stickers.set_favorite"),0);app.shutdown().await;
    }
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn equal_birth_recreated_owner_cannot_adopt_original_path_or_recapture_current_preview() {
    let (_root,app,view)=seeded("good").await;let old=app.core.accounts().storage_observation_for("owner").await.unwrap();let birth=old.owner().created_at;let gate=checkpoint(&app,"sticker_thumbnail_reply",1);let caller=pending_thumb(app.clone(),view);gate.reached().await;
    step("remove original",app.core.accounts().remove("owner")).await.unwrap();let mut status=app.core.subscribe();app.core.accounts().add(NewAccount::new("stickers_fixture").id("owner")).await.unwrap();
    step("replacement committed status",async {loop {if let ch_core::runtime::CoreChange::Ingested {applied,..}=status.recv().await.unwrap()&&applied.account_id=="owner"&&applied.changes.iter().any(|change|matches!(change,ch_core::ingest::Change::AccountStatus {state,me,..} if state=="connected"&&me.as_deref()==Some("self"))) {break;}}}).await;
    app.core.ingest().with_ingest(move|ing|ing.db().conn().execute("UPDATE account SET created_at=?1 WHERE account_id='owner'",[birth]).unwrap()).await.unwrap();let replacement=app.core.accounts().storage_observation_for("owner").await.unwrap();assert_eq!(replacement.owner().created_at,old.owner().created_at);assert_ne!(replacement,old);
    let cache=app.core.host().config().cache_dir("owner");std::fs::create_dir_all(&cache).unwrap();std::fs::write(cache.join("thumbnail.png"),PNG).unwrap();gate.release();failed(&caller.await.unwrap(),false);clear(&app);
    let fresh=list(&app,"recent").await;let id=session(&open(&app,&fresh,"issued.static").await);assert_eq!(read(&app,&id).await.status,200);close(&app,&id).await;app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_held_thumb_and_lost_shutdown_waiter_retain_directory_until_native_settlement() {
    let (root,app,view)=seeded("good").await;let demo=app._demo.clone();control(&app,"fixture-hold-thumbs").await;let caller=pending_thumb(app.clone(),view);wait_for(||calls(&app,"stickers.thumb")==1).await;caller.abort();let _=caller.await;
    let closing={let app=app.clone();tokio::spawn(async move{app.shutdown().await})};wait_for(||trace(&app).iter().any(|row|row.get("cancel").is_some())).await;assert!(!closing.is_finished());closing.abort();let _=closing.await;assert_eq!(app.pinned.slots.available_permits(),3);assert!(App::open(config(&root),None).await.is_err());control(&app,"fixture-release").await;
    step("actual thumbnail shutdown",app.shutdown()).await;assert_eq!(app.pinned.slots.available_permits(),4);drop(app);let reopened=App::open(config(&root),None).await.unwrap();reopened.shutdown().await;drop(reopened);drop(demo);
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn opaque_native_catalog_reconnect_refuses_old_preview_without_lookup_or_retry() {
    let (_root,app,view)=seeded("good").await;control(&app,"fixture-native-reconnect").await;let denied=open(&app,&view,"issued.static").await;failed(&denied,false);assert_eq!(denied["error"]["code"],"not_found");assert_eq!(calls(&app,"stickers.thumb"),1);assert_eq!(calls(&app,"stickers.recent"),1);
    let fresh=list(&app,"recent").await;let id=session(&open(&app,&fresh,"reissued.static").await);assert_eq!(read(&app,&id).await.status,200);close(&app,&id).await;app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn favorite_admission_during_actual_file_read_prevents_late_session_adoption() {
    let (_root,app,view)=seeded("good").await;let gate=media_checkpoint(&app,"thumbnail_chunk");let caller=pending_thumb(app.clone(),view.clone());gate.reached().await;
    assert_eq!(set(&app,&view["value"]["actionContext"],"issued.static",true).await["ok"],true);gate.release();failed(&caller.await.unwrap(),false);app.cached_media.test_checkpoint(None);wait_for(||app.pinned.slots.available_permits()==4).await;
    let fresh=list(&app,"recent").await;let id=session(&open(&app,&fresh,"issued.static").await);close(&app,&id).await;app.shutdown().await;
}
