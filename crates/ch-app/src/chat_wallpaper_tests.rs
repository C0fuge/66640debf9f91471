use super::*;
use crate::chat_notifications::tests::{fixture, raw};
use ch_db::ConversationRow;

async fn insert(app: &App, rows: Vec<ConversationRow>) {
    app.core
        .ingest()
        .with_ingest(move |ingest| -> ch_db::Result<()> {
            for row in rows {
                ch_db::insert_conversation(ingest.db().conn(), &row)?;
            }
            Ok(())
        })
        .await
        .unwrap()
        .unwrap();
}

fn chat(account: &str, wallpaper: Option<String>) -> ConversationRow {
    ConversationRow {
        account_id: account.into(),
        chat_id: "same".into(),
        kind: "group".into(),
        created_at: 5,
        updated_at: 6,
        wallpaper,
        ..Default::default()
    }
}

fn thread(account: &str) -> Value {
    json!({"accountId":account,"chatId":"same","topicId":null})
}

async fn get(app: &App, thread: &Value) -> Value {
    raw(app, "getChatWallpaper", json!({"thread":thread})).await
}

async fn set(app: &App, thread: &Value, before: &Value, preset: Option<&str>) -> Value {
    raw(
        app,
        "setChatWallpaper",
        json!({
            "thread":thread,"expectedRevision":before["value"]["revision"],"preset":preset
        }),
    )
    .await
}

