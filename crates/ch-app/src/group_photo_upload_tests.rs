//! Cloud-only isolated bridge/actual NDJSON/private bytes and guard regressions.
use super::*;
use crate::{OpenFileDialog, SaveDialogCallback, wire::Request};
use ch_core::{
    host::MemorySecretStore,
    runtime::{CoreConfig, NewAccount, SpecDefaults},
};
use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};
struct Dialog {
    path: PathBuf,
    calls: AtomicUsize,
}
impl OpenFileDialog for Dialog {
    fn choose_open(&self, cb: SaveDialogCallback) {
        self.calls.fetch_add(1, Ordering::SeqCst);
        cb(Ok(Some(self.path.clone())));
    }
}
#[derive(Default)]
struct Held(Mutex<Option<SaveDialogCallback>>);
impl OpenFileDialog for Held {
    fn choose_open(&self, cb: SaveDialogCallback) {
        *self.0.lock().unwrap() = Some(cb);
    }
}
async fn bounded_wait<T>(f: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(8), f)
        .await
        .unwrap()
}
async fn wait(mut p: impl FnMut() -> bool) {
    bounded_wait(async {
        while !p() {
            tokio::task::yield_now().await;
        }
    })
    .await;
}
async fn call(app: &App, method: &str, params: Value) -> Value {
    app.request(json!({"method":method,"params":params})).await
}
fn decode_base64(value: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for q in value.as_bytes().as_chunks::<4>().0 {
        let digit = |b: u8| -> u32 {
            match b {
                b'A'..=b'Z' => (b - b'A') as u32,
                b'a'..=b'z' => (b - b'a' + 26) as u32,
                b'0'..=b'9' => (b - b'0' + 52) as u32,
                b'+' => 62,
                b'/' => 63,
                b'=' => 0,
                _ => panic!("noncanonical transport"),
            }
        };
        let bits = (digit(q[0]) << 18) | (digit(q[1]) << 12) | (digit(q[2]) << 6) | digit(q[3]);
        out.push((bits >> 16) as u8);
        if q[2] != b'=' {
            out.push((bits >> 8) as u8);
        }
        if q[3] != b'=' {
            out.push(bits as u8);
        }
    }
    out
}
fn crc(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for b in data {
        crc ^= *b as u32;
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb88320u32.wrapping_mul(crc & 1));
        }
    }
    !crc
}
// Simple stored-DEFLATE PNG fixture encoder only, never a production decoder.
fn image() -> Vec<u8> {
    fn chunk(out: &mut Vec<u8>, name: &[u8; 4], body: &[u8]) {
        out.extend_from_slice(&(body.len() as u32).to_be_bytes());
        out.extend_from_slice(name);
        out.extend_from_slice(body);
        let mut data = name.to_vec();
        data.extend_from_slice(body);
        out.extend_from_slice(&crc(&data).to_be_bytes());
    }
    let mut raw = Vec::new();
    for y in 0..160 {
        raw.push(0);
        for x in 0..160 {
            raw.extend_from_slice(&[
                if x < 80 { 255 } else { 0 },
                if y < 80 { 255 } else { 0 },
                if x == 0 || y == 159 { 255 } else { 0 },
            ]);
        }
    }
    let mut z = vec![0x78, 0x01];
    let count = raw.len().div_ceil(65535);
    for (i, c) in raw.chunks(65535).enumerate() {
        let n = c.len() as u16;
        z.push(if i + 1 == count { 1 } else { 0 });
        z.extend_from_slice(&n.to_le_bytes());
        z.extend_from_slice(&(!n).to_le_bytes());
        z.extend_from_slice(c);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for c in &raw {
        a = (a + *c as u32) % 65521;
        b = (b + a) % 65521;
    }
    z.extend_from_slice(&((b << 16) | a).to_be_bytes());
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&160u32.to_be_bytes());
    ihdr.extend_from_slice(&160u32.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &z);
    chunk(&mut out, b"IEND", &[]);
    out
}
async fn fixture(mode: &str) -> (Arc<App>, Thread, tempfile::TempDir, Arc<Dialog>) {
    let root = tempfile::tempdir().unwrap();
    let source = tempfile::tempdir().unwrap();
    let path = source.path().join("Original square.png");
    std::fs::write(&path, image()).unwrap();
    let plugin = root.path().join("plugins/photo_fixture");
    std::fs::create_dir_all(&plugin).unwrap();
    let script =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/group_photo_upload_plugin.py");
    std::fs::write(plugin.join("plugin.json"),json!({"id":"photo_fixture","name":"Synthetic","version":"0.0.0","api_version":"1.8.0","entry":["python3","-B","-s",script,mode],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
    let mut config = CoreConfig::new(root.path(), Arc::new(MemorySecretStore::new()));
    config.host.env.insert(
        "CH_GROUP_TRACE".into(),
        root.path()
            .join("trace.jsonl")
            .to_string_lossy()
            .into_owned(),
    );
    config.host.timeout_scale = 0.1;
    for key in [
        "CH_DATA_DIR",
        "HOME",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_CACHE_HOME",
        "XDG_STATE_HOME",
        "XDG_RUNTIME_DIR",
    ] {
        let p = root.path().join(key);
        std::fs::create_dir_all(&p).unwrap();
        config
            .host
            .env
            .insert(key.into(), p.to_string_lossy().into_owned());
    }
    let mut app = App::open(config, Some(root)).await.unwrap();
    let dialog = Arc::new(Dialog {
        path,
        calls: AtomicUsize::new(0),
    });
    app.set_open_file_dialog(dialog.clone());
    app.core.accounts().set_spec_defaults(SpecDefaults {
        ghost: true,
        ..Default::default()
    });
    app.core
        .accounts()
        .add(NewAccount::new("photo_fixture").id("owner"))
        .await
        .unwrap();
    let app = Arc::new(app);
    wait(|| {
        app.core
            .host()
            .account("photo_fixture", "owner")
            .is_some_and(|a| a.me.is_some() && a.phase == ch_core::host::AccountPhase::Running)
    })
    .await;
    app.core
        .ingest()
        .with_ingest(|ingest| -> ch_db::Result<()> {
            let tx = ingest.db().transaction()?;
            ch_db::insert_conversation(
                &tx,
                &ConversationRow {
                    account_id: "owner".into(),
                    chat_id: "group".into(),
                    kind: "group".into(),
                    title: Some("Original group".into()),
                    created_at: 1,
                    ..Default::default()
                },
            )?;
            tx.commit()?;
            Ok(())
        })
        .await
        .unwrap()
        .unwrap();
    (
        app,
        Thread {
            account_id: "owner".into(),
            chat_id: "group".into(),
            topic_id: None,
        },
        source,
        dialog,
    )
}
async fn selected(app: &App, t: &Thread, key: &str) -> Value {
    let started = call(
        app,
        "startGroupPhotoSelection",
        json!({"thread":t,"requestKey":key}),
    )
    .await;
    assert_eq!(started["ok"], true, "{started}");
    bounded_wait(async {
        loop {
            let value = call(
                app,
                "getGroupPhotoSelection",
                json!({"thread":t,"requestKey":key}),
            )
            .await;
            let state = value["value"]["state"]
                .as_str()
                .unwrap_or("error")
                .to_owned();
            if !matches!(state.as_str(), "choosing" | "copying") {
                assert_eq!(state, "ready", "{value}");
                break value["value"].clone();
            }
            tokio::task::yield_now().await;
        }
    })
    .await
}
fn trace_records(bytes: &[u8]) -> Vec<Value> {
    // The fixture appends buffered JSON + newline. A concurrent read may stop
    // inside that write; only the newline commits a record, including UTF-8.
    bytes
        .split_inclusive(|b| *b == b'\n')
        .take_while(|line| line.ends_with(b"\n"))
        .map(|line| serde_json::from_slice(line).expect("invalid committed trace record"))
        .collect()
}
fn trace(app: &App) -> Vec<Value> {
    trace_records(&std::fs::read(app.core.data_dir().join("trace.jsonl")).unwrap_or_default())
}
#[test]
fn trace_waits_for_newline_before_decoding_an_appended_record() {
    let first = json!({"phase":"parent"});
    let second = json!({"phase":"bytes","label":"Картинка"});
    let mut bytes = format!("{first}\n").into_bytes();
    let appended = format!("{second}\n").into_bytes();
    for byte in appended {
        assert_eq!(trace_records(&bytes), vec![first.clone()]);
        bytes.push(byte);
    }
    assert_eq!(trace_records(&bytes), vec![first, second]);
}
#[test]
#[should_panic(expected = "invalid committed trace record")]
fn malformed_newline_committed_trace_record_still_fails() {
    trace_records(b"{\"phase\":\"parent\"}\n{\"phase\":\"broken\n");
}
fn no_messages(app: &App) {
    for table in [
        "message",
        "outbox",
        "managed_dispatch",
        "managed_sent_receipt",
        "managed_source_retirement",
    ] {
        let n: i64 = app
            .core
            .open_db()
            .unwrap()
            .conn()
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0, "{table}");
    }
}
#[test]
fn seven_closed_requests_require_all_fields_and_literal_null_topic() {
    let t = json!({"accountId":"a","chatId":"g","topicId":null});
    let id = "1".repeat(32);
    let context = "2".repeat(32);
    for (method, p) in [
        (
            "startGroupPhotoSelection",
            json!({"thread":t,"requestKey":"request"}),
        ),
        (
            "getGroupPhotoSelection",
            json!({"thread":t,"requestKey":"request"}),
        ),
        (
            "cancelGroupPhotoSelection",
            json!({"thread":t,"selection":id}),
        ),
        (
            "discardGroupPhotoSelection",
            json!({"thread":t,"selection":id}),
        ),
        (
            "readGroupPhotoSelection",
            json!({"thread":t,"selection":id,"offset":0,"length":1}),
        ),
        (
            "previewGroupPhotoUpload",
            json!({"thread":t,"selection":id}),
        ),
        (
            "uploadGroupPhoto",
            json!({"thread":t,"selection":id,"context":context}),
        ),
    ] {
        let request =
            |v: Value| serde_json::from_value::<Request>(json!({"method":method,"params":v}));
        assert!(request(p.clone()).is_ok());
        for k in p.as_object().unwrap().keys() {
            let mut q = p.clone();
            q.as_object_mut().unwrap().remove(k);
            assert!(request(q).is_err(), "{method}/{k}");
        }
        let mut q = p.clone();
        q["thread"].as_object_mut().unwrap().remove("topicId");
        assert!(request(q).is_err());
        for k in ["path", "digest", "source", "force", "crop", "extra"] {
            let mut q = p.clone();
            q[k] = Value::Null;
            assert!(request(q).is_err());
        }
    }
    for (offset, length) in [
        (json!(-1), json!(1)),
        (json!(0.0), json!(1)),
        (json!(true), json!(1)),
        (json!(0), json!(false)),
    ] {
        assert!(serde_json::from_value::<Request>(json!({"method":"readGroupPhotoSelection","params":{"thread":t,"selection":id,"offset":offset,"length":length}})).is_err());
    }
    let raw = format!(
        r#"{{"id":"photo","request":{{"method":"uploadGroupPhoto","params":{{"thread":{{"accountId":"a","chatId":"g","topicId":null}},"selection":"{id}","context":"{context}"}}}}}}"#
    );
    assert!(crate::valid_group_photo_transport_frame(&raw));
    for raw in [
        raw.replace("\"context\":", "\"context\":\"discarded\",\"context\":"),
        raw.replace("\"topicId\":null", "\"topicId\":null,\"topicId\":null"),
        raw.replace("\"request\":", "\"id\":\"duplicate\",\"request\":"),
    ] {
        assert!(!crate::valid_group_photo_transport_frame(&raw));
    }
    assert_eq!(UPLOAD_TTL, Duration::from_secs(600));
    assert_eq!(TTL, Duration::from_secs(60));
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn exact_original_png_receipt_ranges_metadata_review_and_one_final_without_message_artifacts()
{
    let (app, t, _source, dialog) = fixture("valid").await;
    let ready = selected(&app, &t, "one").await;
    let id = ready["selection"].as_str().unwrap();
    assert_eq!(ready.as_object().unwrap().len(), 8);
    assert_eq!(ready["width"], 160);
    assert_eq!(ready["height"], 160);
    assert!(ready["error"].is_null());
    assert_eq!(
        call(
            &app,
            "startGroupPhotoSelection",
            json!({"thread":t,"requestKey":"one"})
        )
        .await["value"],
        ready
    );
    assert_eq!(dialog.calls.load(Ordering::SeqCst), 1);
    let original = image();
    let mut all = Vec::new();
    for offset in (0..original.len()).step_by(65536) {
        let length = 65536.min(original.len() - offset);
        let r = call(
            &app,
            "readGroupPhotoSelection",
            json!({"thread":t,"selection":id,"offset":offset,"length":length}),
        )
        .await;
        assert_eq!(r["ok"], true, "{r}");
        assert_eq!(r["value"]["selection"], id);
        assert_eq!(r["value"]["total"], original.len());
        assert_eq!(r["value"]["eof"], offset + length == original.len());
        all.extend_from_slice(&decode_base64(r["value"]["bytesBase64"].as_str().unwrap()));
    }
    assert_eq!(all, original);
    for (offset, length) in [(0, 0), (0, 65537), (original.len(), 1)] {
        assert_eq!(
            call(
                &app,
                "readGroupPhotoSelection",
                json!({"thread":t,"selection":id,"offset":offset,"length":length})
            )
            .await["ok"],
            false
        );
    }
    std::fs::write(&dialog.path, b"Original user file changed after copy").unwrap();
    let p = call(
        &app,
        "previewGroupPhotoUpload",
        json!({"thread":t,"selection":id}),
    )
    .await;
    assert_eq!(p["ok"], true, "{p}");
    assert_eq!(p["value"]["name"], "Original square.png");
    assert_eq!(p["value"]["operation"], "replace");
    assert!(app.chat_flags.state().accounts.is_empty());
    assert_eq!(app.chat_flags.slots.available_permits(), 4);
    // Real Ready exclusion can be independently reacquired through human review.
    let binding = app
        .core
        .accounts()
        .storage_binding_for("owner")
        .await
        .unwrap();
    let proof = app
        .core
        .stage_publisher()
        .verify_group_photo_ready(binding, id.into())
        .await
        .unwrap();
    drop(proof);
    let context = p["value"]["context"].clone();
    let before = app.chat_flags.state().photo_upload[context.as_str().unwrap()].expires;
    let result = call(
        &app,
        "uploadGroupPhoto",
        json!({"thread":t,"selection":id,"context":context}),
    )
    .await;
    assert_eq!(result, json!({"ok":true,"value":null}));
    assert!(before <= Instant::now() + UPLOAD_TTL);
    let bytes = trace(&app)
        .into_iter()
        .find(|r| r["phase"] == "bytes")
        .unwrap();
    assert_eq!(
        bytes["hex"],
        original
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    );
    assert_eq!(
        call(
            &app,
            "uploadGroupPhoto",
            json!({"thread":t,"selection":id,"context":context})
        )
        .await["ok"],
        false
    );
    assert!(
        trace(&app)
            .iter()
            .filter(|r| r["phase"] == "parent")
            .all(|r| r["keys"] == json!(["account_id", "chat_id", "path"]))
    );
    no_messages(&app);
    app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn deliberate_preview_reuses_only_original_origin_and_original_deadline_is_not_renewed_on_read_or_submit()
 {
    let (app, t, _source, _dialog) = fixture("absent").await;
    let ready = selected(&app, &t, "deadline").await;
    let id = ready["selection"].as_str().unwrap();
    let first = call(
        &app,
        "previewGroupPhotoUpload",
        json!({"thread":t,"selection":id}),
    )
    .await;
    assert_eq!(first["ok"], true, "{first}");
    assert_eq!(first["value"]["operation"], "set");
    let second = call(
        &app,
        "previewGroupPhotoUpload",
        json!({"thread":t,"selection":id}),
    )
    .await;
    assert_eq!(second["ok"], true, "{second}");
    assert_ne!(first["value"]["context"], second["value"]["context"]);
    let key = second["value"]["context"].as_str().unwrap();
    let expires = app.chat_flags.state().photo_upload[key].expires;
    assert_eq!(
        call(
            &app,
            "readGroupPhotoSelection",
            json!({"thread":t,"selection":id,"offset":0,"length":8})
        )
        .await["ok"],
        true
    );
    assert_eq!(app.chat_flags.state().photo_upload[key].expires, expires);
    app.chat_flags
        .state()
        .photo_upload
        .get_mut(key)
        .unwrap()
        .expires = Instant::now() - Duration::from_secs(1);
    assert_eq!(
        call(
            &app,
            "uploadGroupPhoto",
            json!({"thread":t,"selection":id,"context":key})
        )
        .await["ok"],
        false
    );
    assert!(
        !trace(&app)
            .iter()
            .any(|r| r["method"] == "group.edit_photo")
    );
    no_messages(&app);
    app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn lost_caller_keeps_real_actual_settings_account_thread_and_storage_until_original_native_completion()
 {
    let (app, t, _source, _dialog) = fixture("hold").await;
    let ready = selected(&app, &t, "hold").await;
    let selection = ready["selection"].as_str().unwrap().to_owned();
    let p = call(
        &app,
        "previewGroupPhotoUpload",
        json!({"thread":t,"selection":selection}),
    )
    .await;
    assert_eq!(p["ok"], true, "{p}");
    let context = p["value"]["context"].as_str().unwrap().to_owned();
    let a = app.clone();
    let params = json!({"thread":t,"selection":selection,"context":context});
    let work = tokio::spawn(async move { call(&a, "uploadGroupPhoto", params).await });
    wait(|| trace(&app).iter().any(|r| r["phase"] == "bytes")).await;
    work.abort();
    let _ = work.await;
    assert_eq!(app.chat_flags.slots.available_permits(), 3);
    assert!(app.chat_flags.state().accounts.contains("owner"));
    assert_eq!(
        self::call(
            &app,
            "previewGroupPhotoUpload",
            json!({"thread":t,"selection":selection})
        )
        .await["ok"],
        false
    );
    // The actual original peer completes its retained final only on this unrelated
    // command. Caller/oneshot loss itself did not settle the photo worker.
    let _: Value = app
        .core
        .host()
        .call(
            "photo_fixture",
            "messages.fetch_recent",
            &json!({"account_id":"owner","chat_id":"release","limit":1}),
        )
        .await
        .unwrap();
    wait(|| app.chat_flags.slots.available_permits() == 4).await;
    assert!(app.chat_flags.state().accounts.is_empty());
    assert_eq!(
        app.chat_flags.state().photo_receipts[&context].status,
        "unknown"
    );
    no_messages(&app);
    app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn malformed_final_never_releases_actual_lane_until_owned_process_drains_and_never_grants_prefinal_notice()
 {
    let (app, t, _source, _dialog) = fixture("malformed").await;
    let ready = selected(&app, &t, "malformed").await;
    let id = ready["selection"].clone();
    let p = call(
        &app,
        "previewGroupPhotoUpload",
        json!({"thread":t,"selection":id}),
    )
    .await;
    let reply = call(
        &app,
        "uploadGroupPhoto",
        json!({"thread":t,"selection":id,"context":p["value"]["context"]}),
    )
    .await;
    assert_eq!(reply["error"]["outcomeUnknown"], true);
    assert!(reply["error"].get("groupPhotoUpload").is_none());
    assert_eq!(app.chat_flags.slots.available_permits(), 3);
    app.core
        .host()
        .restart_plugin("photo_fixture")
        .await
        .unwrap();
    wait(|| app.chat_flags.slots.available_permits() == 4).await;
    no_messages(&app);
    app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn only_genuine_closed_settled_prefinal_detail_survives_the_app_transport() {
    for mode in ["error_valid", "error_bad", "error_contradictory"] {
        let (app, t, _source, _dialog) = fixture(mode).await;
        let ready = selected(&app, &t, "error").await;
        let id = ready["selection"].clone();
        let p = call(
            &app,
            "previewGroupPhotoUpload",
            json!({"thread":t,"selection":id}),
        )
        .await;
        let result = call(
            &app,
            "uploadGroupPhoto",
            json!({"thread":t,"selection":id,"context":p["value"]["context"]}),
        )
        .await;
        assert_eq!(result["ok"], false);
        assert_eq!(result["error"]["retrySafe"], false);
        if mode == "error_valid" {
            assert_eq!(
                result["error"]["groupPhotoUpload"],
                json!({"version":1,"phase":"upload_only","finalDispatched":false,"retrySafe":false})
            );
            assert!(result["error"].get("outcomeUnknown").is_none());
        } else {
            assert_eq!(result["error"]["outcomeUnknown"], true);
            assert!(result["error"].get("groupPhotoUpload").is_none());
        }
        no_messages(&app);
        app.shutdown().await;
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn selected_manifest_drift_row_loss_and_shared64_join_capacity_refuse_without_source_or_message_repair()
 {
    let (app, t, _source, _dialog) = fixture("valid").await;
    let ready = selected(&app, &t, "drift").await;
    let id = ready["selection"].as_str().unwrap();
    // Allocate before deliberately corrupting the first source: its retained
    // fingerprint negative correctly blocks later copies in the shared catalog.
    let other = selected(&app, &t, "capacity").await;
    assert_ne!(other["selection"], ready["selection"]);
    let p = call(
        &app,
        "previewGroupPhotoUpload",
        json!({"thread":t,"selection":id}),
    )
    .await;
    assert_eq!(p["ok"], true, "{p}");
    let context = p["value"]["context"].clone();
    let path = app
        .core
        .host()
        .config()
        .upload_dir("owner")
        .join(id)
        .join("bytes");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::fs::write(&path, b"Changed stage").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o400)).unwrap();
    assert_eq!(
        call(
            &app,
            "uploadGroupPhoto",
            json!({"thread":t,"selection":id,"context":context})
        )
        .await["ok"],
        false
    );
    assert!(!trace(&app).iter().any(|r| r["phase"] == "bytes"));
    // Unknowns occupy the SAME ninth-family budget as live join pages/pairs.
    {
        let mut s = app.chat_flags.state();
        for n in s.photo_receipts.len()..64 {
            s.photo_receipts
                .insert(format!("unknown-{n}"), Receipt { status: "unknown" });
        }
        assert!(s.group_proof_count() >= 64);
        s.prune_group_proofs();
        assert_eq!(s.photo_receipts.len(), 64);
    }
    assert_eq!(
        call(
            &app,
            "previewGroupPhotoUpload",
            json!({"thread":t,"selection":other["selection"]})
        )
        .await["ok"],
        false
    );
    assert_eq!(
        call(
            &app,
            "readGroupJoinRequests",
            json!({"thread":t,"limit":32,"cursor":null})
        )
        .await["ok"],
        false
    );
    {
        let s = app.chat_flags.state();
        assert_eq!(s.photo_receipts.len(), 64);
        assert_eq!(s.group_proof_count(), 64);
        assert!(s.photo_upload.is_empty());
        assert!(s.join_requests.is_empty());
    }
    // The preexisting intact selection is still readable at the proof ceiling;
    // the following refusal must therefore depend on losing its original row.
    let readable = call(
        &app,
        "readGroupPhotoSelection",
        json!({"thread":t,"selection":other["selection"],"offset":0,"length":8}),
    )
    .await;
    assert_eq!(readable["ok"], true, "{readable}");
    app.core
        .ingest()
        .with_ingest(|ingest| -> ch_db::Result<()> {
            ingest.db().conn().execute(
                "DELETE FROM conversation WHERE account_id='owner' AND chat_id='group'",
                [],
            )?;
            Ok(())
        })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        call(
            &app,
            "readGroupPhotoSelection",
            json!({"thread":t,"selection":other["selection"],"offset":0,"length":8})
        )
        .await["ok"],
        false
    );
    no_messages(&app);
    app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn complete_decoder_failure_and_explicit_genuine_ready_discard_do_not_enter_message_ingress()
{
    let (app, t, _source, dialog) = fixture("valid").await;
    // Prefix recognition is insufficient: this signature-only file never Ready.
    std::fs::write(&dialog.path, b"\x89PNG\r\n\x1a\n").unwrap();
    let started = call(
        &app,
        "startGroupPhotoSelection",
        json!({"thread":t,"requestKey":"broken"}),
    )
    .await;
    assert_eq!(started["ok"], true);
    bounded_wait(async {
        loop {
            let r = call(
                &app,
                "getGroupPhotoSelection",
                json!({"thread":t,"requestKey":"broken"}),
            )
            .await;
            if r["value"]["state"] == "failed" {
                assert_eq!(r["value"]["error"], "invalid_image");
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await;
    std::fs::write(&dialog.path, image()).unwrap();
    let ready = selected(&app, &t, "discard").await;
    let id = ready["selection"].clone();
    let path = app
        .core
        .host()
        .config()
        .upload_dir("owner")
        .join(id.as_str().unwrap());
    let result = call(
        &app,
        "discardGroupPhotoSelection",
        json!({"thread":t,"selection":id}),
    )
    .await;
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(result["value"]["state"], "cancelled");
    assert!(!path.exists());
    assert_eq!(
        call(
            &app,
            "getGroupPhotoSelection",
            json!({"thread":t,"requestKey":"discard"})
        )
        .await["value"]["state"],
        "cancelled"
    );
    no_messages(&app);
    app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn chooser_receipt_holds_no_storage_lease_and_cancel_or_original_run_loss_never_adopts_late_callback()
 {
    let (mut_app, t, _source, dialog) = fixture("valid").await;
    // Install the same setup-only provider surface used by the real reserved
    // authenticated native dialog; no path field is accepted by the bridge.
    let held = Arc::new(Held::default());
    mut_app.ingress.install(held.clone());
    let app = mut_app;
    let p = json!({"thread":t,"requestKey":"held"});
    let start = call(&app, "startGroupPhotoSelection", p.clone()).await;
    assert_eq!(start["ok"], true, "{start}");
    let id = start["value"]["selection"].clone();
    wait(|| held.0.lock().unwrap().is_some()).await;
    let original = app
        .core
        .accounts()
        .storage_observation_for("owner")
        .await
        .unwrap();
    assert!(app.chat_flags.state().accounts.is_empty());
    assert_eq!(app.chat_flags.slots.available_permits(), 4);
    assert_eq!(
        call(&app, "startGroupPhotoSelection", p).await["value"]["selection"],
        id
    );
    assert_eq!(
        call(
            &app,
            "cancelGroupPhotoSelection",
            json!({"thread":t,"selection":id})
        )
        .await["ok"],
        true
    );
    let callback = held.0.lock().unwrap().take().unwrap();
    callback(Ok(Some(dialog.path.clone())));
    wait(|| {
        app.ingress
            .get_photo_sync_for_test(&t, "held")
            .is_some_and(|s| matches!(s.as_str(), "cancelled" | "failed"))
    })
    .await;
    assert!(
        !app.core
            .host()
            .config()
            .upload_dir("owner")
            .join(id.as_str().unwrap())
            .exists()
    );
    // A replacement running interval cannot retarget an original receipt.
    let pending = call(
        &app,
        "startGroupPhotoSelection",
        json!({"thread":t,"requestKey":"remove-during-chooser"}),
    )
    .await;
    assert_eq!(pending["ok"], true, "{pending}");
    wait(|| held.0.lock().unwrap().is_some()).await;
    bounded_wait(app.core.accounts().remove("owner"))
        .await
        .unwrap();
    assert!(original.is_revoked());
    let callback = held.0.lock().unwrap().take().unwrap();
    callback(Ok(Some(dialog.path.clone())));
    assert_eq!(
        call(
            &app,
            "getGroupPhotoSelection",
            json!({"thread":t,"requestKey":"held"})
        )
        .await["ok"],
        false
    );
    no_messages(&app);
    app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn malformed_support_or_preview_never_issues_upload_proof_and_join_reads_invalidate_in_both_directions()
 {
    for mode in [
        "bad_support",
        "descriptor",
        "bad_title",
        "preview_extra",
        "preview_missing",
    ] {
        let (app, t, _source, dialog) = fixture(mode).await;
        if mode == "bad_support" {
            let reply = call(
                &app,
                "startGroupPhotoSelection",
                json!({"thread":t,"requestKey":"support"}),
            )
            .await;
            assert_eq!(reply["ok"], false);
            assert_eq!(dialog.calls.load(Ordering::SeqCst), 0);
        } else {
            let ready = selected(&app, &t, "bad-preview").await;
            let reply = call(
                &app,
                "previewGroupPhotoUpload",
                json!({"thread":t,"selection":ready["selection"]}),
            )
            .await;
            assert_eq!(reply["ok"], false, "{mode}/{reply}");
            assert!(app.chat_flags.state().photo_upload.is_empty());
        }
        assert!(
            !trace(&app)
                .iter()
                .any(|r| r["method"] == "group.edit_photo")
        );
        no_messages(&app);
        app.shutdown().await;
    }
    let (app, t, _source, _dialog) = fixture("valid").await;
    let ready = selected(&app, &t, "siblings").await;
    let id = ready["selection"].clone();
    let p = call(
        &app,
        "previewGroupPhotoUpload",
        json!({"thread":t,"selection":id}),
    )
    .await;
    assert_eq!(p["ok"], true, "{p}");
    let joins = call(
        &app,
        "readGroupJoinRequests",
        json!({"thread":t,"limit":32,"cursor":null}),
    )
    .await;
    assert_eq!(joins["ok"], true, "{joins}");
    assert!(app.chat_flags.state().photo_upload.is_empty());
    assert_eq!(app.chat_flags.state().join_requests.len(), 2);
    let pair = call(
        &app,
        "checkGroupJoinRequest",
        json!({"thread":t,"userId":"200","selectionContext":joins["value"]["selectionContext"]}),
    )
    .await;
    assert_eq!(pair["ok"], true, "{pair}");
    assert_eq!(app.chat_flags.state().join_requests.len(), 1);
    let p = call(
        &app,
        "previewGroupPhotoUpload",
        json!({"thread":t,"selection":id}),
    )
    .await;
    assert_eq!(p["ok"], true, "{p}");
    assert!(app.chat_flags.state().join_requests.is_empty());
    no_messages(&app);
    app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn shared_sixteen_retained_sources_and_session_key_ceiling_do_not_create_an_extra_photo_budget()
 {
    let (app, t, _source, dialog) = fixture("valid").await;
    for n in 0..16 {
        let ready = selected(&app, &t, &format!("source-{n}")).await;
        assert_eq!(ready["size"], image().len());
    }
    let reply = call(
        &app,
        "startGroupPhotoSelection",
        json!({"thread":t,"requestKey":"source-17"}),
    )
    .await;
    assert_eq!(reply["ok"], false);
    assert_eq!(dialog.calls.load(Ordering::SeqCst), 16);
    // Existing chooser receipts and photo receipts consume one shared 4096-key
    // session budget; synthetic old receipts do not grant any source authority.
    let stages = call(
        &app,
        "listFileStages",
        json!({"thread":t,"requestKey":null,"cursor":null}),
    )
    .await;
    assert_eq!(stages["ok"], true, "{stages}");
    let file = call(
        &app,
        "startFileSelection",
        json!({"thread":t,"sessionId":stages["value"]["sessionId"],"requestKey":"ordinary-file"}),
    )
    .await;
    assert_eq!(file["ok"], false);
    assert_eq!(dialog.calls.load(Ordering::SeqCst), 16);
    app.shutdown().await;
    let (app, t, _source, dialog) = fixture("valid").await;
    app.ingress.fill_photo_request_keys_for_test();
    assert_eq!(
        call(
            &app,
            "startGroupPhotoSelection",
            json!({"thread":t,"requestKey":"new-key"})
        )
        .await["ok"],
        false
    );
    assert_eq!(dialog.calls.load(Ordering::SeqCst), 0);
    no_messages(&app);
    app.shutdown().await;
}
#[test]
fn synthetic_local_error_cannot_masquerade_as_original_correlated_prefinal_settlement() {
    let mut error = ch_protocol::ErrorObject::new(ch_protocol::ErrorCode::Unavailable, "Synthetic");
    let mut data = ch_protocol::ErrorData::new(ch_protocol::ErrorCode::Unavailable);
    data.extra.insert(
        "group_photo_upload".into(),
        json!({"version":1,"phase":"before_remote","final_dispatched":false,"retry_safe":false}),
    );
    error.data = Some(data);
    assert!(matches!(
        native_failure(&HostError::rpc(error.clone())),
        Failure::OutcomeUnknown
    ));
    assert!(matches!(
        native_failure(&HostError::PhotoSettled(Box::new(error.clone()))),
        Failure::PhotoBeforeRemote
    ));
    error
        .data
        .as_mut()
        .unwrap()
        .extra
        .insert("outcomeUnknown".into(), Value::Bool(true));
    assert!(matches!(
        native_failure(&HostError::PhotoSettled(Box::new(error))),
        Failure::OutcomeUnknown
    ));
}
