//! Genuine original proof -> Host clip path -> held account FD -> shared session.
use super::*;
use std::os::unix::fs::PermissionsExt;
fn bytes()->Vec<u8> {crate::cached_media::sticker_clip_test_bytes()}
async fn seeded()->(PathBuf,Arc<App>,Value) {
    let (root,app)=fixture("good").await;let cache=app.core.host().config().cache_dir("owner");std::fs::create_dir_all(&cache).unwrap();let path=cache.join("clip.webm");std::fs::write(&path,bytes()).unwrap();std::fs::set_permissions(path,std::fs::Permissions::from_mode(0o600)).unwrap();
    let view=list(&app,"recent").await;assert_eq!(view["ok"],true,"{view}");(root,app,view)
}
async fn open(app:&App,view:&Value,id:&str)->Value {call(app,"openStickerClip",json!({"accountId":"owner","stickerId":id,"clipContext":view["value"]["clipContext"]})).await}
fn pending(app:Arc<App>,view:Value)->JoinHandle<Value> {tokio::spawn(async move{open(&app,&view,"issued.video").await})}
fn session(value:&Value)->String {assert_eq!(value["ok"],true,"{value}");value["value"]["sessionId"].as_str().unwrap().into()}
async fn read(app:&App,id:&str)->crate::CachedMediaResponse {app.cached_media_response(crate::CachedMediaRequest {session_id:id.into(),range:None,head:false}).await}
async fn close(app:&App,id:&str) {assert_eq!(call(app,"closeCachedMedia",json!({"sessionId":id})).await["ok"],true);}
fn media_checkpoint(app:&App,phase:&'static str)->Checkpoint {let gate=Arc::new(Gate::default());let held=gate.clone();app.cached_media.test_checkpoint(Some(Arc::new(move|at|if at==phase {held.hold();})));Checkpoint {gate}}
#[test]
fn exact_clip_wire_requires_own_nonnullable_token_without_paths() {
    for params in [json!({"accountId":"owner","stickerId":"id"}),json!({"accountId":"owner","stickerId":"id","clipContext":null}),json!({"accountId":"owner","stickerId":"id","clipContext":"proof","path":"/no"}),json!({"accountId":"owner","stickerId":"id","previewContext":"proof"})] {assert!(serde_json::from_value::<crate::wire::Request>(json!({"method":"openStickerClip","params":params})).is_err());}
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn video_only_original_purpose_and_known_self_refuse_before_native_io() {
    let (_root,app,view)=seeded().await;assert_eq!(view["value"].as_object().unwrap().len(),9);
    let token=view["value"]["clipContext"].as_str().unwrap();let issued=lock(&app.pinned.sticker_favorites).clip_entries.get(token).unwrap().issued.clone();assert_eq!(issued.len(),1);assert_eq!(issued["issued.video"].format,StickerFormat::Video);
    for id in ["issued.static","issued.animated","foreign"] {failed(&open(&app,&view,id).await,false);}
    for key in ["previewContext","actionContext","sendContext","choicePackContext"] {let mut wrong=view.clone();wrong["value"]["clipContext"]=view["value"][key].clone();failed(&open(&app,&wrong,"issued.video").await,false);}
    assert_eq!(calls(&app,"stickers.clip"),0);let favorites=list(&app,"favorites").await;assert!(favorites["value"]["clipContext"].is_null());app.shutdown().await;
    for mode in ["unknown-self","empty","no-play"] {let (_root,app)=fixture(mode).await;let view=list(&app,"recent").await;assert!(view["value"]["clipContext"].is_null());assert_eq!(calls(&app,"stickers.clip"),0);app.shutdown().await;}
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn real_clip_fd_has_exact_video_descriptor_no_history_and_shared_two_session_limit() {
    let (_root,app,view)=seeded().await;let before=snapshot(&app).await;
    let value=open(&app,&view,"issued.video").await;let first=session(&value);assert_eq!(value["value"].as_object().unwrap().len(),4);assert_eq!(value["value"]["kind"],"video");assert_eq!(value["value"]["mime"],"video/webm");assert_eq!(value["value"]["byteLength"],bytes().len().to_string());assert_eq!(read(&app,&first).await.body,bytes());assert!(!value.to_string().contains("clip.webm"));
    let cache=app.core.host().config().cache_dir("owner");let png=include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"),"/../../app/src-tauri/icons/icon.png"));std::fs::write(cache.join("thumbnail.png"),png).unwrap();std::fs::set_permissions(cache.join("thumbnail.png"),std::fs::Permissions::from_mode(0o600)).unwrap();
    let thumb=call(&app,"openStickerThumbnail",json!({"accountId":"owner","stickerId":"issued.static","previewContext":view["value"]["previewContext"]})).await;let thumb=session(&thumb);
    failed(&open(&app,&view,"issued.video").await,false);assert_eq!(read(&app,&first).await.status,200);assert_eq!(read(&app,&thumb).await.status,200);close(&app,&thumb).await;close(&app,&first).await;
    let reused=session(&open(&app,&view,"issued.video").await);close(&app,&reused).await;assert_eq!(snapshot(&app).await,before);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn clip_registry_is_independent_fixed_128_without_live_eviction_and_no_ttl_renewal() {
    let (_root,app,first)=seeded().await;let token=first["value"]["clipContext"].as_str().unwrap();let expires=lock(&app.pinned.sticker_favorites).clip_entries.get(token).unwrap().expires;
    for _ in 1..128 {assert!(list(&app,"recent").await["value"]["clipContext"].is_string());}
    let full=list(&app,"recent").await;assert!(full["value"]["clipContext"].is_null());
    {let mut controls=lock(&app.pinned.sticker_favorites);assert_eq!(controls.clip_entries.len(),128);assert_eq!(controls.clip_entries.get(token).unwrap().expires,expires);controls.entries.clear();controls.preview_entries.clear();}
    let independent=list(&app,"recent").await;assert!(independent["value"]["clipContext"].is_null());assert!(independent["value"]["actionContext"].is_string());assert!(independent["value"]["previewContext"].is_string());
    lock(&app.pinned.sticker_favorites).clip_entries.get_mut(token).unwrap().expires=Instant::now()-Duration::from_secs(1);failed(&open(&app,&first,"issued.video").await,false);assert_eq!(calls(&app,"stickers.clip"),0);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_clip_fd_rejects_bad_container_oversize_and_replaced_inode() {
    for change in ["container","size","replace","mode"] {let (_root,app,view)=seeded().await;let path=app.core.host().config().cache_dir("owner").join("clip.webm");
        match change {"container"=>std::fs::write(&path,b"not webm").unwrap(),"size"=>std::fs::OpenOptions::new().write(true).open(&path).unwrap().set_len(8*1024*1024+1).unwrap(),_=>{}}
        if matches!(change,"container"|"size") {failed(&open(&app,&view,"issued.video").await,false);}else{let id=session(&open(&app,&view,"issued.video").await);if change=="replace" {let other=path.with_file_name("replacement.webm");std::fs::write(&other,bytes()).unwrap();std::fs::rename(other,path).unwrap();}else{std::fs::set_permissions(path,std::fs::Permissions::from_mode(0o400)).unwrap();}assert_ne!(read(&app,&id).await.status,200);close(&app,&id).await;}
        app.shutdown().await;
    }
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_held_file_validation_and_descriptor_adoption_keep_source_expiry() {
    for phase in ["clip_chunk","clip_opened"] {let (_root,app,view)=seeded().await;let context=view["value"]["clipContext"].as_str().unwrap();let expires=Instant::now()+Duration::from_secs(3);lock(&app.pinned.sticker_favorites).clip_entries.get_mut(context).unwrap().expires=expires;
        let gate=media_checkpoint(&app,phase);let caller=pending(app.clone(),view);gate.reached().await;assert!(app.core.bind_data_directory_lock(&app._lock).is_err());
        tokio::time::sleep_until(tokio::time::Instant::from_std(expires)+Duration::from_millis(20)).await;gate.release();failed(&step("expired actual clip",caller).await.unwrap(),false);
        app.cached_media.test_checkpoint(None);wait_for(||app.pinned.slots.available_permits()==4).await;let fresh=list(&app,"recent").await;let first=session(&open(&app,&fresh,"issued.video").await);let second=session(&open(&app,&fresh,"issued.video").await);close(&app,&first).await;close(&app,&second).await;app.shutdown().await;
    }
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_clip_waiter_loss_holds_shared_metadata_then_closes_undelivered_session() {
    let (_root,app,view)=seeded().await;control(&app,"fixture-hold-clips").await;let caller=pending(app.clone(),view.clone());wait_for(||calls(&app,"stickers.clip")==1).await;caller.abort();let _=caller.await;assert_eq!(app.pinned.slots.available_permits(),3);
    control(&app,"fixture-hold-lists").await;let mut readers=Vec::new();for _ in 0..3 {readers.push(pending_list(app.clone(),"recent"));}wait_for(||calls(&app,"stickers.recent")==4).await;assert_eq!(app.pinned.slots.available_permits(),0);failed(&open(&app,&view,"issued.video").await,false);assert_eq!(calls(&app,"stickers.clip"),1);
    for reader in readers {reader.abort();let _=reader.await;}control(&app,"fixture-release").await;wait_for(||app.pinned.slots.available_permits()==4).await;app.cached_media.test_checkpoint(None);let fresh=list(&app,"recent").await;let first=session(&open(&app,&fresh,"issued.video").await);let second=session(&open(&app,&fresh,"issued.video").await);close(&app,&first).await;close(&app,&second).await;app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn original_self_and_scope_revoke_pending_actual_clip_and_open_session() {
    let (_root,app,view)=seeded().await;let gate=checkpoint(&app,"sticker_clip_reply",1);let caller=pending(app.clone(),view.clone());gate.reached().await;control(&app,"fixture-new-self").await;wait_for(||me(&app.pinned,"stickers_fixture","owner").as_deref()==Some("replacement-self")).await;gate.release();failed(&step("changed clip self",caller).await.unwrap(),false);clear(&app);wait_for(||app.pinned.slots.available_permits()==4).await;app.shutdown().await;
    let (_root,app,view)=seeded().await;let id=session(&open(&app,&view,"issued.video").await);assert_eq!(set(&app,&view["value"]["actionContext"],"issued.static",true).await["ok"],true);assert_ne!(read(&app,&id).await.status,200);failed(&open(&app,&view,"issued.video").await,false);close(&app,&id).await;app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn held_actual_clip_fd_keeps_original_binding_until_owner_removal_drains() {
    let (_root,app,view)=seeded().await;let owner=app.core.accounts().storage_observation_for("owner").await.unwrap();let gate=media_checkpoint(&app,"clip_chunk");let caller=pending(app.clone(),view);gate.reached().await;caller.abort();let _=caller.await;
    let removing={let core=app.core.clone();tokio::spawn(async move{core.accounts().remove("owner").await})};step("actual clip owner revoke",owner.revocation().cancelled()).await;assert!(!removing.is_finished());assert_eq!(app.pinned.slots.available_permits(),3);assert!(app.core.bind_data_directory_lock(&app._lock).is_err());gate.release();step("actual clip FD drain",removing).await.unwrap().unwrap();app.cached_media.test_checkpoint(None);wait_for(||app.pinned.slots.available_permits()==4).await;app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn adopted_clip_uses_existing_session_lifetime_after_source_proof_expires() {
    let (_root,app,view)=seeded().await;let token=view["value"]["clipContext"].as_str().unwrap();let expires=Instant::now()+Duration::from_secs(3);lock(&app.pinned.sticker_favorites).clip_entries.get_mut(token).unwrap().expires=expires;
    let id=session(&open(&app,&view,"issued.video").await);tokio::time::sleep_until(tokio::time::Instant::from_std(expires)+Duration::from_millis(20)).await;assert_eq!(read(&app,&id).await.body,bytes());failed(&open(&app,&view,"issued.video").await,false);close(&app,&id).await;assert_eq!(read(&app,&id).await.status,404);app.shutdown().await;
}