#[tokio::test]
async fn imported_presets_and_local_changes_remain_owned_by_exact_chat() {
    let app = fixture().await;
    insert(
        &app,
        vec![
            chat("tg", Some("builtin:orchard".into())),
            chat("mx", Some("builtin:paper".into())),
        ],
    )
    .await;
    let telegram = thread("tg");
    let max = thread("mx");
    let tg_before = get(&app, &telegram).await;
    let mx_before = get(&app, &max).await;
    assert_eq!(tg_before["value"]["preset"], "orchard");
    assert_eq!(mx_before["value"]["preset"], "paper");
    assert_eq!(
        set(&app, &max, &tg_before, Some("dune")).await["error"]["code"],
        "conflict"
    );

    let mut changes = app.changes.subscribe();
    let changed = set(&app, &telegram, &tg_before, Some("dune")).await;
    assert_eq!(changed["value"]["preset"], "dune");
    assert!(changed["value"]["image"].is_null());
    let event = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let item = changes.recv().await.unwrap();
            if matches!(item, Invalidation::ChatWallpaperChanged { .. }) {
                break serde_json::to_value(item).unwrap();
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(
        event,
        json!({"kind":"chatWallpaperChanged","accountId":"tg","chatId":"same"})
    );
    assert_eq!(get(&app, &max).await, mx_before);

    let reset = set(&app, &telegram, &changed, None).await;
    assert_eq!(reset["ok"], true);
    assert!(reset["value"]["preset"].is_null());
    assert_eq!(get(&app, &telegram).await, reset);
    assert_eq!(set(&app, &telegram, &reset, None).await, reset);
    assert_eq!(
        set(&app, &telegram, &tg_before, Some("ember")).await["error"]["code"],
        "conflict"
    );
    app.shutdown().await;
}

#[test]
fn raw_wallpaper_accepts_only_known_closed_requests() {
    use crate::{valid_chat_wallpaper_transport_frame, wire::account_sign_out_raw_scope};
    let thread = thread("tg");
    let revision = "f".repeat(64);
    let params = json!({"thread":thread,"expectedRevision":revision,"preset":null});
    let valid = json!({"id":"wallpaper","request":{"method":"setChatWallpaper","params":params}});
    assert!(valid_chat_wallpaper_transport_frame(&valid.to_string()));
    assert_eq!(account_sign_out_raw_scope(&valid.to_string()), None);
    for invalid in [
        json!({"thread":thread,"expectedRevision":revision}),
        json!({"thread":thread,"expectedRevision":revision,"preset":"builtin:dune"}),
        json!({"thread":thread,"expectedRevision":revision,"preset":null,"path":"/synthetic-wallpaper.png"}),
        json!({"thread":{"accountId":"tg","chatId":"same","topicId":"topic"},"expectedRevision":revision,"preset":null}),
    ] {
        let request = json!({"method":"setChatWallpaper","params":invalid});
        assert!(!valid_chat_wallpaper_transport_frame(&request.to_string()));
    }
    let duplicate = format!(
        r#"{{"method":"chooseChatWallpaper","params":{{"thread":{thread},"expectedRevision":"{revision}","expectedRevision":"{revision}"}}}}"#
    );
    assert!(!valid_chat_wallpaper_transport_frame(&duplicate));
}

#[cfg(target_os = "linux")]
mod chooser {
    use super::*;
    use crate::{OpenFileDialog, SaveDialogCallback, SaveDialogError};
    use std::{fs, sync::Arc};
    use tokio::{sync::mpsc, task::JoinHandle};

    const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+ip1sAAAAASUVORK5CYII=";
    // The full container and every CRC are valid. IDAT starts with a reserved deflate block type.
    const BAD_PIXELS_PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42v/8/x8AAwMCAMMDFnEAAAAASUVORK5CYII=";

    struct Dialog(mpsc::UnboundedSender<SaveDialogCallback>);
    impl OpenFileDialog for Dialog {
        fn choose_open(&self, callback: SaveDialogCallback) {
            assert!(self.0.send(callback).is_ok());
        }
    }

    async fn pending(
        app: &Arc<App>,
        dialogs: &mut mpsc::UnboundedReceiver<SaveDialogCallback>,
        before: &Value,
        origin: FileImportOrigin,
    ) -> (JoinHandle<Value>, SaveDialogCallback) {
        let request = json!({"method":"chooseChatWallpaper","params":{
            "thread":thread("tg"),"expectedRevision":before["value"]["revision"]
        }})
        .to_string();
        let app = app.clone();
        let reply = tokio::spawn(async move {
            app.request_raw_with_import_origin(request, Default::default(), origin)
                .await
        });
        let callback = tokio::time::timeout(Duration::from_secs(5), dialogs.recv())
            .await
            .unwrap()
            .unwrap();
        (reply, callback)
    }

    #[tokio::test]
    async fn chooser_copies_only_valid_native_choices_and_rechecks_stored_images() {
        let mut app = fixture().await;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("synthetic-wallpaper.png");
        fs::write(&file, STANDARD.decode(PNG).unwrap()).unwrap();
        insert(&app, vec![chat("tg", Some(file.to_str().unwrap().into()))]).await;
        let (send, mut dialogs) = mpsc::unbounded_channel();
        app.set_open_file_dialog(Arc::new(Dialog(send)));
        let app = Arc::new(app);
        let thread = thread("tg");
        let before = get(&app, &thread).await;
        assert_eq!(before["ok"], true);
        assert!(before["value"]["image"].is_null());
        assert!(!before.to_string().contains("synthetic-wallpaper"));

        let (reply, callback) = pending(&app, &mut dialogs, &before, Default::default()).await;
        callback(Ok(None));
        assert_eq!(reply.await.unwrap(), json!({"ok":true,"value":null}));
        let (reply, callback) = pending(&app, &mut dialogs, &before, Default::default()).await;
        callback(Err(SaveDialogError::Unavailable));
        assert_eq!(reply.await.unwrap()["error"]["code"], "unavailable");
        let invalid = dir.path().join("invalid.png");
        fs::write(&invalid, b"not a raster image").unwrap();
        let (reply, callback) = pending(&app, &mut dialogs, &before, Default::default()).await;
        callback(Ok(Some(invalid)));
        assert_eq!(reply.await.unwrap()["error"]["code"], "invalid_request");
        assert_eq!(get(&app, &thread).await, before);

        let (reply, callback) = pending(&app, &mut dialogs, &before, Default::default()).await;
        callback(Ok(Some(file.clone())));
        let chosen = reply.await.unwrap();
        assert_eq!(
            chosen["value"]["image"],
            json!({"mime":"image/png","bytesBase64":PNG})
        );
        assert!(!chosen.to_string().contains("synthetic-wallpaper"));
        fs::remove_file(file).unwrap();
        assert_eq!(get(&app, &thread).await, chosen);

        let bad_pixels = STANDARD.decode(BAD_PIXELS_PNG).unwrap();
        assert_eq!(static_image_mime(&bad_pixels).unwrap(), "image/png");
        let bad_file = dir.path().join("bad-pixels.png");
        fs::write(&bad_file, bad_pixels).unwrap();
        let (reply, callback) = pending(&app, &mut dialogs, &chosen, Default::default()).await;
        callback(Ok(Some(bad_file)));
        assert_eq!(reply.await.unwrap()["error"]["code"], "invalid_request");
        assert_eq!(get(&app, &thread).await, chosen);

        app.core
            .ingest()
            .with_ingest(|ingest| {
                ingest
                    .db()
                    .conn()
                    .execute("UPDATE conversation_wallpaper SET image=x'000102'", [])
            })
            .await
            .unwrap()
            .unwrap();
        let corrupt = get(&app, &thread).await;
        assert_eq!(corrupt["ok"], true);
        assert!(corrupt["value"]["image"].is_null());
        assert_eq!(
            set(&app, &thread, &corrupt, Some("lagoon")).await["value"]["preset"],
            "lagoon"
        );
        app.shutdown().await;
    }

    #[tokio::test]
    async fn chooser_cannot_set_after_navigation_or_intervening_changes() {
        let mut app = fixture().await;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("synthetic.png");
        fs::write(&file, STANDARD.decode(PNG).unwrap()).unwrap();
        insert(&app, vec![chat("tg", None)]).await;
        let (send, mut dialogs) = mpsc::unbounded_channel();
        app.set_open_file_dialog(Arc::new(Dialog(send)));
        let app = Arc::new(app);
        let thread = thread("tg");
        let before = get(&app, &thread).await;
        let document = FileImportOrigin::default();
        let (reply, callback) = pending(&app, &mut dialogs, &before, document.clone()).await;
        document.close();
        callback(Ok(Some(file.clone())));
        assert_eq!(reply.await.unwrap()["error"]["code"], "unavailable");
        assert_eq!(get(&app, &thread).await, before);

        let (reply, callback) = pending(&app, &mut dialogs, &before, Default::default()).await;
        let interim = set(&app, &thread, &before, Some("slate")).await;
        let reset = set(&app, &thread, &interim, None).await;
        assert_ne!(reset["value"]["revision"], before["value"]["revision"]);
        callback(Ok(Some(file)));
        assert_eq!(reply.await.unwrap()["error"]["code"], "conflict");
        assert_eq!(get(&app, &thread).await, reset);
        app.shutdown().await;
    }
}
