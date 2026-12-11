use super::{super::import::ImportTestPause, *};
use crate::FileImportOrigin;
use base64::{Engine, engine::general_purpose::STANDARD};

async fn call(app: &App, origin: &FileImportOrigin, method: &str, params: Value) -> Value {
    app.request_raw_with_import_origin(
        json!({"method":method,"params":params}).to_string(),
        CancellationToken::new(),
        origin.clone(),
    )
    .await
}

async fn connected(app: &App) {
    tokio::time::timeout(Duration::from_secs(8), async {
        while app
            .core
            .host()
            .connected_account_token("ingress_fixture", "fixture")
            .is_none()
        {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("original fixture's connected epoch");
}

fn begin(f: &Fixture, app: &App, key: &str, size: usize) -> Value {
    let mut params = f.scope(app);
    params["requestKey"] = json!(key);
    params["name"] = json!("pasted.bin");
    params["size"] = json!(size.to_string());
    params
}

fn next(f: &Fixture, app: &App, id: &str) -> Value {
    let mut params = f.scope(app);
    params["importId"] = json!(id);
    params
}

fn chunk(f: &Fixture, app: &App, id: &str, offset: usize, bytes: &[u8]) -> Value {
    let mut params = next(f, app, id);
    params["offset"] = json!(offset.to_string());
    params["chunk"] = json!(STANDARD.encode(bytes));
    params
}

async fn empty_upload(app: &App, dir: &Path) {
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            let empty = std::fs::read_dir(dir).is_ok_and(|mut items| items.next().is_none());
            if empty
                && app.ingress.scan.available_permits() == 1
                && lock(&app.ingress.ledger).import.is_none()
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("anonymous original import drained");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pathless_original_bytes_publish_managed_ready_and_never_admit_a_send() {
    let (f, app) = Fixture::new(caps()).await;
    connected(&app).await;
    let origin = FileImportOrigin::default();
    assert_eq!(
        call(&app, &origin, "inventory", json!({})).await["value"]["composerAccess"]["importFile"],
        true
    );
    let bytes = (0..48 * 1024 + 19)
        .map(|i| (i % 251) as u8)
        .collect::<Vec<_>>();
    let begin = begin(&f, &app, "paste-exact", bytes.len());
    let first = call(&app, &origin, "beginFileImport", begin.clone()).await;
    assert_eq!(first["ok"], true, "{first}");
    let id = first["value"]["importId"].as_str().unwrap();
    assert_eq!(first["value"]["nextOffset"], "0");
    assert_eq!(
        call(&app, &origin, "beginFileImport", begin.clone()).await,
        first
    );
    assert_eq!(
        call(
            &app,
            &origin,
            "beginFileImport",
            self::begin(&f, &app, "held-another", 1)
        )
        .await["error"]["code"],
        "conflict"
    );
    let uploads = app.core.host().config().upload_dir("fixture");
    assert_eq!(std::fs::read_dir(&uploads).unwrap().count(), 0);
    for (offset, part) in [(0, &bytes[..48 * 1024]), (48 * 1024, &bytes[48 * 1024..])] {
        let reply = call(
            &app,
            &origin,
            "appendFileImport",
            chunk(&f, &app, id, offset, part),
        )
        .await;
        assert_eq!(
            reply,
            json!({"ok":true,"value":{"nextOffset":(offset+part.len()).to_string()}})
        );
        assert_eq!(std::fs::read_dir(&uploads).unwrap().count(), 0);
    }
    assert_eq!(
        call(&app, &origin, "beginFileImport", begin).await["error"]["code"],
        "conflict"
    );
    let done = call(&app, &origin, "finishFileImport", next(&f, &app, id)).await;
    assert_eq!(done["ok"], true, "{done}");
    assert_eq!(done["value"]["stageId"], id);
    assert_eq!(done["value"]["name"], "pasted.bin");
    assert_eq!(done["value"]["state"], "ready");
    assert_eq!(done["value"]["bytes"], bytes.len().to_string());
    assert_eq!(
        std::fs::read(uploads.join(id).join("bytes")).unwrap(),
        bytes
    );
    assert_eq!(
        f.page(&app, Some("paste-exact")).await["items"][0],
        done["value"]
    );
    let owner = app
        .core
        .accounts()
        .storage_binding_for("fixture")
        .await
        .unwrap();
    let proof = ch_core::managed_stage::VerifiedStageBinding::verify_ready(
        &owner,
        id,
        fs::MAX_BYTES,
        |_| Ok(()),
    )
    .unwrap();
    assert_eq!(proof.manifest().stage_id, id);
    drop((proof, owner));
    assert!(f.calls().is_empty());
    assert!(app.outbox.list("fixture").unwrap().is_empty());

    assert_eq!(
        call(&app, &origin, "cancelFileImport", next(&f, &app, id)).await,
        json!({"ok":true,"value":null})
    );
    empty_upload(&app, &uploads).await;
    assert_eq!(
        f.page(&app, Some("paste-exact")).await["items"][0]["state"],
        "cancelled"
    );
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn malformed_duplicate_foreign_and_out_of_sequence_appends_write_no_extra_bytes() {
    let (f, app) = Fixture::new(caps()).await;
    connected(&app).await;
    let origin = FileImportOrigin::default();
    let mut injected_path = begin(&f, &app, "unsafe-path", 1);
    injected_path["path"] = json!("/untrusted/renderer/path");
    assert_eq!(
        call(&app, &origin, "beginFileImport", injected_path).await["error"]["code"],
        "invalid_request"
    );
    let first = call(
        &app,
        &origin,
        "beginFileImport",
        begin(&f, &app, "strict-sequence", 3),
    )
    .await;
    assert_eq!(first["ok"], true, "{first}");
    let id = first["value"]["importId"].as_str().unwrap();
    let mut foreign = chunk(&f, &app, id, 0, b"z");
    foreign["thread"]["topicId"] = json!("other-topic");
    assert_eq!(
        call(&app, &origin, "appendFileImport", foreign).await["error"]["code"],
        "not_found"
    );
    for invalid in ["", "YQ", "YR==", "YQ== ", "YQ__"] {
        let mut malformed = chunk(&f, &app, id, 0, b"z");
        malformed["chunk"] = json!(invalid);
        assert_eq!(
            call(&app, &origin, "appendFileImport", malformed).await["error"]["code"],
            "invalid_request"
        );
    }
    let bytes = vec![0; 48 * 1024 + 1];
    assert_eq!(
        call(
            &app,
            &origin,
            "appendFileImport",
            chunk(&f, &app, id, 0, &bytes)
        )
        .await["error"]["code"],
        "invalid_request"
    );
    let mut duplicate_params = next(&f, &app, id).to_string();
    duplicate_params.pop().unwrap();
    let duplicate = format!(
        r#"{{"method":"appendFileImport","params":{duplicate_params},"offset":"0","chunk":"YQ==","ch\u0075nk":"eg=="}}}}"#
    );
    assert_eq!(
        app.request_raw(duplicate.clone()).await["error"]["code"],
        "invalid_request"
    );
    assert!(!crate::valid_file_import_transport_frame(&format!(
        r#"{{"id":"import","request":{duplicate}}}"#
    )));
    assert_eq!(
        call(
            &app,
            &origin,
            "appendFileImport",
            chunk(&f, &app, id, 2, b"z")
        )
        .await["error"]["code"],
        "conflict"
    );
    assert_eq!(
        call(
            &app,
            &origin,
            "appendFileImport",
            chunk(&f, &app, id, 0, b"ab")
        )
        .await["value"]["nextOffset"],
        "2"
    );
    assert_eq!(
        call(
            &app,
            &origin,
            "appendFileImport",
            chunk(&f, &app, id, 0, b"xx")
        )
        .await["error"]["code"],
        "conflict"
    );
    assert_eq!(
        call(&app, &origin, "finishFileImport", next(&f, &app, id)).await["error"]["code"],
        "conflict"
    );
    assert_eq!(
        call(
            &app,
            &origin,
            "appendFileImport",
            chunk(&f, &app, id, 2, b"c")
        )
        .await["value"]["nextOffset"],
        "3"
    );
    assert_eq!(
        call(&app, &origin, "finishFileImport", next(&f, &app, id)).await["ok"],
        true
    );
    assert_eq!(
        std::fs::read(
            app.core
                .host()
                .config()
                .upload_dir("fixture")
                .join(id)
                .join("bytes")
        )
        .unwrap(),
        b"abc"
    );
    assert!(f.calls().is_empty());
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn replaced_thread_cannot_publish_the_original_spool() {
    let (f, app) = Fixture::new(caps()).await;
    connected(&app).await;
    let origin = FileImportOrigin::default();
    let mut original = f;
    original.thread.topic_id = None;
    let first = call(
        &app,
        &origin,
        "beginFileImport",
        begin(&original, &app, "replaced", 3),
    )
    .await;
    assert_eq!(first["ok"], true, "{first}");
    let id = first["value"]["importId"].as_str().unwrap();
    assert_eq!(
        call(
            &app,
            &origin,
            "appendFileImport",
            chunk(&original, &app, id, 0, b"abc")
        )
        .await["ok"],
        true
    );
    app.read(|db| {
        let stored = ch_db::get_conversation(db.conn(), "fixture", "chat")?.unwrap();
        db.conn()
            .execute("DELETE FROM conversation WHERE id=?1", [stored.id])
            .map_err(ch_db::Error::from)?;
        ch_db::insert_conversation(db.conn(), &stored)?;
        Ok(())
    })
    .await
    .unwrap();
    assert_eq!(
        call(&app, &origin, "finishFileImport", next(&original, &app, id)).await["error"]["code"],
        "conflict"
    );
    empty_upload(&app, &app.core.host().config().upload_dir("fixture")).await;
    assert!(original.calls().is_empty());
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancellation_transport_loss_timeout_and_shutdown_drop_the_anonymous_original() {
    let (f, app) = Fixture::new(caps()).await;
    connected(&app).await;
    let uploads = app.core.host().config().upload_dir("fixture");
    for label in ["cancel", "lost", "expiry", "shutdown"] {
        let origin = FileImportOrigin::default();
        let reply = call(&app, &origin, "beginFileImport", begin(&f, &app, label, 12)).await;
        assert_eq!(reply["ok"], true, "{label}: {reply}");
        let id = reply["value"]["importId"].as_str().unwrap();
        assert_eq!(
            call(
                &app,
                &origin,
                "appendFileImport",
                chunk(&f, &app, id, 0, b"abc")
            )
            .await["ok"],
            true
        );
        match label {
            "cancel" => assert_eq!(
                call(&app, &origin, "cancelFileImport", next(&f, &app, id)).await["ok"],
                true
            ),
            "lost" => origin.close(),
            "expiry" => lock(&app.ingress.ledger)
                .import
                .as_ref()
                .unwrap()
                .expire_for_test(),
            _ => app.shutdown().await,
        }
        empty_upload(&app, &uploads).await;
        if label != "shutdown" {
            assert_eq!(
                call(&app, &origin, "finishFileImport", next(&f, &app, id)).await["error"]["code"],
                "not_found"
            );
            assert_eq!(
                f.page(&app, Some(label)).await["items"][0]["state"],
                "cancelled"
            );
        }
    }
    assert!(f.calls().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn cancel_during_original_stage_copy_vetoes_publication_until_actual_worker_drains() {
    let (f, app) = Fixture::new(caps()).await;
    let app = Arc::new(app);
    connected(&app).await;
    let origin = FileImportOrigin::default();
    let first = call(
        &app,
        &origin,
        "beginFileImport",
        begin(&f, &app, "held-copy", 3),
    )
    .await;
    assert_eq!(first["ok"], true, "{first}");
    let id = first["value"]["importId"].as_str().unwrap();
    assert_eq!(
        call(
            &app,
            &origin,
            "appendFileImport",
            chunk(&f, &app, id, 0, b"abc")
        )
        .await["ok"],
        true
    );
    let (reached, rx) = tokio::sync::oneshot::channel();
    let reached = Mutex::new(Some(reached));
    let (release, end) = std::sync::mpsc::channel();
    let end = Mutex::new(end);
    *lock(&app.ingress.checkpoint) = Some(Arc::new(move |point| {
        if point == "import-publication"
            && let Some(signal) = lock(&reached).take()
        {
            let _ = signal.send(());
            lock(&end).recv_timeout(Duration::from_secs(8)).unwrap();
        }
        Ok(())
    }));
    let finish = {
        let app = app.clone();
        let origin = origin.clone();
        let params = next(&f, &app, id);
        tokio::spawn(async move { call(&app, &origin, "finishFileImport", params).await })
    };
    tokio::time::timeout(Duration::from_secs(8), rx)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        call(&app, &origin, "cancelFileImport", next(&f, &app, id)).await["ok"],
        true
    );
    assert!(!finish.is_finished());
    assert_eq!(app.ingress.scan.available_permits(), 0);
    assert!(f.calls().is_empty());
    release.send(()).unwrap();
    assert_eq!(finish.await.unwrap()["error"]["code"], "conflict");
    empty_upload(&app, &app.core.host().config().upload_dir("fixture")).await;
    assert_eq!(
        f.page(&app, Some("held-copy")).await["items"][0]["state"],
        "cancelled"
    );
    app.shutdown().await;
}

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn original_socket(app: Arc<App>) -> (Socket, tokio::task::JoinHandle<()>) {
    use crate::development_transport::{Operations, dispatch_frames_admitted_with_import_origin};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let socket = tokio_tungstenite::accept_async(stream).await.unwrap();
        let admission = app.clone();
        let operations = Operations::new();
        dispatch_frames_admitted_with_import_origin(
            socket,
            app.subscribe_renderer(),
            operations.clone(),
            move |raw, previous| admission.admit_transport_frame_reused(raw, previous),
            move |request, caller, admission, origin| {
                let app = app.clone();
                async move {
                    app.request_with_admitted_liveness(
                        request,
                        caller,
                        admission.with_import_origin(origin),
                    )
                    .await
                }
            },
        )
        .await
        .unwrap();
        operations.drain().await;
    });
    let (ws, _) = tokio_tungstenite::connect_async(format!("ws://{address}"))
        .await
        .unwrap();
    (ws, server)
}

async fn socket_call(ws: &mut Socket, method: &str, params: Value) -> Value {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;
    ws.send(Message::text(
        json!({
            "id":"import","request":{"method":method,"params":params}
        })
        .to_string(),
    ))
    .await
    .unwrap();
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            let frame = ws.next().await.unwrap().unwrap();
            let value: Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
            if value["id"] == "import" {
                break value["reply"].clone();
            }
        }
    })
    .await
    .expect("original socket import reply")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn authenticated_foreign_socket_cannot_replay_append_finish_or_cancel_import() {
    let (f, app) = Fixture::new(caps()).await;
    let app = Arc::new(app);
    connected(&app).await;
    let (mut original, owned) = original_socket(app.clone()).await;
    let (mut foreign, other) = original_socket(app.clone()).await;
    let setup = begin(&f, &app, "owned-socket", 3);
    let begun = socket_call(&mut original, "beginFileImport", setup.clone()).await;
    assert_eq!(begun["ok"], true, "{begun}");
    let id = begun["value"]["importId"].as_str().unwrap();
    assert_eq!(
        socket_call(&mut foreign, "beginFileImport", setup.clone()).await["error"]["code"],
        "conflict"
    );
    assert_eq!(
        socket_call(&mut original, "beginFileImport", setup).await,
        begun
    );

    for (method, params) in [
        ("appendFileImport", chunk(&f, &app, id, 0, b"xyz")),
        ("finishFileImport", next(&f, &app, id)),
        ("cancelFileImport", next(&f, &app, id)),
    ] {
        assert_eq!(
            socket_call(&mut foreign, method, params).await["error"]["code"],
            "not_found"
        );
    }
    let mut legacy_cancel = f.scope(&app);
    legacy_cancel["stageId"] = json!(id);
    assert_eq!(
        socket_call(&mut foreign, "cancelFileSelection", legacy_cancel.clone()).await["error"]["code"],
        "conflict"
    );
    assert_eq!(
        socket_call(
            &mut original,
            "appendFileImport",
            chunk(&f, &app, id, 0, b"abc")
        )
        .await["value"]["nextOffset"],
        "3"
    );
    assert_eq!(
        socket_call(&mut original, "finishFileImport", next(&f, &app, id)).await["value"]["state"],
        "ready"
    );
    assert_eq!(
        socket_call(&mut foreign, "cancelFileImport", next(&f, &app, id)).await["error"]["code"],
        "not_found"
    );
    original.close(None).await.unwrap();
    owned.await.unwrap();
    assert_eq!(
        f.page(&app, Some("owned-socket")).await["items"][0]["state"],
        "ready"
    );
    let uploads = app.core.host().config().upload_dir("fixture");
    assert_eq!(
        std::fs::read(uploads.join(id).join("bytes")).unwrap(),
        b"abc"
    );
    assert_eq!(
        socket_call(&mut foreign, "cancelFileSelection", legacy_cancel).await["ok"],
        true
    );
    empty_upload(&app, &uploads).await;
    foreign.close(None).await.unwrap();
    other.await.unwrap();
    assert!(f.calls().is_empty());
    app.shutdown().await;
}

async fn settlement_step<T>(mode: &str, phase: &str, action: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(8), action)
        .await
        .unwrap_or_else(|_| panic!("byte import {mode}: {phase} did not complete"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn cancellation_or_origin_loss_before_settlement_never_exposes_committed_ready() {
    use tokio::sync::oneshot;

    for mode in ["cancel", "lost"] {
        let (f, app) = settlement_step(mode, "start fixture", Fixture::new(caps())).await;
        let app = Arc::new(app);
        connected(&app).await;
        let origin = FileImportOrigin::default();
        let first = settlement_step(
            mode,
            "begin",
            call(
                &app,
                &origin,
                "beginFileImport",
                begin(&f, &app, "settlement", 3),
            ),
        )
        .await;
        assert_eq!(first["ok"], true, "{first}");
        let id = first["value"]["importId"].as_str().unwrap();
        let appended = settlement_step(
            mode,
            "append",
            call(
                &app,
                &origin,
                "appendFileImport",
                chunk(&f, &app, id, 0, b"abc"),
            ),
        )
        .await;
        assert_eq!(appended["ok"], true);

        let (settlement, reached_settlement) = oneshot::channel();
        let (retirement, reached_retirement) = oneshot::channel();
        let (settle, released_settlement) = oneshot::channel();
        let (retire, released_retirement) = oneshot::channel();
        {
            let mut pauses = lock(&app.ingress.import_test_pauses);
            pauses.settlement = Some(ImportTestPause {
                reached: settlement,
                released: released_settlement,
            });
            pauses.retirement = Some(ImportTestPause {
                reached: retirement,
                released: released_retirement,
            });
        }
        let mut notices = app.subscribe_renderer();
        let pending = {
            let app = app.clone();
            let origin = origin.clone();
            let params = next(&f, &app, id);
            tokio::spawn(async move { call(&app, &origin, "finishFileImport", params).await })
        };
        settlement_step(
            mode,
            "pause at the committed settlement",
            reached_settlement,
        )
        .await
        .expect("committed settlement did not reach its original pause");
        let uploads = app.core.host().config().upload_dir("fixture");
        assert_eq!(
            std::fs::read(uploads.join(id).join("bytes")).unwrap(),
            b"abc"
        );
        let copying =
            settlement_step(mode, "list at settlement", f.page(&app, Some("settlement"))).await;
        assert_eq!(copying["items"][0]["state"], "copying");
        if mode == "cancel" {
            let cancelled = settlement_step(
                mode,
                "explicit cancel",
                call(&app, &origin, "cancelFileImport", next(&f, &app, id)),
            )
            .await;
            assert_eq!(cancelled["ok"], true);
        } else {
            let closed = origin.clone();
            settlement_step(
                mode,
                "close original origin",
                tokio::task::spawn_blocking(move || closed.close()),
            )
            .await
            .expect("original origin closure panicked");
        }
        settle.send(()).unwrap();
        settlement_step(mode, "pause at original retirement", reached_retirement)
            .await
            .expect("original retirement did not reach its pause");
        assert!(!pending.is_finished());
        let cancelling = settlement_step(
            mode,
            "list before retirement",
            f.page(&app, Some("settlement")),
        )
        .await;
        assert_eq!(cancelling["items"][0]["state"], "cancelling");
        let send = settlement_step(
            mode,
            "refuse send before retirement",
            call(&app, &origin, "enqueueFile", f.enqueue(&app, id)),
        )
        .await;
        assert_eq!(send["error"]["code"], "conflict");
        // Observe the invalidations already queued at this held boundary.
        // Unrelated later events cannot prolong this test or move the boundary.
        let buffered = notices.len();
        settlement_step(mode, "inspect queued renderer invalidations", async {
            for _ in 0..buffered {
                if notices.try_recv().is_err() {
                    break;
                }
                assert_ne!(
                    f.page(&app, Some("settlement")).await["items"][0]["state"],
                    "ready"
                );
            }
        })
        .await;
        retire.send(()).unwrap();
        let reply = settlement_step(mode, "finish original physical retirement", pending)
            .await
            .unwrap();
        assert_eq!(reply["error"]["code"], "conflict", "{reply}");
        empty_upload(&app, &uploads).await;
        let retired =
            settlement_step(mode, "list retired stage", f.page(&app, Some("settlement"))).await;
        assert_eq!(retired["items"][0]["state"], "cancelled");
        let stage_id = id.to_owned();
        let history = settlement_step(
            mode,
            "read retirement receipt",
            app.read(move |db| {
                Ok(db
                    .conn()
                    .query_row(
                        "SELECT
                EXISTS(SELECT 1 FROM managed_stage_publication WHERE stage_id=?1),
                EXISTS(SELECT 1 FROM managed_ready_receipt WHERE stage_id=?1)",
                        [stage_id],
                        |row| Ok((row.get::<_, bool>(0)?, row.get::<_, bool>(1)?)),
                    )
                    .map_err(ch_db::Error::from)?)
            }),
        )
        .await
        .unwrap();
        assert_eq!(history, (false, true));
        assert!(f.calls().is_empty());
        assert!(app.outbox.list("fixture").unwrap().is_empty());
        settlement_step(mode, "shutdown fixture", app.shutdown()).await;
    }
}

const VOICE: &[u8] = include_bytes!("../../tests/fixtures/voice-tone.ogg");

async fn voice_import(f: &Fixture, app: &App, bytes: &[u8]) -> Value {
    let origin = FileImportOrigin::default();
    let mut params = begin(f, app, "voice-test", bytes.len());
    params["purpose"] = json!("voice");
    params["name"] = json!("voice.ogg");
    let started = call(app, &origin, "beginFileImport", params).await;
    assert_eq!(started["ok"], true, "{started}");
    let id = started["value"]["importId"].as_str().unwrap();
    let appended = call(app, &origin, "appendFileImport", chunk(f, app, id, 0, bytes)).await;
    assert_eq!(appended["ok"], true, "{appended}");
    call(app, &origin, "finishFileImport", next(f, app, id)).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn durable_voice_purpose_and_exact_reply_reach_the_original_native_writer() {
    let mut capabilities = caps();
    capabilities["send.voice"] = json!(true);
    let (f, app) = Fixture::new(capabilities).await;
    connected(&app).await;
    let ready = voice_import(&f, &app, VOICE).await;
    assert_eq!(ready["ok"], true, "{ready}");
    assert_eq!(ready["value"]["voice"], true);
    assert_eq!(ready["value"]["state"], "ready");
    assert_eq!(ready["value"]["format"], "other");
    let id = ready["value"]["stageId"].as_str().unwrap();
    assert!(app.outbox.list("fixture").unwrap().is_empty());
    assert!(f.calls().is_empty());
    app.shutdown().await;
    drop(app);
    let app = f.reopen().await;
    connected(&app).await;
    let recovered = f.page(&app, None).await;
    assert_eq!(recovered["items"][0]["stageId"], id);
    assert_eq!(recovered["items"][0]["voice"], true);
    assert_eq!(super::call(&app, "enqueueFile", f.enqueue(&app, id)).await["error"]["code"], "unsupported");

    let thread = f.thread.clone();
    let row = app.read(move |db| {
        let c = ch_db::get_conversation(db.conn(), &thread.account_id, &thread.chat_id)?.unwrap();
        Ok(ch_db::insert_message(db.conn(), &ch_db::MessageRow {
            conversation_id: c.id, message_id: "voice-parent".into(), topic_id: thread.topic_id,
            direction: "in".into(), sent_at: 1, created_at: 1, text: Some("Reply here".into()),
            ..Default::default()
        })?)
    }).await.unwrap();
    let history = super::call(&app, "history", json!({"thread":f.thread,"window":{"kind":"latest"},"limit":32})).await;
    assert!(history["value"]["ownerContext"].is_object(), "{history}");
    let mut params = f.scope(&app);
    params["stageId"] = json!(id);
    params["replyTo"] = json!({"messageId":"voice-parent","rowKey":row.to_string(),
        "ownerContext":history["value"]["ownerContext"]});
    let mut foreign = params.clone();
    foreign["thread"]["topicId"] = json!("other-topic");
    assert_eq!(super::call(&app, "enqueueVoice", foreign).await["error"]["code"], "conflict");
    let mut extra = params.clone();
    extra["duration"] = json!(12);
    assert_eq!(super::call(&app, "enqueueVoice", extra).await["error"]["code"], "invalid_request");
    assert!(f.calls().is_empty());
    assert!(app.outbox.list("fixture").unwrap().is_empty());

    let admitted = super::call(&app, "enqueueVoice", params.clone()).await;
    assert_eq!(admitted["ok"], true, "{admitted}");
    assert_eq!(admitted["value"]["voice"], true);
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let rows = app.outbox.list("fixture").unwrap();
            if rows.iter().any(|row| row.state == ch_core::outbox::OutboxState::Sent) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }).await.expect("verified original native voice settlement");
    let bytes = VOICE.iter().map(|byte| format!("{byte:02x}")).collect::<Vec<_>>().join("");
    assert_eq!(f.calls(), vec![json!({"account_id":"fixture","chat_id":"chat","topic_id":"topic",
        "filename":"voice.ogg","kind":"voice","mime":"audio/ogg","duration":1,"body":bytes,
        "reply_to":{"message_id":"voice-parent"}})]);
    let repeated = super::call(&app, "enqueueVoice", params).await;
    assert_eq!(repeated["value"]["state"], "enqueued", "{repeated}");
    assert_eq!(f.calls().len(), 1);
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn corrupt_voice_and_parameterized_voice_capability_cannot_publish_or_send() {
    let mut capabilities = caps();
    capabilities["send.voice"] = json!({"version":1});
    let (f, app) = Fixture::new(capabilities).await;
    connected(&app).await;
    let origin = FileImportOrigin::default();
    let mut params = begin(&f, &app, "unsupported-voice", VOICE.len());
    params["purpose"] = json!("voice");
    assert_eq!(call(&app, &origin, "beginFileImport", params).await["error"]["code"], "unsupported");
    app.shutdown().await;

    let mut capabilities = caps();
    capabilities["send.voice"] = json!(true);
    let (f, app) = Fixture::new(capabilities).await;
    connected(&app).await;
    let mut bytes = VOICE.to_vec();
    *bytes.last_mut().unwrap() ^= 1;
    let malformed = voice_import(&f, &app, &bytes).await;
    assert_eq!(malformed["error"]["code"], "invalid_request", "{malformed}");
    assert!(f.calls().is_empty());
    assert!(app.outbox.list("fixture").unwrap().is_empty());
    empty_upload(&app, &app.core.host().config().upload_dir("fixture")).await;
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn lost_original_caller_and_idle_deadline_inside_voice_validation_publish_no_birth() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    for expire in [false, true] {
        let mut capabilities = caps();
        capabilities["send.voice"] = json!(true);
        let (f, app) = Fixture::new(capabilities).await;
        let app = Arc::new(app);
        connected(&app).await;
        let origin = FileImportOrigin::default();
        let mut params = begin(&f, &app, "voice-held", VOICE.len());
        params["purpose"] = json!("voice");
        let started = call(&app, &origin, "beginFileImport", params).await;
        assert_eq!(started["ok"], true, "{started}");
        let id = started["value"]["importId"].as_str().unwrap();
        assert_eq!(call(&app, &origin, "appendFileImport", chunk(&f, &app, id, 0, VOICE)).await["ok"], true);

        let (reached, at_second_page) = tokio::sync::oneshot::channel();
        let reached = Mutex::new(Some(reached));
        let (release, wait) = std::sync::mpsc::channel();
        let wait = Mutex::new(wait);
        let validation_points = AtomicUsize::new(0);
        *lock(&app.ingress.checkpoint) = Some(Arc::new(move |point| {
            if point == "voice-validation"
                && validation_points.fetch_add(1, Ordering::Relaxed) == 1
            {
                lock(&reached).take().unwrap().send(()).unwrap();
                lock(&wait).recv_timeout(Duration::from_secs(8)).unwrap();
            }
            Ok(())
        }));
        let finish = {
            let app = app.clone();
            let origin = origin.clone();
            let params = next(&f, &app, id);
            tokio::spawn(async move { call(&app, &origin, "finishFileImport", params).await })
        };
        tokio::time::timeout(Duration::from_secs(8), at_second_page).await.unwrap().unwrap();
        let uploads = app.core.host().config().upload_dir("fixture");
        assert!(!uploads.join(id).join("bytes").exists());
        if expire {
            lock(&app.ingress.ledger).import.as_ref().unwrap().expire_for_test();
        } else {
            origin.close();
        }
        assert!(!finish.is_finished());
        assert_eq!(app.ingress.scan.available_permits(), 0);
        release.send(()).unwrap();

        let result = finish.await.unwrap();
        assert_eq!(result["error"]["code"], "conflict", "{result}");
        assert!(result["error"].get("outcomeUnknown").is_none());
        empty_upload(&app, &uploads).await;
        assert!(!lock(&app.ingress.ledger).unsettled_charge);
        let count: i64 = app.read(|db| {
            Ok(db.conn().query_row("SELECT count(*) FROM managed_stage_publication", [], |row| row.get(0))
                .map_err(ch_db::Error::from)?)
        }).await.unwrap();
        assert_eq!(count, 0);
        assert!(f.calls().is_empty());
        assert!(app.outbox.list("fixture").unwrap().is_empty());
        app.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn video_note_stage_recovery_never_downgrades_and_sends_exact_capture_once() {
    use sha2::{Digest, Sha256};
    let bytes = include_bytes!("../../../../sdk/python/tests/fixtures/webkitgtk-round-video.mp4");
    let mut capabilities = caps();
    capabilities["send.video_note"] = json!(true);
    let (f, app) = Fixture::new(capabilities).await;
    connected(&app).await;
    let origin = FileImportOrigin::default();
    let mut params = begin(&f, &app, "round-video", bytes.len());
    params["purpose"] = json!("video_note");
    params["name"] = json!("video-note.mp4");
    let received = call(&app, &origin, "beginFileImport", params).await;
    assert_eq!(received["ok"], true, "{received}");
    let id = received["value"]["importId"].as_str().unwrap();
    let part = call(&app, &origin, "appendFileImport", chunk(&f, &app, id, 0, bytes)).await;
    assert_eq!(part["ok"], true, "{part}");
    let ready = call(&app, &origin, "finishFileImport", next(&f, &app, id)).await;
    assert_eq!(ready["ok"], true, "{ready}");
    assert_eq!(ready["value"]["videoNote"], true);
    assert_eq!(ready["value"]["state"], "ready");
    assert!(f.calls().is_empty());
    assert!(app.outbox.list("fixture").unwrap().is_empty());
    app.shutdown().await;
    drop(app);
    let app = f.reopen().await;
    connected(&app).await;
    let recovered = f.page(&app, None).await;
    assert_eq!(recovered["items"][0]["stageId"], id);
    assert_eq!(recovered["items"][0]["videoNote"], true);
    assert!(recovered["items"][0].get("voice").is_none());
    let refused = super::call(&app, "enqueueFile", f.enqueue(&app, id)).await;
    assert_eq!(refused["error"]["code"], "unsupported", "{refused}");

    let thread = f.thread.clone();
    let row = app.read(move |db| {
        let c = ch_db::get_conversation(db.conn(), &thread.account_id, &thread.chat_id)?.unwrap();
        Ok(ch_db::insert_message(db.conn(), &ch_db::MessageRow {
            conversation_id: c.id, message_id: "note-parent".into(), topic_id: thread.topic_id,
            direction: "in".into(), sent_at: 1, created_at: 1, text: Some("Reply here".into()),
            ..Default::default()
        })?)
    }).await.unwrap();
    let history = super::call(&app, "history", json!({"thread":f.thread,"window":{"kind":"latest"},"limit":32})).await;
    assert!(history["value"]["ownerContext"].is_object(), "{history}");
    let mut final_params = f.scope(&app);
    final_params["stageId"] = json!(id);
    final_params["replyTo"] = json!({"messageId":"note-parent", "rowKey":row.to_string(),
        "ownerContext":history["value"]["ownerContext"]});
    assert_eq!(super::call(&app, "enqueueVoice", final_params.clone()).await["error"]["code"], "unsupported");
    let mut forged = final_params.clone();
    forged["duration"] = json!(10);
    assert_eq!(super::call(&app, "enqueueVideoNote", forged).await["error"]["code"], "invalid_request");
    assert!(f.calls().is_empty());
    let accepted = super::call(&app, "enqueueVideoNote", final_params.clone()).await;
    assert_eq!(accepted["value"]["videoNote"], true, "{accepted}");
    tokio::time::timeout(Duration::from_secs(10), async {
        while !app.outbox.list("fixture").unwrap().iter().any(|item| item.state == ch_core::outbox::OutboxState::Sent) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }).await.expect("original video note native settlement");
    let expected = json!({"account_id":"fixture","chat_id":"chat","topic_id":"topic",
        "filename":"video-note.mp4","kind":"video_note","mime":"video/mp4","duration":1,
        "bodyHash":format!("{:x}",Sha256::digest(bytes)),"reply_to":{"message_id":"note-parent"}});
    assert_eq!(f.calls(), vec![expected]);
    let repeated = super::call(&app, "enqueueVideoNote", final_params).await;
    assert_eq!(repeated["value"]["state"], "enqueued", "{repeated}");
    assert_eq!(f.calls().len(), 1);
    app.shutdown().await;
}
