//! Actual isolated cache files, original Accounts leases and finite reader jobs.
use super::*;
use std::sync::{Condvar,atomic::{AtomicUsize,Ordering}};
const PNG:&[u8]=&[137,80,78,71,13,10,26,10,0,0,0,13,73,72,68,82,0,0,0,1,0,0,0,1,8,4,0,0,0,181,28,12,2,0,0,0,11,73,68,65,84,120,218,99,252,255,31,0,3,3,2,0,239,162,167,91,0,0,0,0,73,69,78,68,174,66,96,130];
async fn fixture()->(Arc<App>,Value) {let (app,mut selections)=fixtures::build(&[("image",PNG)]).await.unwrap();(Arc::new(app),selections.remove(0))}
async fn open(app:&App,params:&Value)->Value {app.request(json!({"method":"openCachedMedia","params":params})).await}
async fn close(app:&App,id:&str)->Value {app.request(json!({"method":"closeCachedMedia","params":{"sessionId":id}})).await}
async fn bytes(app:&App,id:&str,range:Option<&str>,head:bool)->CachedMediaResponse {app.cached_media_response(CachedMediaRequest {session_id:id.into(),range:range.map(str::to_owned),head}).await}
fn id(value:&Value)->String {assert_eq!(value["ok"],true,"{value}");value["value"]["sessionId"].as_str().unwrap_or_else(|| panic!("missing session ID: {value}")).to_owned()}
fn phase_id(value:&Value,phase:&str)->String {assert_eq!(value["ok"],true,"{phase}: {value}");id(value)}
async fn wait_for(mut ready:impl FnMut()->bool) {tokio::time::timeout(Duration::from_secs(5),async {while !ready() {tokio::time::sleep(Duration::from_millis(5)).await;}}).await.unwrap();}
async fn footprint(app:&App)->Vec<i64> {app.read(|db| {let mut rows=Vec::new();for table in ["message","message_version","media_file","outbox"] {rows.push(db.conn().query_row(&format!("SELECT count(*) FROM {table}"),[],|row|row.get(0)).map_err(ch_db::Error::from)?);}rows.push(db.conn().query_row("SELECT total_changes()",[],|row|row.get(0)).map_err(ch_db::Error::from)?);Ok(rows)}).await.unwrap()}
#[derive(Default)] struct Gate {count:AtomicUsize,open:Mutex<bool>,wake:Condvar}
impl Gate {
    fn hold(&self) {self.count.fetch_add(1,Ordering::SeqCst);let mut open=lock(&self.open);while !*open {open=self.wake.wait(open).unwrap_or_else(std::sync::PoisonError::into_inner);}}
    fn release(&self) {*lock(&self.open)=true;self.wake.notify_all();}
    async fn reached(&self,count:usize) {wait_for(||self.count.load(Ordering::SeqCst)>=count).await;}
}
struct Checkpoint {gate:Arc<Gate>}
impl std::ops::Deref for Checkpoint {type Target=Gate;fn deref(&self)->&Gate {&self.gate}}
impl Drop for Checkpoint {fn drop(&mut self) {self.gate.release();}}
fn checkpoint(app:&App,phase:&'static str)->Checkpoint {let gate=Arc::new(Gate::default());let held=gate.clone();*lock(&app.cached_media.checkpoint)=Some(Arc::new(move|at|if at==phase {held.hold();}));Checkpoint {gate}}
fn clear(app:&App) {*lock(&app.cached_media.checkpoint)=None;}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn genuine_cached_raster_opens_offline_disabled_and_reads_without_host_or_writes() {
    let (app,params)=fixture().await;app.core.accounts().set_enabled("owner",false).await.unwrap();
    let before=footprint(&app).await;let opened=open(&app,&params).await;let session=id(&opened);
    assert_eq!(opened["value"]["kind"],"image");assert_eq!(opened["value"]["mime"],"image/png");assert_eq!(opened["value"]["byteLength"],PNG.len().to_string());
    assert_eq!(opened["value"].as_object().unwrap().len(),5);assert!(!opened.to_string().contains("fixture-"));
    let full=bytes(&app,&session,None,false).await;assert_eq!(full.status,200);assert_eq!(full.content_length,PNG.len() as u64);assert_eq!(full.body,PNG);
    let part=bytes(&app,&session,Some("bytes=1-7"),false).await;assert_eq!(part.status,206);assert_eq!(part.body,&PNG[1..8]);assert_eq!(part.content_range,Some(format!("bytes 1-7/{}",PNG.len())));
    let head=bytes(&app,&session,Some("not a range"),true).await;assert_eq!(head.status,200);assert_eq!(head.content_length,PNG.len() as u64);assert!(head.body.is_empty());
    assert_eq!(footprint(&app).await,before);assert!(app.core.host().running_account_token("media_fixture","owner").is_none());
    assert_eq!(close(&app,&session).await["ok"],true);assert_eq!(bytes(&app,&session,None,false).await.status,404);assert_eq!(close(&app,&session).await["ok"],true);app.shutdown().await;
}

async fn gallery_request(app: &App, params: &Value) -> Value {
    let history = app.request(json!({"method":"history","params":{
        "thread":params["thread"],"window":{"kind":"latest"},"limit":32
    }})).await;
    assert_eq!(history["ok"], true, "{history}");
    let row = &history["value"]["items"][0]["message"];
    let attachment = &row["attachment"];
    assert_eq!(row["rowKey"], params["selection"]["rowKey"]);
    assert_eq!(attachment["hasSpoiler"], false);
    let mut gallery = params.clone();
    gallery["galleryFingerprint"] = json!(json!([
        row["rowKey"], row["messageId"], row["topicId"], row["direction"], row["sentAt"], row["deleted"], row["mediaKind"],
        [attachment["kind"], attachment["name"], attachment["mime"], attachment["bytes"], attachment["width"],
            attachment["height"], attachment["durationSeconds"], attachment["hasSpoiler"]]
    ]).to_string());
    gallery
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn gallery_fingerprint_checks_actual_spoiler_before_open_without_a_notification() {
    let (app, params) = fixture().await;
    let gallery = gallery_request(&app, &params).await;
    let admitted = id(&open(&app, &gallery).await);
    close(&app, &admitted).await;

    // Commit the new spoiler under the same row and account proof without
    // dispatching an account event or obtaining another History projection.
    let original_row = params["selection"]["rowKey"].as_str().unwrap().parse::<i64>().unwrap();
    app.read(move |db| {
        let chat = ch_db::conversation_rowid(db.conn(), "owner", "chat")?.unwrap();
        let mut row = ch_db::get_message(db.conn(), chat, "media-0")?.unwrap();
        assert_eq!(row.id, original_row);
        row.media.as_mut().unwrap().has_spoiler = true;
        ch_db::update_message(db.conn(), &row)?;
        assert!(ch_db::get_message(db.conn(), chat, "media-0")?.unwrap().media.unwrap().has_spoiler);
        Ok(())
    }).await.unwrap();
    let inspected = Arc::new(AtomicUsize::new(0));
    let inspections = inspected.clone();
    app.cached_media.test_checkpoint(Some(Arc::new(move |phase| {
        if phase == "history_file_open" {
            inspections.fetch_add(1, Ordering::SeqCst);
        }
    })));
    assert_eq!(open(&app, &gallery).await["error"]["code"], "conflict");
    assert_eq!(inspected.load(Ordering::SeqCst), 0);
    assert!(lock(&app.cached_media.state).entries.is_empty());

    let mut malformed = gallery;
    malformed["galleryFingerprint"] = json!(" ".repeat(32769));
    assert_eq!(open(&app, &malformed).await["error"]["code"], "invalid_request");
    assert_eq!(inspected.load(Ordering::SeqCst), 0);
    // Manual reveal/click still uses the original direct open contract.
    let direct = id(&open(&app, &params).await);
    assert_eq!(inspected.load(Ordering::SeqCst), 1);
    assert_eq!(bytes(&app, &direct, None, false).await.body, PNG);
    close(&app, &direct).await;
    clear(&app);
    app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn third_actual_session_refuses_until_descriptor_closes_and_invalid_ranges_preserve_session() {
    let (app,params)=fixture().await;
    let first=phase_id(&open(&app,&params).await,"first original session");
    let second=phase_id(&open(&app,&params).await,"second original session");
    assert_eq!(open(&app,&params).await["error"]["code"],"conflict");
    for range in ["bytes=999-","bytes=0-1,4-5","bytes=18446744073709551616-","bytes=-0","Bytes=1-2","bytes=2-1"] {
        let result=bytes(&app,&first,Some(range),false).await;assert_eq!(result.status,416,"{range}");assert_eq!(result.content_range,Some(format!("bytes */{}",PNG.len())));
    }
    assert_eq!(bytes(&app,&first,Some("bytes=-8"),false).await.body,&PNG[PNG.len()-8..]);
    assert_eq!(app.cached_media.capacity.available_permits(),0,"two genuine sessions retain their actual descriptors");
    assert_eq!(close(&app,&first).await["ok"],true);
    // A response's real worker can still own its Session Arc after publishing
    // bytes to its waiter. Close revokes it immediately; only actual final FD
    // drop releases capacity. Observe that guard, never retry an Open request.
    wait_for(||app.cached_media.capacity.available_permits()==1).await;
    let third=phase_id(&open(&app,&params).await,"third session after actual descriptor closure");
    close(&app,&second).await;close(&app,&third).await;app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn descriptor_and_original_target_changes_refuse_bytes_without_reopen() {
    for change in ["replace","inplace","truncate","media","path","sender","sent","parent","uncached","gone","deleted","scheduled","row"] {
        let (app,params)=fixture().await;let session=id(&open(&app,&params).await);let file=app.core.host().config().cache_dir("owner").join("fixture-0.bin");
        match change {
            "replace"=>{let other=file.with_file_name("replacement");std::fs::write(&other,PNG).unwrap();std::fs::rename(&other,&file).unwrap();},
            "inplace"=>{let mut content=PNG.to_vec();let last=content.len()-1;content[last]^=1;std::fs::write(&file,content).unwrap();},
            "truncate"=>{std::fs::OpenOptions::new().write(true).open(&file).unwrap().set_len(10).unwrap();},
            _=>{let change=change.to_owned();app.read(move|db| {
                let chat=ch_db::conversation_rowid(db.conn(),"owner","chat")?.unwrap();let mut row=ch_db::get_message(db.conn(),chat,"media-0")?.unwrap();
                match change.as_str() {
                    "media"=>row.media.as_mut().unwrap().title=Some("Changed".into()),
                    "path"=>row.media.as_mut().unwrap().path=Some("/does/not/authorize/a/path".into()),
                    "uncached"=>row.media.as_mut().unwrap().path=None,
                    "sender"=>row.sender_id=Some("different".into()),"sent"=>row.sent_at+=1,"deleted"=>row.deleted_at=Some(2),"scheduled"=>row.is_scheduled=true,
                    "parent"=>{db.conn().execute("UPDATE conversation SET created_at=created_at+1 WHERE id=?1",[chat]).map_err(ch_db::Error::from)?;},
                    "gone"=>{db.conn().execute("UPDATE conversation SET is_gone=1 WHERE id=?1",[chat]).map_err(ch_db::Error::from)?;},
                    // The ordinary mutable-column writer intentionally keeps
                    // birth immutable. Change the actual isolated DB identity,
                    // not an in-memory value that update_message ignores.
                    "row"=>{assert_eq!(db.conn().execute("UPDATE message SET created_at=created_at+1 WHERE id=?1",[row.id]).map_err(ch_db::Error::from)?,1);},_=>{},
                }
                if change=="row" {let actual=ch_db::get_message(db.conn(),chat,"media-0")?.unwrap();assert_eq!(actual.id,row.id);assert_eq!(actual.created_at,row.created_at+1,"birth mutation really persisted before the byte check");}
                else {ch_db::update_message(db.conn(),&row)?;}
                Ok(())
            }).await.unwrap();},
        }
        let result=bytes(&app,&session,None,false).await;assert_ne!(result.status,200,"{change}");assert_ne!(result.body.as_slice(),PNG);
        close(&app,&session).await;app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn forged_selection_and_unsafe_actual_cache_paths_never_open() {
    let (app,params)=fixture().await;
    for change in ["owner","row","scope","rawpath"] {
        let mut forged=params.clone();match change {
            "owner"=>forged["selection"]["ownerContext"]["contextToken"]=json!("0".repeat(32)),
            "row"=>forged["selection"]["rowKey"]=json!("999"),"scope"=>forged["thread"]["chatId"]=json!("foreign"),
            _=>forged["path"]=json!("/arbitrary/path"),
        }assert_eq!(open(&app,&forged).await["ok"],false,"{change}");
    }
    let cache=app.core.host().config().cache_dir("owner");let file=cache.join("fixture-0.bin");let other=cache.join("actual");std::fs::rename(&file,&other).unwrap();std::os::unix::fs::symlink(&other,&file).unwrap();
    assert_eq!(open(&app,&params).await["ok"],false);app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn held_real_range_retains_all_four_jobs_after_caller_loss_and_close() {
    let (app,params)=fixture().await;let session=id(&open(&app,&params).await);let gate=checkpoint(&app,"range_chunk");
    let mut callers=Vec::new();for _ in 0..JOBS {let app=app.clone();let session=session.clone();callers.push(tokio::spawn(async move{bytes(&app,&session,Some("bytes=0-15"),false).await}));}
    gate.reached(JOBS as usize).await;assert_eq!(bytes(&app,&session,None,false).await.status,409);
    assert!(app.core.bind_data_directory_lock(&app._lock).is_err(),"actual descriptor holds the real counted reader gate");
    for caller in callers {caller.abort();assert!(matches!(caller.await,Err(error) if error.is_cancelled()));}
    assert_eq!(close(&app,&session).await["ok"],true);
    assert_eq!(open(&app,&params).await["error"]["code"],"conflict","lost callers did not free actual four jobs");
    gate.release();clear(&app);wait_for(||app.cached_media.jobs.available_permits()==JOBS as usize).await;
    let fresh=id(&open(&app,&params).await);close(&app,&fresh).await;app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn removal_revokes_idle_session_and_waits_for_actual_lost_range_before_recreation() {
    let (app,params)=fixture().await;let session=id(&open(&app,&params).await);let original=app.core.accounts().storage_observation_for("owner").await.unwrap();
    let gate=checkpoint(&app,"range_chunk");let held={let app=app.clone();let session=session.clone();tokio::spawn(async move{bytes(&app,&session,None,false).await})};gate.reached(1).await;held.abort();assert!(matches!(held.await,Err(error) if error.is_cancelled()));
    let mut removing={let core=app.core.clone();tokio::spawn(async move{core.accounts().remove("owner").await})};
    tokio::time::timeout(Duration::from_secs(5),original.revocation().cancelled()).await.unwrap();
    assert!(tokio::time::timeout(Duration::from_millis(30),&mut removing).await.is_err(),"real account binding survives lost caller");
    gate.release();clear(&app);tokio::time::timeout(Duration::from_secs(5),removing).await.unwrap().unwrap().unwrap();
    assert_ne!(bytes(&app,&session,None,false).await.status,200);assert_eq!(open(&app,&params).await["ok"],false);
    app.core.accounts().add(ch_core::runtime::NewAccount::new("media_fixture").id("owner").no_start()).await.unwrap();
    assert_eq!(open(&app,&params).await["ok"],false,"old History owner cannot adopt new owner");app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn lost_shutdown_waiter_does_not_release_held_descriptor_or_directory() {
    let (app,params)=fixture().await;let session=id(&open(&app,&params).await);let root=app.core.data_dir().to_owned();let gate=checkpoint(&app,"range_chunk");
    let held={let app=app.clone();let session=session.clone();tokio::spawn(async move{bytes(&app,&session,None,false).await})};gate.reached(1).await;
    let caller={let app=app.clone();tokio::spawn(async move{app.shutdown().await})};wait_for(||app.cached_media.stop.is_cancelled()).await;caller.abort();assert!(matches!(caller.await,Err(error) if error.is_cancelled()));
    let next=App::open(ch_core::runtime::CoreConfig::new(&root,Arc::new(ch_core::host::MemorySecretStore::new())),None).await;assert!(next.is_err(),"must not open the live directory with another issuer");
    gate.release();clear(&app);assert_ne!(held.await.unwrap().status,200);tokio::time::timeout(Duration::from_secs(5),app.shutdown()).await.unwrap();
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn idle_expiry_and_storage_control_close_actual_sessions_without_ui_callback() {
    let (app,params)=fixture().await;let session=id(&open(&app,&params).await);
    {let state=lock(&app.cached_media.state);let source=state.entries.get(&session).unwrap();*lock(&source.last)=Instant::now()-IDLE-Duration::from_secs(1);source.wake.notify_one();}
    wait_for(||lock(&app.cached_media.state).entries.is_empty()).await;assert_eq!(bytes(&app,&session,None,false).await.status,404);
    let session=id(&open(&app,&params).await);app.core.bus().publish(CoreChange::StorageUnavailable);
    wait_for(||app.cached_media.stop.is_cancelled()).await;assert!(lock(&app.cached_media.state).entries.is_empty());assert_ne!(bytes(&app,&session,None,false).await.status,200);app.shutdown().await;
}

#[test]
fn single_range_arithmetic_caps_are_exact_and_do_not_turn_short_ranges_into_eof() {
    for malformed in ["bytes=","bytes=-0","bytes=1-0","bytes=1-2,3-4","bytes=+1-2","bytes= 1-2","bytes=18446744073709551616-","bytes=0-18446744073709551616"] {assert!(ranges::parse(Some(malformed),5).is_none(),"{malformed}");}
    assert_eq!(ranges::parse(Some("bytes=1-999"),5),Some((206,1,4,Some("bytes 1-4/5".into()))));
    assert_eq!(ranges::parse(Some("bytes=-999"),5),Some((206,0,5,Some("bytes 0-4/5".into()))));
    assert_eq!(ranges::parse(Some("bytes=1-"),FILE_LIMIT),Some((206,1,1024*1024,Some(format!("bytes 1-1048576/{FILE_LIMIT}")))));
    assert_eq!(ranges::parse(None,FILE_LIMIT),Some((200,0,FILE_LIMIT,None)));
}


#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn whole_chat_topic_message_binds_actual_topic_not_only_requested_scope() {
    for change in ["birth","gone","deleted"] {
        let (app,mut params)=fixture().await;
        app.read(|db| {
            let chat=ch_db::conversation_rowid(db.conn(),"owner","chat")?.unwrap();
            ch_db::insert_topic(db.conn(),&ch_db::types::TopicRow {conversation_id:chat,topic_id:"actual-topic".into(),title:"Literal topic".into(),created_at:1,..Default::default()})?;
            let mut row=ch_db::get_message(db.conn(),chat,"media-0")?.unwrap();row.topic_id=Some("actual-topic".into());ch_db::update_message(db.conn(),&row)?;Ok(())
        }).await.unwrap();
        let history=app.request(json!({"method":"history","params":{"thread":params["thread"],"window":{"kind":"latest"},"limit":32}})).await;
        assert_eq!(history["ok"],true,"{history}");params["selection"]["ownerContext"]=history["value"]["ownerContext"].clone();
        let session=id(&open(&app,&params).await);assert_eq!(bytes(&app,&session,None,false).await.body,PNG);
        let mut foreign=params.clone();foreign["thread"]["topicId"]=json!("different-topic");assert_eq!(open(&app,&foreign).await["ok"],false);
        let change=change.to_owned();app.read(move|db| {
            let chat=ch_db::conversation_rowid(db.conn(),"owner","chat")?.unwrap();let sql=match change.as_str() {
                "birth"=>"UPDATE topic SET created_at=created_at+1 WHERE conversation_id=?1 AND topic_id='actual-topic'",
                "gone"=>"UPDATE topic SET is_gone=1 WHERE conversation_id=?1 AND topic_id='actual-topic'",
                _=>"DELETE FROM topic WHERE conversation_id=?1 AND topic_id='actual-topic'",
            };db.conn().execute(sql,[chat]).map_err(ch_db::Error::from)?;Ok(())
        }).await.unwrap();assert_ne!(bytes(&app,&session,None,false).await.status,200);close(&app,&session).await;app.shutdown().await;
    }
}

fn wave_asset()->Vec<u8> {
    let data=[0u8;32];let mut bytes=b"RIFF".to_vec();bytes.extend((36+data.len() as u32).to_le_bytes());bytes.extend(b"WAVEfmt ");bytes.extend(16u32.to_le_bytes());
    bytes.extend(1u16.to_le_bytes());bytes.extend(1u16.to_le_bytes());bytes.extend(8000u32.to_le_bytes());bytes.extend(16000u32.to_le_bytes());bytes.extend(2u16.to_le_bytes());bytes.extend(16u16.to_le_bytes());bytes.extend(b"data");bytes.extend((data.len() as u32).to_le_bytes());bytes.extend(data);bytes
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn audio_gallery_admits_original_voice_and_music_fingerprints_and_refuses_a_kind_change() {
    let wave = wave_asset();
    let (app, params) = fixtures::build(&[("audio", &wave)]).await.unwrap();
    let selection = &params[0];
    let music = gallery_request(&app, selection).await;
    let descriptor = open(&app, &music).await;
    assert_eq!(descriptor["value"]["kind"], "audio");
    let session = id(&descriptor);
    assert_eq!(bytes(&app, &session, None, false).await.body, wave);
    close(&app, &session).await;

    app.read(|db| {
        let chat = ch_db::conversation_rowid(db.conn(), "owner", "chat")?.unwrap();
        let mut row = ch_db::get_message(db.conn(), chat, "media-0")?.unwrap();
        row.media.as_mut().unwrap().kind = serde_json::from_value(json!("voice")).unwrap();
        ch_db::update_message(db.conn(), &row)?;
        Ok(())
    }).await.unwrap();
    assert_eq!(open(&app, &music).await["error"]["code"], "conflict");
    let voice = gallery_request(&app, selection).await;
    let descriptor = open(&app, &voice).await;
    assert_eq!(descriptor["value"]["kind"], "audio");
    let session = id(&descriptor);
    assert_eq!(bytes(&app, &session, None, false).await.body, wave);
    close(&app, &session).await;
    app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_audio_video_headers_are_classified_and_real_files_read_without_decode_claims() {
    let audio=wave_asset();
    // A bounded MP4 container header tests classification/IO, not codec playback;
    // the native WebKit harness supplies actual decodable WebM separately.
    let video=b"\0\0\0\x18ftypisom\0\0\0\0isommp42\0\0\0\x08mdat";
    for (kind,body,mime) in [("audio",audio.as_slice(),"audio/wav"),("video",video.as_slice(),"video/mp4")] {
        let (app,params)=fixtures::build(&[(kind,body)]).await.unwrap();let opened=open(&app,&params[0]).await;let session=id(&opened);
        assert_eq!(opened["value"]["kind"],kind);assert_eq!(opened["value"]["mime"],mime);assert_eq!(bytes(&app,&session,None,false).await.body,body);
        close(&app,&session).await;app.shutdown().await;
    }
}

#[test]
fn header_recognition_refuses_svg_declared_mismatch_and_excessive_pixels() {
    let media=|kind:&str,mime:Option<&str>|serde_json::from_value::<Media>(json!({"kind":kind,"mime":mime})).unwrap();
    assert!(format::recognize(b"<svg xmlns='http://www.w3.org/2000/svg'/>",40,&media("photo",Some("image/png"))).is_err());
    assert!(format::recognize(PNG,PNG.len() as u64,&media("photo",Some("image/jpeg"))).is_err());
    assert!(format::recognize(PNG,PNG.len() as u64,&media("video",None)).is_err());
    let mut huge=PNG.to_vec();huge[16..20].copy_from_slice(&u32::MAX.to_be_bytes());
    assert!(format::recognize(&huge,huge.len() as u64,&media("photo",None)).is_err());
    assert!(format::recognize(&PNG[..23],23,&media("photo",None)).is_err());
    assert_eq!(format::recognize(PNG,PNG.len() as u64,&media("document",None)).unwrap().mime,"image/png");
    let wav=wave_asset();assert_eq!(format::recognize(&wav,wav.len() as u64,&media("voice",None)).unwrap().mime,"audio/wav");
    let webm=b"\x1a\x45\xdf\xa3\x87\x42\x82\x84webm\x18\x53\x80\x67\xff";
    assert_eq!(format::recognize(webm,webm.len() as u64,&media("video",None)).unwrap().mime,"video/webm");
    assert_eq!(format::recognize(webm,webm.len() as u64,&media("music",None)).unwrap().mime,"audio/webm");
    let mut wrong=webm.to_vec();wrong[8]=b'x';assert!(format::recognize(&wrong,wrong.len() as u64,&media("video",None)).is_err());
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn hard_expiry_sql_read_failure_and_late_open_loss_do_not_resurrect_sessions() {
    let (app,params)=fixture().await;let session=id(&open(&app,&params).await);
    {
        let mut state=lock(&app.cached_media.state);let source=Arc::get_mut(state.entries.get_mut(&session).unwrap()).expect("idle waiter retains no descriptor Arc");
        source.born=Instant::now()-HARD-Duration::from_secs(1);source.wake.notify_one();
    }
    wait_for(||lock(&app.cached_media.state).entries.is_empty()).await;assert_eq!(bytes(&app,&session,None,false).await.status,404);
    let session=id(&open(&app,&params).await);
    app.read(|db| {db.conn().execute_batch("ALTER TABLE message RENAME TO hidden_message").map_err(ch_db::Error::from)?;Ok(())}).await.unwrap();
    assert_ne!(bytes(&app,&session,None,false).await.status,200);wait_for(||app.cached_media.capacity.available_permits()==SESSIONS).await;
    app.read(|db| {db.conn().execute_batch("ALTER TABLE hidden_message RENAME TO message").map_err(ch_db::Error::from)?;Ok(())}).await.unwrap();
    let gate=checkpoint(&app,"opened");let caller={let app=app.clone();let params=params.clone();tokio::spawn(async move{open(&app,&params).await})};gate.reached(1).await;caller.abort();assert!(matches!(caller.await,Err(error) if error.is_cancelled()));
    assert_eq!(app.cached_media.capacity.available_permits(),SESSIONS-1,"lost open still owns actual FD reservation");gate.release();clear(&app);
    wait_for(||!lock(&app.cached_media.state).entries.is_empty()).await;
    {let state=lock(&app.cached_media.state);for source in state.entries.values() {*lock(&source.last)=Instant::now()-IDLE-Duration::from_secs(1);source.wake.notify_one();}}
    wait_for(||app.cached_media.capacity.available_permits()==SESSIONS).await;app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_file_size_and_declared_mime_limits_are_not_guessed_from_cached_metadata() {
    for change in ["empty","too-large","mime"] {
        let (app,params)=fixture().await;let file=app.core.host().config().cache_dir("owner").join("fixture-0.bin");
        if change=="mime" {app.read(|db| {let chat=ch_db::conversation_rowid(db.conn(),"owner","chat")?.unwrap();let mut row=ch_db::get_message(db.conn(),chat,"media-0")?.unwrap();row.media.as_mut().unwrap().mime=Some("image/jpeg".into());ch_db::update_message(db.conn(),&row)?;Ok(())}).await.unwrap();}
        else {std::fs::OpenOptions::new().write(true).open(&file).unwrap().set_len(if change=="empty" {0}else{FILE_LIMIT+1}).unwrap();}
        let result=open(&app,&params).await;assert_eq!(result["error"]["code"],"unsupported","{change}: {result}");assert_eq!(app.cached_media.capacity.available_permits(),SESSIONS);app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn old_open_media_generation_is_rejected_even_when_original_file_and_message_survive() {
    let (app,params)=fixture().await;
    let opened=open(&app,&params).await;let id=phase_id(&opened,"original media generation");
    let generation=opened["value"]["historyGeneration"].as_str().unwrap().to_owned();assert!(generation.ends_with(":0"));
    let copied = std::cell::Cell::new(false);
    wait_for(|| app.publish_cached_image(&id, || copied.set(true))).await;
    assert!(copied.get());
    let expected_folder = app.core.host().config().cache_dir("owner");
    wait_for(|| app.show_cached_media_folder(&id, |folder| {
        assert_eq!(folder, expected_folder.as_path());
        true
    })).await;
    app.core.ingest().with_ingest(|ingest| {ingest.db().conn().execute("UPDATE conversation_clear_state SET generation=generation+1",[]).unwrap();}).await.unwrap();
    assert!(!app.publish_cached_image(&id, || panic!("stale photo reached the clipboard")));
    assert!(!app.show_cached_media_folder(&id, |_| panic!("stale attachment reached the file manager")));
    assert_ne!(bytes(&app,&id,Some("bytes=0-7"),false).await.status,200,"actual descriptor must check its original durable generation before and after read");app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn reaction_effect_purpose_serves_only_shapes_and_rechecks_original_anchor() {
    let (app,_)=fixture().await;
    let data=br#"{"w":512,"h":512,"fr":60,"ip":0,"op":60,"layers":[{"ty":4,"ks":{},"shapes":[{"ty":"el","p":{"a":0,"k":[256,256]},"s":{"a":0,"k":[64,64]}}]}]}"#;
    let file=app.core.host().config().cache_dir("owner").join("effect.json");std::fs::write(&file,data).unwrap();
    let owner=app.core.accounts().storage_observation_for("owner").await.unwrap();
    let anchor=Arc::new(std::sync::atomic::AtomicBool::new(true));let checked=anchor.clone();
    let target=ReactionEffectTarget {owner,run:CancellationToken::new(),scope:CancellationToken::new(),check:Arc::new(||Ok(())),admission:Arc::new(||Ok(())),db_check:Arc::new(move|_|if checked.load(Ordering::SeqCst) {Ok(())}else{Err(Failure::Conflict)})};
    let opened=app.cached_media.open_reaction_effect(target,file,Arc::new(())).await.unwrap();
    let mime="application/vnd.contact-hub.reaction+json";
    assert_eq!(opened["kind"],"animation");assert_eq!(opened["mime"],mime);assert_eq!(opened.as_object().unwrap().len(),4);
    let token=opened["sessionId"].as_str().unwrap();let response=bytes(&app,token,None,false).await;
    assert_eq!(response.status,200);assert_eq!(response.body,data);assert_eq!(response.content_type,mime);
    anchor.store(false,Ordering::SeqCst);
    let refused=bytes(&app,token,None,false).await;assert_eq!(refused.status,409);assert_ne!(refused.body,data);
    app.cached_media.close_session(token).unwrap();assert_eq!(bytes(&app,token,None,false).await.status,404);app.shutdown().await;
}

async fn thumbnail_fixture() -> (Arc<App>, Value) {
    let (app, _) = fixture().await;
    app.core.ingest().with_ingest(|ingest| {
        let event = ch_protocol::Event::from_params("folders.synced", json!({
            "account_id":"owner", "folders":[{"id":"fixtures","title":"Local fixture","chat_ids":["chat"]}]
        })).unwrap().unwrap();
        ingest.apply("media_fixture", event).unwrap();
    }).await.unwrap();
    app.read(|db| {
        let chat = ch_db::conversation_rowid(db.conn(), "owner", "chat")?.unwrap();
        ch_db::set_conversation_last_message(db.conn(), chat, Some(1), Some("photo"), None)?;
        Ok(())
    }).await.unwrap();
    let thread = json!({"accountId":"owner","chatId":"chat","topicId":null});
    (app, thread)
}

async fn chat_thumbnail(app: &App, archived: bool) -> Value {
    let rows = app.request(json!({"method":"listChats","params":{"accountId":"owner","archived":archived}})).await;
    assert_eq!(rows["ok"], true, "{rows}");
    rows["value"][0]["lastMessageThumbnail"].clone()
}

async fn open_thumbnail(app: &App, thread: &Value, thumbnail: &Value) -> Value {
    app.request_raw(json!({"method":"openChatThumbnail","params":{"thread":thread,"thumbnail":thumbnail}}).to_string()).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn chat_thumbnail_uses_the_same_offline_inbox_archive_folder_and_protected_bytes() {
    let (app, thread) = thumbnail_fixture().await;
    let ghost = app.request(json!({"method":"setGhostMode","params":{"enabled":true}})).await;
    assert_eq!(ghost["ok"], true, "{ghost}");
    let cache = app.core.host().config().cache_dir("owner");
    let path = cache.join("chat-thumbnail.png");
    let mut thumbnail_png = PNG.to_vec();
    // One CRC-checked ancillary tEXt chunk makes the thumbnail and fallback distinguishable.
    let tail = thumbnail_png.len()-12;
    thumbnail_png.splice(tail..tail,[0,0,0,13,116,69,88,116,102,105,120,116,117,114,101,0,116,104,117,109,98,198,211,183,187]);
    std::fs::write(&path, &thumbnail_png).unwrap();
    let candidate = path.to_string_lossy().into_owned();
    app.read(move |db| {
        let chat = ch_db::conversation_rowid(db.conn(), "owner", "chat")?.unwrap();
        let mut row = ch_db::get_message(db.conn(), chat, "media-0")?.unwrap();
        row.media.as_mut().unwrap().thumb_path = Some(candidate);
        row.updated_at += 1;
        ch_db::update_message(db.conn(), &row)?;
        Ok(())
    }).await.unwrap();

    let thumbnail = chat_thumbnail(&app, false).await;
    assert_eq!(thumbnail["kind"], "photo");
    assert_eq!(thumbnail["messageId"], "media-0");
    assert_eq!(thumbnail["revision"].as_str().unwrap().len(), 64);
    assert_eq!(thumbnail.as_object().unwrap().len(), 4);
    for request in [json!({"method":"openChatThumbnail","params":{"thread":thread,"thumbnail":thumbnail}}),
        json!({"method":"closeCachedMedia","params":{"sessionId":"0".repeat(32)}})] {
        let frame=json!({"id":"local","request":request}).to_string();
        assert!(crate::wire::retained_lookup_raw(&frame));
        assert_eq!(crate::wire::account_sign_out_raw_scope(&frame),None);
        assert_eq!(crate::wire::pinned_order_raw_scope(&frame),None);
    }
    let folders = app.request(json!({"method":"listChatFolders","params":{"accountId":"owner"}})).await;
    let folder = app.request(json!({"method":"listFolderChats","params":{"accountId":"owner","folderId":"fixtures","context":folders["value"]["context"],"query":""}})).await;
    assert_eq!(folder["value"]["items"][0]["chat"]["lastMessageThumbnail"], thumbnail, "{folder}");
    app.read(|db| {
        db.conn().execute("UPDATE conversation SET archived=1 WHERE chat_id='chat'", []).map_err(ch_db::Error::from)?;
        Ok(())
    }).await.unwrap();
    assert_eq!(chat_thumbnail(&app, true).await, thumbnail);

    let before = footprint(&app).await;
    let opened = open_thumbnail(&app, &thread, &thumbnail).await;
    let original = id(&opened);
    assert_eq!(opened["value"]["mime"], "image/png");
    assert_eq!(opened["value"].as_object().unwrap().len(), 4);
    assert_eq!(app.cached_media.capacity.available_permits(), SESSIONS);
    assert_eq!(bytes(&app, &original, None, false).await.body, thumbnail_png);
    assert!(app.core.bind_data_directory_lock(&app._lock).is_err());
    assert_eq!(close(&app, &original).await["ok"], true);
    assert_eq!(bytes(&app, &original, None, false).await.status, 404);
    std::fs::remove_file(path).unwrap();
    let fallback = id(&open_thumbnail(&app, &thread, &thumbnail).await);
    assert_eq!(bytes(&app, &fallback, None, false).await.body, PNG);
    close(&app, &fallback).await;
    assert_eq!(footprint(&app).await, before);
    assert!(app.core.host().running_account_token("media_fixture", "owner").is_none());

    let active = id(&open_thumbnail(&app, &thread, &thumbnail).await);
    let configured = app.request_raw(json!({"method":"configureAppLock","params":{
        "existingPasscode":null,"passcode":"synthetic-only-passcode","idleSeconds":60
    }}).to_string()).await;
    assert_eq!(configured["ok"], true, "{configured}");
    let locked = app.request_raw(json!({"method":"lockApp","params":{}}).to_string()).await;
    assert_eq!(locked["value"]["locked"], true, "{locked}");
    let refused = open_thumbnail(&app, &thread, &thumbnail).await;
    assert_eq!(refused["error"]["code"], "unavailable");
    assert_eq!(refused["error"]["reason"], "appLocked");
    assert_eq!(bytes(&app, &active, None, false).await.status, 423);
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn stale_latest_thumbnail_cannot_publish_across_clear_spoiler_or_ambiguous_tail() {
    let (app, thread) = thumbnail_fixture().await;
    let original = chat_thumbnail(&app, false).await;
    let mut foreign = thread.clone();
    foreign["chatId"] = json!("other-chat");
    assert_eq!(open_thumbnail(&app, &foreign, &original).await, json!({"ok":true,"value":null}));
    let mut forged = original.clone();
    forged["path"] = json!("/anything");
    assert_eq!(open_thumbnail(&app, &thread, &forged).await["error"]["code"], "invalid_request");

    let session = id(&open_thumbnail(&app, &thread, &original).await);
    let gate = checkpoint(&app, "range_final");
    let pending = {
        let app = app.clone();
        let session = session.clone();
        tokio::spawn(async move { bytes(&app, &session, None, false).await })
    };
    gate.reached(1).await;
    app.core.ingest().with_ingest(|ingest| {
        ingest.db().conn().execute("UPDATE conversation_clear_state SET generation=generation+1", []).unwrap();
    }).await.unwrap();
    gate.release();
    clear(&app);
    assert_eq!(pending.await.unwrap().status, 409);
    assert_eq!(open_thumbnail(&app, &thread, &original).await, json!({"ok":true,"value":null}));
    let current = chat_thumbnail(&app, false).await;
    assert_ne!(current["revision"], original["revision"]);
    let late = checkpoint(&app, "thumbnail_opened");
    let pending = {
        let app = app.clone();
        let thread = thread.clone();
        let current = current.clone();
        tokio::spawn(async move { open_thumbnail(&app, &thread, &current).await })
    };
    late.reached(1).await;
    app.read(|db| {
        let chat = ch_db::conversation_rowid(db.conn(), "owner", "chat")?.unwrap();
        let mut row = ch_db::get_message(db.conn(), chat, "media-0")?.unwrap();
        row.media.as_mut().unwrap().has_spoiler = true;
        row.updated_at += 1;
        ch_db::update_message(db.conn(), &row)?;
        Ok(())
    }).await.unwrap();
    late.release();
    clear(&app);
    assert_eq!(pending.await.unwrap(), json!({"ok":true,"value":null}));
    assert_eq!(chat_thumbnail(&app, false).await, Value::Null);

    for (message_id, sent_at) in [("tie", 1), ("newer", 2)] {
        let message_id = message_id.to_owned();
        app.read(move |db| {
            let chat = ch_db::conversation_rowid(db.conn(), "owner", "chat")?.unwrap();
            let mut row = ch_db::get_message(db.conn(), chat, "media-0")?.unwrap();
            row.media.as_mut().unwrap().has_spoiler = false;
            row.updated_at += 1;
            ch_db::update_message(db.conn(), &row)?;
            db.conn().execute("DELETE FROM message WHERE message_id='tie'", []).map_err(ch_db::Error::from)?;
            ch_db::insert_message(db.conn(), &MessageRow {
                conversation_id:chat, message_id, sent_at, direction:"in".into(),text:Some("changed latest".into()),..Default::default()
            })?;
            Ok(())
        }).await.unwrap();
        assert_eq!(chat_thumbnail(&app, false).await, Value::Null);
    }

    app.read(|db| {
        let chat = ch_db::conversation_rowid(db.conn(), "owner", "chat")?.unwrap();
        db.conn().execute("DELETE FROM message WHERE message_id='newer'", []).map_err(ch_db::Error::from)?;
        let mut row = ch_db::get_message(db.conn(), chat, "media-0")?.unwrap();
        row.topic_id = Some("42".into());
        ch_db::update_message(db.conn(), &row)?;
        Ok(())
    }).await.unwrap();
    assert_eq!(chat_thumbnail(&app, false).await, Value::Null);
    let mut original_topic = None;
    for (birth, gone) in [(11, false), (11, true), (12, false)] {
        app.read(move |db| {
            let chat = ch_db::conversation_rowid(db.conn(), "owner", "chat")?.unwrap();
            // Replace the exact topic row, retaining the native topic/message
            // keys and existing conversation preview.
            db.conn().execute("DELETE FROM topic WHERE conversation_id=?1 AND topic_id='42'", [chat]).map_err(ch_db::Error::from)?;
            ch_db::insert_topic(db.conn(), &ch_db::TopicRow {
                conversation_id:chat, topic_id:"42".into(), title:"Fixture topic".into(),
                created_at:birth, is_gone:gone,..Default::default()
            })?;
            Ok(())
        }).await.unwrap();
        let observed = chat_thumbnail(&app, false).await;
        if birth == 11 && !gone {
            original_topic = Some(observed);
        } else {
            assert_eq!(open_thumbnail(&app,&thread,original_topic.as_ref().unwrap()).await,json!({"ok":true,"value":null}));
            if gone { assert_eq!(observed,Value::Null); }
            else {
                assert_ne!(observed["revision"],original_topic.as_ref().unwrap()["revision"]);
                let fresh=id(&open_thumbnail(&app,&thread,&observed).await);
                assert_eq!(bytes(&app,&fresh,None,false).await.body,PNG);
                close(&app,&fresh).await;
            }
        }
    }
    app.shutdown().await;
}

type ThumbnailTestSocket = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn thumbnail_socket(app: &Arc<App>, operations: crate::development_transport::Operations)
    -> (ThumbnailTestSocket, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let app = app.clone();
    let server = tokio::spawn(async move {
        let (peer, _) = listener.accept().await.unwrap();
        let peer = tokio_tungstenite::accept_async(peer).await.unwrap();
        let admission = app.clone();
        let events = app.subscribe_renderer();
        crate::development_transport::dispatch_frames_admitted(
            peer, events, operations,
            move |raw, previous| admission.admit_transport_frame_reused(raw, previous),
            move |request, caller, admission| {
                let app = app.clone();
                async move { app.request_with_admitted_liveness(request,caller,admission).await }
            },
        ).await.unwrap();
    });
    let (client,_) = tokio_tungstenite::connect_async(format!("ws://{address}")).await.unwrap();
    (client,server)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn original_socket_loss_revokes_both_pending_and_installed_chat_thumbnails() {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;

    let (app,thread) = thumbnail_fixture().await;
    assert_eq!(static_image::recognize(PNG).unwrap().mime, "image/png");
    let thumbnail = chat_thumbnail(&app,false).await;
    let frame = json!({"id":"preview","request":{"method":"openChatThumbnail","params":{"thread":thread,"thumbnail":thumbnail}}}).to_string();
    let operations = crate::development_transport::Operations::new();
    let (mut client,server) = thumbnail_socket(&app,operations.clone()).await;
    let gate = checkpoint(&app,"chat_thumbnail_opened");
    client.send(Message::Text(frame.clone().into())).await.unwrap();
    gate.reached(1).await;
    client.close(None).await.unwrap();
    drop(client);
    tokio::time::timeout(Duration::from_secs(5),server).await.unwrap().unwrap();
    assert!(lock(&app.cached_media.state).entries.is_empty());
    assert_eq!(app.cached_media.thumbnail_jobs.available_permits(), CHAT_THUMBNAIL_JOBS as usize-1);
    assert_eq!(app.cached_media.thumbnail_capacity.available_permits(), CHAT_THUMBNAIL_SESSIONS-1);
    assert!(app.core.bind_data_directory_lock(&app._lock).is_err());
    gate.release();
    clear(&app);
    tokio::time::timeout(Duration::from_secs(5),operations.drain()).await.unwrap();
    assert!(lock(&app.cached_media.state).entries.is_empty());
    assert_eq!(app.cached_media.thumbnail_jobs.available_permits(), CHAT_THUMBNAIL_JOBS as usize);
    assert_eq!(app.cached_media.thumbnail_capacity.available_permits(), CHAT_THUMBNAIL_SESSIONS);

    let (mut client,server) = thumbnail_socket(&app,operations).await;
    client.send(Message::Text(frame.into())).await.unwrap();
    let reply = tokio::time::timeout(Duration::from_secs(5),async {
        while let Some(Ok(Message::Text(raw))) = client.next().await {
            let value:Value = serde_json::from_str(&raw).unwrap();
            if value["id"]=="preview" {return value["reply"].clone();}
        }
        panic!("the fresh socket did not receive a genuine thumbnail")
    }).await.unwrap();
    let fresh=id(&reply);
    assert_eq!(bytes(&app,&fresh,None,false).await.body,PNG);
    client.close(None).await.unwrap();
    drop(client);
    tokio::time::timeout(Duration::from_secs(5),server).await.unwrap().unwrap();
    wait_for(||app.cached_media.thumbnail_capacity.available_permits()==CHAT_THUMBNAIL_SESSIONS).await;
    assert_eq!(bytes(&app,&fresh,None,false).await.status,404);

    let page = crate::FileImportOrigin::default();
    let opened = app.request_raw_with_import_origin(
        json!({"method":"openChatThumbnail","params":{"thread":thread,"thumbnail":thumbnail}}).to_string(),
        CancellationToken::new(), page.clone(),
    ).await;
    let native = id(&opened);
    page.close();
    wait_for(||app.cached_media.thumbnail_capacity.available_permits()==CHAT_THUMBNAIL_SESSIONS).await;
    assert_eq!(bytes(&app,&native,None,false).await.status,404);
    app.shutdown().await;
}
