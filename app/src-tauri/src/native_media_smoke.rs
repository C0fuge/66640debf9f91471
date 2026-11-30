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
    fn smoke_result(passed:bool,handle:tauri::AppHandle) {
        let (full,ranges)=transport::probe::counts();
        if passed && full>0 && ranges>0 {println!("native-media-smoke: image/audio/video loaded; actual seek/play/close and native 200/206 observed");handle.exit(0);}
        else {eprintln!("native-media-smoke: failed actual WebKit media assertions or native range observation");handle.exit(1);}
    }
    pub(super) fn run()->Result<(),Box<dyn std::error::Error>> {
        // Actual Core constructor has fixed TempDir/MemorySecretStore/no-start.
        // WebKit profile and every Tauri application directory are isolated too.
        let profile=tempfile::tempdir()?;
        let (app,selections)=tauri::async_runtime::block_on(App::cached_media_smoke_fixture(INPUTS))?;
        let mut script=format!("const selections={};\n",serde_json::to_string(&selections)?).into_bytes();
        script.extend_from_slice(include_bytes!("native_media_smoke/smoke.js"));
        let mut context=tauri::generate_context!();
        context.config_mut().app.app_directories_override=Some(tauri::utils::config::AppDirectoriesOverride::Root(profile.path().join("app")));
        for window in &mut context.config_mut().app.windows {window.data_directory=Some(profile.path().join("webview"));}
        context.set_assets(Box::new(SmokeAssets {script}));
        let app=transport::register(tauri::Builder::default())
            .setup(move|handle| {
                handle.manage(Arc::new(app));
                let handle=handle.handle().clone();
                tauri::async_runtime::spawn(async move {
                    tokio::time::sleep(std::time::Duration::from_secs(90)).await;
                    eprintln!("native-media-smoke: timed out waiting for actual WebKit completion");handle.exit(1);
                });
                Ok(())
            })
            .invoke_handler(tauri::generate_handler![core_request,smoke_result])
            .build(context)?;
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
