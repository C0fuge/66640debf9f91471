//! Opt-in Linux/WebKit integration binary; never part of the normal executable.
#[cfg(target_os="linux")]
#[path="cached_media.rs"]
mod transport;
#[cfg(target_os="linux")]
mod linux {
    use super::transport;
    use ch_app::{App,CachedMediaSmokeAsset};
    use serde_json::Value;
    use std::{borrow::Cow,sync::Arc};
    use tauri::{Manager,RunEvent};

    static INPUTS:&[CachedMediaSmokeAsset]=&[
        CachedMediaSmokeAsset {kind:"image",bytes:include_bytes!("../icons/icon.png")},
        CachedMediaSmokeAsset {kind:"audio",bytes:include_bytes!(concat!(env!("CH_MEDIA_SMOKE_ASSET_DIR"),"/tone.wav"))},
        CachedMediaSmokeAsset {kind:"video",bytes:include_bytes!(concat!(env!("CH_MEDIA_SMOKE_ASSET_DIR"),"/motion.webm"))},
    ];
    static CLIP_BYTES:&[u8]=include_bytes!(concat!(env!("CH_MEDIA_SMOKE_ASSET_DIR"),"/sticker-vp9-alpha.webm"));
    const HTML:&[u8]=b"<!doctype html><html><head><meta charset='utf-8'><title>Isolated media smoke</title></head><body><h1>Isolated media smoke</h1><script src='/native-media-smoke.js'></script></body></html>";
    struct SmokeAssets {script:Vec<u8>}
    impl<R:tauri::Runtime> tauri::Assets<R> for SmokeAssets {
        fn get(&self,key:&tauri::utils::assets::AssetKey)->Option<Cow<'_,[u8]>> {
            match key.as_ref() {"/"|"/index.html"=>Some(Cow::Borrowed(HTML)),"/native-media-smoke.js"=>Some(Cow::Borrowed(&self.script)),_=>None}
        }
        fn iter(&self)->Box<tauri::utils::assets::AssetsIter<'_>> {
            Box::new([(Cow::Borrowed("/index.html"),Cow::Borrowed(HTML)),
                (Cow::Borrowed("/native-media-smoke.js"),Cow::Borrowed(self.script.as_slice()))].into_iter())
        }
        fn csp_hashes(&self,_:&tauri::utils::assets::AssetKey)->Box<dyn Iterator<Item=tauri::utils::assets::CspHash<'_>>+'_> {Box::new(std::iter::empty())}
    }
    #[tauri::command]
    async fn core_request(request:Value,app:tauri::State<'_,Arc<App>>)->Result<Value,()> {Ok(app.request(request).await)}
    #[tauri::command]
    fn smoke_clipboard_dimensions(window: tauri::WebviewWindow) -> Result<(i32, i32), ()> {
        use gtk::prelude::WidgetExt;
        if !transport::trusted_window(&window) {
            return Err(());
        }
        let display = window.gtk_window().map_err(|_| ())?.display();
        let image = gtk::Clipboard::default(&display).ok_or(())?.wait_for_image().ok_or(())?;
        Ok((image.width(), image.height()))
    }
    static THUMB_PROBES:std::sync::atomic::AtomicUsize=std::sync::atomic::AtomicUsize::new(0);
    static CHAT_THUMB_PROBES:std::sync::atomic::AtomicUsize=std::sync::atomic::AtomicUsize::new(0);
    static PHOTO_PROBES:std::sync::atomic::AtomicUsize=std::sync::atomic::AtomicUsize::new(0);
    static CLIP_PROBES:std::sync::atomic::AtomicUsize=std::sync::atomic::AtomicUsize::new(0);
    static RANGE_PROBES:std::sync::atomic::AtomicUsize=std::sync::atomic::AtomicUsize::new(0);
    /// Feature-only fixed synthetic assertion. No normal-build handler or path,
    /// raw range/URL selector or substitute byte provider exists here.
    #[tauri::command]
    async fn smoke_media_probe(window:tauri::WebviewWindow,app:tauri::State<'_,Arc<App>>,
        session_id:String,asset_index:usize,closed:bool)->Result<(),()> {
        if !transport::trusted_window(&window) {return Err(());}
        let expected=if asset_index==4 {CLIP_BYTES}else{INPUTS.get(if matches!(asset_index,3|5|6) {0}else{asset_index}).ok_or(())?.bytes};
        let response=app.cached_media_response(ch_app::CachedMediaRequest {session_id,
            range:if closed {None}else{Some("bytes=0-63".into())},head:false}).await;
        if !transport::trusted_window(&window) {return Err(());}
        if closed {return if response.status==404 {Ok(())}else{Err(())};}
        let mime=match asset_index {0|3|5|6=>"image/png",1=>"audio/wav",2|4=>"video/webm",_=>return Err(())};
        if response.status!=206 || response.content_type!=mime || response.content_length!=64
            || response.content_range!=Some(format!("bytes 0-63/{}",expected.len())) || response.body.as_slice()!=expected.get(..64).ok_or(())? {return Err(());}
        let counter = match asset_index {
            3 => &THUMB_PROBES,
            4 => &CLIP_PROBES,
            5 => &PHOTO_PROBES,
            6 => &CHAT_THUMB_PROBES,
            _ => &RANGE_PROBES,
        };
        counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(())
    }
    fn tag<'a>(value:&'a Value,key:&str,allowed:&[&str])->&'a str {
        value[key].as_str().filter(|value|allowed.contains(value)).unwrap_or("invalid")
    }
    fn report(diagnostic:&Value,handle:&tauri::AppHandle,counter_failure:bool) {
        let stage=if counter_failure {"native_counters"} else {tag(diagnostic,"stage",&[
            "boot","location","open","descriptor","image_decode","image_dimensions","image_copy","closed_copy",
            "untrusted_location","untrusted_decode","restore_location","metadata","duration",
            "untrusted_binary","bad_binary_expectations","range_probe","binary","binary_length","blob_create","blob_dispose","revoked_blob",
            "controls","playing","seek","seek_position","replay","close","closed_decode","closed_native","complete",
            "thumbnail_list","thumbnail_open","thumbnail_decode","thumbnail_close","thumbnail_closed",
            "chat_thumbnail_list","chat_thumbnail_open","chat_thumbnail_decode","chat_thumbnail_close","chat_thumbnail_closed",
            "profile_read","profile_open","profile_decode","profile_close","profile_closed",
            "clip_list","clip_open","clip_binary","clip_metadata","clip_pixels","clip_play","clip_seek",
            "clip_loop_seek","clip_loop_play","clip_loop_wrap","clip_close","clip_closed",
        ])};
        let kind=tag(diagnostic,"kind",&["none","image","audio","video"]);
        let failure=tag(diagnostic,"failure",&["none","assertion","ipc","core_refusal","media_error",
            "event_timeout","denial_timeout","unexpected_decode","javascript"]);
        let core_error=tag(diagnostic,"coreError",&["none","invalid_request","not_found","unsupported","conflict","unavailable","internal","other"]);
        let exception=tag(diagnostic,"exception",&["none","Error","TypeError","SecurityError","NotAllowedError","NotSupportedError","AbortError","other"]);
        let media_error=diagnostic["mediaError"].as_u64().filter(|code|*code<=4).unwrap_or(0);
        let current=handle.get_webview_window("main").and_then(|window|window.url().ok());
        let (full,ranges)=transport::probe::counts();let binary=transport::probe::binary_count();let range_probes=RANGE_PROBES.load(std::sync::atomic::Ordering::Relaxed);
        eprintln!("native-media-smoke: last_native=[{}]",transport::probe::last());
        eprintln!("native-media-smoke: stage={stage} kind={kind} failure={failure} core_error={core_error} media_error={media_error} exception={exception} requests={} full={full} route_ranges={ranges} binary={binary} range_probes={range_probes} current=[{}]",transport::probe::total(),transport::probe::location(current.as_ref()));
        if diagnostic["loopEvents"].is_object() {
            let media=&diagnostic["media"];
            let ms=|key:&str|media[key].as_i64().filter(|value|(-1..=60000).contains(value)).unwrap_or(-1);
            let state=|key:&str,max:u64|media[key].as_u64().filter(|value|*value<=max).unwrap_or(0);
            let flag=|key:&str|media[key].as_bool().unwrap_or(false);
            let count=|key:&str|diagnostic["loopEvents"][key].as_u64().filter(|value|*value<=255).unwrap_or(0);
            eprintln!("native-media-smoke: loop time_ms={} duration_ms={} paused={} ended={} seeking={} ready={} network={} timeupdates={} seeking_events={} seeked={} playing={} pauses={} ended_events={} waiting={} stalled={}",
                ms("timeMs"),ms("durationMs"),flag("paused"),flag("ended"),flag("seeking"),state("readyState",4),state("networkState",3),
                count("timeupdate"),count("seeking"),count("seeked"),count("playing"),count("pause"),count("ended"),count("waiting"),count("stalled"));
        }
    }
    #[tauri::command]
    async fn smoke_trace(diagnostic:Value,handle:tauri::AppHandle) {
        // Async command dispatch keeps synchronous WebKit URL getters off its
        // UI thread, as in the production protocol worker.
        // Fixture-only IPC; fixed tags and at most 96 progress records. Never log
        // the JSON itself, exception messages, selections or session tokens.
        static REPORTS:std::sync::atomic::AtomicUsize=std::sync::atomic::AtomicUsize::new(0);
        if REPORTS.fetch_add(1,std::sync::atomic::Ordering::Relaxed)<96 {report(&diagnostic,&handle,false);}
    }
    #[tauri::command]
    async fn smoke_result(passed:bool,diagnostic:Value,handle:tauri::AppHandle) {
        let (full,_)=transport::probe::counts();
        let binary=transport::probe::binary_count();let probes=RANGE_PROBES.load(std::sync::atomic::Ordering::Relaxed);
        let thumbnails=THUMB_PROBES.load(std::sync::atomic::Ordering::Relaxed);let clips=CLIP_PROBES.load(std::sync::atomic::Ordering::Relaxed);let photos=PHOTO_PROBES.load(std::sync::atomic::Ordering::Relaxed);
        let chat_thumbnails=CHAT_THUMB_PROBES.load(std::sync::atomic::Ordering::Relaxed);
        let counters=full>0 && binary==3 && probes==2 && thumbnails==1 && clips==1 && photos==1 && chat_thumbnails==1;
        eprintln!("native-media-smoke: thumbnail_probes={thumbnails} clip_probes={clips} profile_photo_probes={photos} chat_thumbnail_probes={chat_thumbnails}");
        report(&diagnostic,&handle,passed && !counters);
        if passed && counters {println!("native-media-smoke: actual image route200; raw binary audio/video Blob metadata/play/seek/dispose/Close; fixed actual range206 probes and genuine static-thumbnail purpose/decode/Close; original-owned VP9 alpha pixels/play/seek/loop/Close passed");println!("native-profile-photo-smoke: PASS genuine ProfilePhoto purpose descriptor/route/Close/old-token refusal");handle.exit(0);}
        else {eprintln!("native-media-smoke: failed actual WebKit media assertions or native range observation");handle.exit(1);}
    }
    pub(super) fn run()->Result<(),Box<dyn std::error::Error>> {
        // Actual Core uses fixed TempDir/MemorySecretStore. History stays offline;
        // a separate explicit synthetic peer supplies genuine thumbnail receipts.
        // WebKit profile and every Tauri application directory are isolated too.
        eprintln!("native-media-smoke: stage=isolated_fixture");
        let profile=tempfile::tempdir()?;
        let (app,selections,thumbnail)=tauri::async_runtime::block_on(App::cached_media_smoke_fixture(INPUTS))?;
        let clip=tauri::async_runtime::block_on(app.prepare_sticker_clip_smoke(CLIP_BYTES))?;
        let profile_photo=tauri::async_runtime::block_on(app.prepare_profile_photo_smoke(INPUTS[0].bytes))?;
        let mut script=format!("const selections={};\nconst thumbnailRecipe={};\nconst clipRecipe={};\nconst profilePhotoRecipe={};\n",serde_json::to_string(&selections)?,serde_json::to_string(&thumbnail)?,serde_json::to_string(&clip)?,serde_json::to_string(&profile_photo)?).into_bytes();
        script.extend_from_slice(include_bytes!("native_media_smoke/smoke.js"));
        let mut context=tauri::generate_context!();
        context.config_mut().app.app_directories_override=Some(tauri::utils::config::AppDirectoriesOverride::Root(profile.path().join("app")));
        for window in &mut context.config_mut().app.windows {window.data_directory=Some(profile.path().join("webview"));}
        context.set_assets(Box::new(SmokeAssets {script}));
        eprintln!("native-media-smoke: stage=build_webkit");
        let app=transport::register(tauri::Builder::default())
            .setup(move|handle| {
                handle.manage(Arc::new(app));
                let handle=handle.handle().clone();
                tauri::async_runtime::spawn(async move {
                    tokio::time::sleep(std::time::Duration::from_secs(90)).await;
                    let (full,ranges)=transport::probe::counts();
                    eprintln!("native-media-smoke: stage=watchdog requests={} full={full} ranges={ranges}",transport::probe::total());
                    eprintln!("native-media-smoke: timed out waiting for actual WebKit completion");handle.exit(1);
                });
                Ok(())
            })
            .invoke_handler(tauri::generate_handler![
                core_request, transport::cached_media_bytes, transport::copy_cached_image,
                transport::show_cached_media_folder, transport::show_account_cache_folder,
                smoke_clipboard_dimensions, smoke_media_probe, smoke_trace, smoke_result,
            ])
            .build(context)?;
        eprintln!("native-media-smoke: stage=run_webkit");
        let code=app.run_return(|handle,event| {
            if let RunEvent::Exit=event && let Some(app)=handle.try_state::<Arc<App>>() {
                tauri::async_runtime::block_on(app.shutdown());
            }
        });
        drop(profile);if code==0 {Ok(())} else {Err(std::io::Error::other("native media smoke failed").into())}
    }
}
fn main() {
    #[cfg(target_os="linux")]
    if linux::run().is_err() {eprintln!("native-media-smoke: isolated fixture or WebKit setup failed");std::process::exit(1);}
    #[cfg(not(target_os="linux"))]
    {eprintln!("native-media-smoke: Linux only");std::process::exit(2);}
}
