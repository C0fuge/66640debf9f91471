use super::*;
use crate::{App, CachedMediaRequest, CachedMediaResponse};
use ch_core::{
    host::MemorySecretStore,
    runtime::{CoreConfig, NewAccount, SpecDefaults},
};
use std::{os::unix::fs::PermissionsExt, path::Path};

const CLIP: &[u8] =
    b"\x00\x00\x00\x14ftypisom\x00\x00\x00\x00mp41\x00\x00\x00\x09moovX\x00\x00\x00\x09mdatY";
const IMAGE: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../app/src-tauri/icons/icon.png"
));

async fn fixture(mode: &str) -> (tempfile::TempDir, App) {
    let root = tempfile::tempdir().unwrap();
    let plugin_dir = root.path().join("plugins/gif_fixture");
    std::fs::create_dir_all(&plugin_dir).unwrap();
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/saved_gifs_plugin.py");
    std::fs::write(plugin_dir.join("plugin.json"), json!({
        "id":"gif_fixture", "name":"Synthetic GIF catalog", "version":"0.0.1", "api_version":"1.16.0",
        "entry":["python3","-B","-s",script,mode,root.path().join("opened")],
        "brand_color":"#123456", "multi_account":true,"auth_methods":["none"],
    }).to_string()).unwrap();
    let mut config = CoreConfig::new(root.path(), Arc::new(MemorySecretStore::new()));
    for key in [
        "CH_DATA_DIR",
        "HOME",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_STATE_HOME",
        "XDG_CACHE_HOME",
        "XDG_RUNTIME_DIR",
    ] {
        let dir = root.path().join(key);
        std::fs::create_dir_all(&dir).unwrap();
        config
            .host
            .env
            .insert(key.into(), dir.to_string_lossy().into_owned());
    }
    let app = App::open(config, None).await.unwrap();
    app.core.accounts().set_spec_defaults(SpecDefaults {
        ghost: true,
        ..Default::default()
    });
    let mut changes = app.core.subscribe();
    app.core
        .accounts()
        .add(NewAccount::new("gif_fixture").id("owner"))
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let ch_core::runtime::CoreChange::Ingested { applied, .. } =
                changes.recv().await.unwrap()
                && applied.account_id == "owner"
                && applied.changes.iter().any(|change| {
                    matches!(change,
                    ch_core::ingest::Change::AccountStatus { state, me, .. }
                    if state == "connected" && me.as_deref() == Some("1"))
                })
            {
                break;
            }
        }
    })
    .await
    .expect("synthetic GIF account connected");
    let cache = app.core.host().config().cache_dir("owner");
    std::fs::create_dir_all(&cache).unwrap();
    for (name, bytes) in [("clip.mp4", CLIP), ("thumb.png", IMAGE)] {
        let path = cache.join(name);
        std::fs::write(&path, bytes).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    if mode == "foreign-path" {
        let path = cache.parent().unwrap().join("clip.mp4");
        std::fs::write(&path, CLIP).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    (root, app)
}

async fn call(app: &App, method: &str, params: Value) -> Value {
    app.request(json!({"method":method,"params":params})).await
}

async fn list(app: &App) -> Value {
    call(app, "listSavedGifs", json!({"accountId":"owner"})).await
}

fn open_params(view: &Value, mode: &str) -> Value {
    json!({"accountId":"owner","context":view["value"]["context"],
        "gifId":view["value"]["gifs"][0]["id"],"mode":mode})
}

async fn media(app: &App, id: &str, range: Option<&str>) -> CachedMediaResponse {
    app.cached_media_response(CachedMediaRequest {
        session_id: id.into(),
        range: range.map(str::to_owned),
        head: false,
    })
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn original_catalog_opens_exact_image_and_mp4_descriptors_without_path() {
    let (root, app) = fixture("good").await;
    let view = list(&app).await;
    assert_eq!(view["ok"], true, "{view}");
    let value = &view["value"];
    assert_eq!(value.as_object().unwrap().len(), 2);
    assert_eq!(
        value["gifs"],
        json!([{"id":format!("{:032x}",1),"width":160,"height":90,"duration":2,"mime":"video/mp4"}])
    );
    assert!(!root.path().join("opened").exists());

    let mut clip_params = open_params(&view, "clip");
    clip_params["gifId"] = json!("f".repeat(32));
    assert_eq!(call(&app, "openSavedGif", clip_params).await["ok"], false);
    let mut foreign = open_params(&view, "clip");
    foreign["accountId"] = json!("other");
    assert_eq!(call(&app, "openSavedGif", foreign).await["ok"], false);
    let mut raw = open_params(&view, "clip");
    raw["path"] = json!("/synthetic/never-allowed");
    assert_eq!(call(&app, "openSavedGif", raw).await["ok"], false);
    assert!(!root.path().join("opened").exists());

    let thumb = call(&app, "openSavedGif", open_params(&view, "thumbnail")).await;
    assert_eq!(thumb["ok"], true, "{thumb}");
    assert_eq!(thumb["value"]["kind"], "image");
    assert_eq!(thumb["value"]["mime"], "image/png");
    let thumb_id = thumb["value"]["sessionId"].as_str().unwrap();
    assert_eq!(media(&app, thumb_id, None).await.body, IMAGE);
    let clip = call(&app, "openSavedGif", open_params(&view, "clip")).await;
    assert_eq!(clip["ok"], true, "{clip}");
    assert_eq!(clip["value"].as_object().unwrap().len(), 4);
    assert_eq!(clip["value"]["kind"], "video");
    assert_eq!(clip["value"]["mime"], "video/mp4");
    let clip_id = clip["value"]["sessionId"].as_str().unwrap();
    let part = media(&app, clip_id, Some("bytes=4-7")).await;
    assert_eq!(part.status, 206);
    assert_eq!(part.body, b"ftyp");
    assert_eq!(
        call(&app, "closeCachedMedia", json!({"sessionId":thumb_id})).await["ok"],
        true
    );
    assert_eq!(media(&app, thumb_id, None).await.status, 404);

    let refreshed = list(&app).await;
    assert_eq!(refreshed["ok"], true, "{refreshed}");
    assert_ne!(refreshed["value"]["context"], value["context"]);
    assert_eq!(
        call(&app, "openSavedGif", open_params(&view, "clip")).await["ok"],
        false
    );
    assert_ne!(media(&app, clip_id, None).await.status, 200);
    assert_eq!(
        std::fs::read_to_string(root.path().join("opened")).unwrap(),
        "gifs.thumb\ngifs.clip\n"
    );
    let next_clip = call(&app, "openSavedGif", open_params(&refreshed, "clip")).await;
    assert_eq!(next_clip["ok"], true, "{next_clip}");
    let next_id = next_clip["value"]["sessionId"].as_str().unwrap();
    app.core
        .host()
        .stop_account("gif_fixture", "owner")
        .await
        .unwrap();
    assert_ne!(media(&app, next_id, None).await.status, 200);
    assert_eq!(
        call(&app, "openSavedGif", open_params(&refreshed, "clip")).await["ok"],
        false
    );
    assert_eq!(
        std::fs::read_to_string(root.path().join("opened")).unwrap(),
        "gifs.thumb\ngifs.clip\ngifs.clip\n"
    );
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn duplicate_catalog_unsafe_cache_path_and_invalid_mp4_refuse() {
    let (_root, app) = fixture("duplicate").await;
    assert_eq!(list(&app).await["ok"], false);
    app.shutdown().await;

    let (_root, app) = fixture("foreign-path").await;
    let view = list(&app).await;
    assert_eq!(view["ok"], true, "{view}");
    assert_eq!(
        call(&app, "openSavedGif", open_params(&view, "clip")).await["ok"],
        false
    );
    app.shutdown().await;

    let (_root, app) = fixture("good").await;
    let view = list(&app).await;
    assert_eq!(view["ok"], true, "{view}");
    std::fs::write(
        app.core.host().config().cache_dir("owner").join("clip.mp4"),
        &CLIP[..CLIP.len() - 1],
    )
    .unwrap();
    assert_eq!(
        call(&app, "openSavedGif", open_params(&view, "clip")).await["ok"],
        false
    );
    app.shutdown().await;
}

#[derive(Default)]
struct Gate {
    entered: tokio::sync::Notify,
    released: Mutex<bool>,
    wake: std::sync::Condvar,
}

impl Gate {
    fn hold(&self) {
        self.entered.notify_one();
        let released = lock(&self.released);
        drop(
            self.wake
                .wait_while(released, |released| !*released)
                .unwrap(),
        );
    }

    fn release(&self) {
        *lock(&self.released) = true;
        self.wake.notify_all();
    }

    async fn reached(&self) {
        tokio::time::timeout(Duration::from_secs(5), self.entered.notified())
            .await
            .expect("saved GIF cache checkpoint");
    }
}

struct Release(Arc<Gate>);

impl Drop for Release {
    fn drop(&mut self) {
        self.0.release();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn original_gif_range_cannot_publish_after_equal_restored_host_status() {
    let (root, app) = fixture("good").await;
    let app = Arc::new(app);
    let view = list(&app).await;
    let opened = call(&app, "openSavedGif", open_params(&view, "clip")).await;
    assert_eq!(opened["ok"], true, "{opened}");
    let session = opened["value"]["sessionId"].as_str().unwrap().to_owned();
    let host = app.core.host();
    let before = host.account("gif_fixture", "owner").unwrap();
    let run = host.running_account_token("gif_fixture", "owner").unwrap();
    let original = host
        .connected_account_token("gif_fixture", "owner")
        .unwrap();
    let range = Release(Arc::new(Gate::default()));
    let sweep = Release(Arc::new(Gate::default()));
    let (hold_range, hold_sweep) = (range.0.clone(), sweep.0.clone());
    app.cached_media
        .test_checkpoint(Some(Arc::new(move |phase| match phase {
            "range_final" => hold_range.hold(),
            "control_sweep" => hold_sweep.hold(),
            _ => {}
        })));
    let held = {
        let app = app.clone();
        tokio::spawn(async move { media(&app, &session, Some("bytes=4-7")).await })
    };
    range.0.reached().await;
    let result: Value = host
        .call(
            "gif_fixture",
            "messages.fetch_recent",
            &json!({
                "account_id":"owner", "chat_id":"fixture-reconnect","limit":1,
            }),
        )
        .await
        .unwrap();
    assert_eq!(result, json!({"messages":[]}));
    sweep.0.reached().await;
    assert_eq!(host.account("gif_fixture", "owner").unwrap(), before);
    assert!(
        !run.is_cancelled(),
        "the original AccountStart survived both status frames"
    );
    assert!(
        original.is_cancelled(),
        "the connected identity was revoked synchronously"
    );
    assert!(
        !host
            .connected_account_token("gif_fixture", "owner")
            .unwrap()
            .is_cancelled()
    );
    assert!(
        !held.is_finished(),
        "the original range still owns its actual work"
    );
    assert!(app.core.bind_data_directory_lock(&app._lock).is_err());
    range.0.release();
    let result = tokio::time::timeout(Duration::from_secs(5), held)
        .await
        .unwrap()
        .unwrap();
    assert_ne!(result.status, 206);
    assert_ne!(result.body, b"ftyp");
    assert_eq!(
        call(&app, "openSavedGif", open_params(&view, "clip")).await["ok"],
        false
    );
    assert_eq!(
        std::fs::read_to_string(root.path().join("opened")).unwrap(),
        "gifs.clip\n"
    );
    sweep.0.release();
    app.cached_media.test_checkpoint(None);
    let refreshed = list(&app).await;
    assert_eq!(refreshed["ok"], true, "{refreshed}");
    let next = call(&app, "openSavedGif", open_params(&refreshed, "clip")).await;
    assert_eq!(next["ok"], true, "{next}");
    app.shutdown().await;
}
