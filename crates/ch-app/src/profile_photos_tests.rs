//! Real isolated App/Host and actual purpose-file reader regressions (cloud only).
use super::*;
use crate::{App, CachedMediaRequest};
use ch_core::{
    host::MemorySecretStore,
    runtime::{CoreConfig, NewAccount, SpecDefaults},
};
use ch_db::{ConversationRow, MessageRow, TopicRow};
use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::{
        Condvar,
        atomic::{AtomicUsize, Ordering},
    },
};
const PNG: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../app/src-tauri/icons/icon.png"
));
fn config(root: &Path) -> CoreConfig {
    let mut config = CoreConfig::new(root, Arc::new(MemorySecretStore::new()));
    config.host.shutdown_grace = Duration::from_millis(100);
    config.host.exit_grace = Duration::from_millis(100);
    config.host.env.insert(
        "CH_PROFILE_PHOTOS_TRACE".into(),
        root.join("trace.jsonl").to_string_lossy().into_owned(),
    );
    for key in [
        "CH_DATA_DIR",
        "HOME",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_STATE_HOME",
        "XDG_CACHE_HOME",
        "XDG_RUNTIME_DIR",
    ] {
        let path = root.join(key);
        std::fs::create_dir_all(&path).unwrap();
        config
            .host
            .env
            .insert(key.into(), path.to_string_lossy().into_owned());
    }
    config
}
async fn bounded<T>(future: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(8), future)
        .await
        .expect("isolated profile photo checkpoint")
}
async fn wait(mut condition: impl FnMut() -> bool) {
    bounded(async {
        while !condition() {
            tokio::task::yield_now().await;
        }
    })
    .await;
}
async fn fixture(mode: &str) -> (PathBuf, Arc<App>, Thread, Value) {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().to_owned();
    let folder = root.join("plugins/photo_fixture");
    std::fs::create_dir_all(&folder).unwrap();
    let script =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/profile_photos_plugin.py");
    std::fs::write(folder.join("plugin.json"),json!({"id":"photo_fixture","name":"Synthetic profile photos","version":"0.0.1","api_version":"1.11.0","entry":["python3","-B","-s",script,mode],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
    let app = Arc::new(App::open(config(&root), Some(temp)).await.unwrap());
    app.core.accounts().set_spec_defaults(SpecDefaults {
        ghost: true,
        ..Default::default()
    });
    let mut startup = app.core.subscribe();
    app.core
        .accounts()
        .add(NewAccount::new("photo_fixture").id("owner"))
        .await
        .unwrap();
    bounded(async {
        loop {
            if let CoreChange::Ingested { applied, .. } = startup.recv().await.unwrap()
                && applied.account_id == "owner"
                && applied.event == "status"
            {
                break;
            }
        }
    })
    .await;
    let cache = app.core.host().config().cache_dir("owner");
    std::fs::create_dir_all(&cache).unwrap();
    let path = cache.join("photo.png");
    std::fs::write(&path, PNG).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
    let thread = Thread {
        account_id: "owner".into(),
        chat_id: "chat".into(),
        topic_id: None,
    };
    // Seed on the same writer as startup ingestion and reference backfill.
    let row = app
        .core
        .ingest()
        .with_ingest(|ingest| -> ch_db::Result<i64> {
            let tx = ingest.db().transaction()?;
            let chat = ch_db::insert_conversation(
                &tx,
                &ConversationRow {
                    account_id: "owner".into(),
                    chat_id: "chat".into(),
                    kind: "group".into(),
                    created_at: 1,
                    ..Default::default()
                },
            )?;
            ch_db::insert_topic(
                &tx,
                &TopicRow {
                    conversation_id: chat,
                    topic_id: "topic".into(),
                    created_at: 1,
                    ..Default::default()
                },
            )?;
            let row = ch_db::insert_message(
                &tx,
                &MessageRow {
                    conversation_id: chat,
                    message_id: "message".into(),
                    topic_id: Some("topic".into()),
                    direction: "in".into(),
                    sender_id: Some("2".into()),
                    created_at: 1,
                    sent_at: 1,
                    ..Default::default()
                },
            )?;
            tx.commit().map_err(ch_db::Error::from)?;
            Ok(row)
        })
        .await
        .expect("isolated profile fixture writer")
        .expect("isolated conversation, topic, and message seed");
    let page = call(
        &app,
        "history",
        json!({"thread":thread,"window":{"kind":"latest"},"limit":32}),
    )
    .await;
    assert_eq!(page["ok"], true, "{page}");
    let selection = json!({"messageId":"message","rowKey":row.to_string(),"ownerContext":page["value"]["ownerContext"]});
    (root, app, thread, selection)
}
async fn call(app: &App, method: &str, params: Value) -> Value {
    app.request(json!({"method":method,"params":params})).await
}
async fn own(app: &App) -> Value {
    call(app, "getOwnProfile", json!({"accountId":"owner"})).await
}
async fn sender(app: &App, thread: &Thread, selection: &Value) -> Value {
    call(
        app,
        "getSenderProfile",
        json!({"thread":thread,"selection":selection}),
    )
    .await
}
async fn lookup(app: &App) -> Value {
    call(
        app,
        "lookupUsername",
        json!({"accountId":"owner","username":"@literal_alias"}),
    )
    .await
}
async fn open(app: &App, view: &Value) -> Value {
    call(
        app,
        "openProfilePhoto",
        json!({"accountId":"owner","photoContext":view["value"]["photoContext"]}),
    )
    .await
}
async fn close(app: &App, id: &str) {
    assert_eq!(
        call(app, "closeCachedMedia", json!({"sessionId":id})).await["ok"],
        true
    );
}
async fn read(app: &App, id: &str) -> crate::CachedMediaResponse {
    app.cached_media_response(CachedMediaRequest {
        session_id: id.into(),
        range: None,
        head: false,
    })
    .await
}
fn session(value: &Value) -> String {
    assert_eq!(value["ok"], true, "{value}");
    value["value"]["descriptor"]["sessionId"]
        .as_str()
        .expect("actual image descriptor")
        .into()
}
fn trace(app: &App) -> Vec<Value> {
    std::fs::read_to_string(app.core.data_dir().join("trace.jsonl"))
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}
fn count(app: &App, method: &str) -> usize {
    trace(app)
        .iter()
        .filter(|row| row["method"] == method)
        .count()
}
async fn control(app: &App, action: &str) {
    let _: Value = app
        .core
        .host()
        .call(
            "photo_fixture",
            "messages.fetch_recent",
            &json!({"account_id":"owner","chat_id":action,"limit":1}),
        )
        .await
        .unwrap();
}
async fn footprint(app: &App) -> Vec<i64> {
    app.read(|db| {
        let mut rows = Vec::new();
        for table in ["message", "media_file", "outbox", "platform_handle"] {
            rows.push(
                db.conn()
                    .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
                    .map_err(ch_db::Error::from)?,
            );
        }
        Ok(rows)
    })
    .await
    .unwrap()
}
#[test]
fn exact_photo_wire_has_only_two_required_nonnullable_fields_and_canonical_numeric_targets() {
    for params in [
        json!({"accountId":"owner"}),
        json!({"accountId":"owner","photoContext":null}),
        json!({"photoContext":"proof"}),
        json!({"accountId":"owner","photoContext":"proof","userId":"2"}),
        json!({"accountId":"owner","photoContext":"proof","path":"/file"}),
    ] {
        assert!(
            serde_json::from_value::<crate::wire::Request>(
                json!({"method":"openProfilePhoto","params":params})
            )
            .is_err()
        );
    }
    for id in [
        "",
        "0",
        "-1",
        "01",
        "+1",
        "1.0",
        "1e0",
        "9223372036854775808",
        "user",
    ] {
        assert!(!user(id), "{id}");
    }
    assert!(user("9223372036854775807"));
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn genuine_own_sender_lookup_issue_independent_proofs_and_actual_private_descriptor_bytes() {
    let (_root, app, thread, selection) = fixture("good").await;
    let before = footprint(&app).await;
    for source in ["own", "sender", "lookup"] {
        // Each admission can revoke an earlier self photo. Open the exact
        // observation before admitting the next independent profile read.
        let view = match source {
            "own" => own(&app).await,
            "sender" => sender(&app, &thread, &selection).await,
            _ => lookup(&app).await,
        };
        assert_eq!(view["ok"], true, "{view}");
        assert!(view["value"]["photoContext"].is_string());
        let result = open(&app, &view).await;
        let id = session(&result);
        let value = &result["value"];
        assert_eq!(value.as_object().unwrap().len(), 3);
        assert_eq!(value["descriptor"].as_object().unwrap().len(), 4);
        assert_eq!(value["descriptor"]["kind"], "image");
        assert_eq!(value["descriptor"]["mime"], "image/png");
        assert_eq!(value["descriptor"]["byteLength"], PNG.len().to_string());
        assert_eq!(read(&app, &id).await.body, PNG);
        assert!(!result.to_string().contains("photo.png"));
        close(&app, &id).await;
        assert_eq!(read(&app, &id).await.status, 404);
    }
    let calls = trace(&app)
        .into_iter()
        .filter(|r| r["method"] == "profile.photos")
        .collect::<Vec<_>>();
    assert_eq!(calls.len(), 3);
    assert_eq!(
        calls
            .iter()
            .map(|r| r["params"]["user_id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["1", "2", "2"]
    );
    for row in calls {
        assert_eq!(row["params"].as_object().unwrap().len(), 3);
        assert_eq!(row["params"]["limit"], 1);
    }
    assert_eq!(footprint(&app).await, before);
    app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn unsupported_unknown_self_wrong_own_and_unknown_contact_classification_never_issue_authority()
 {
    for mode in [
        "no-cap",
        "object-cap",
        "unknown-self",
        "nonnumeric-self",
        "foreign-own",
        "bot",
        "deleted",
        "unknown-bot",
        "unknown-deleted",
    ] {
        let (_root, app, _, _) = fixture(mode).await;
        let view = if matches!(mode, "bot" | "deleted" | "unknown-bot" | "unknown-deleted") {
            lookup(&app).await
        } else {
            own(&app).await
        };
        assert_eq!(view["ok"], true, "{mode}: {view}");
        assert!(
            view["value"]
                .as_object()
                .unwrap()
                .contains_key("photoContext")
        );
        assert!(view["value"]["photoContext"].is_null(), "{mode}: {view}");
        assert_eq!(count(&app, "profile.photos"), 0);
        app.shutdown().await;
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn genuine_empty_is_exact_null_but_native_refusal_is_an_error_without_mutation_outcome() {
    for mode in ["empty", "refused"] {
        let (_root, app, _, _) = fixture(mode).await;
        let view = own(&app).await;
        let result = open(&app, &view).await;
        if mode == "empty" {
            assert_eq!(result["ok"], true, "{result}");
            assert_eq!(
                result["value"],
                json!({"accountId":"owner","userId":"1","descriptor":null})
            );
        } else {
            assert_eq!(result["ok"], false);
            assert!(result["error"].get("outcomeUnknown").is_none());
        }
        app.shutdown().await;
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn purpose_foreign_expired_and_raw_duplicate_requests_refuse_before_native_dispatch() {
    let (_root, app, thread, selection) = fixture("good").await;
    let view = sender(&app, &thread, &selection).await;
    assert_ne!(view["value"]["photoContext"], view["value"]["userContext"]);
    assert_ne!(
        view["value"]["photoContext"],
        view["value"]["contactContext"]
    );
    for context in [
        "0".repeat(32),
        view["value"]["userContext"].as_str().unwrap().into(),
        view["value"]["contactContext"].as_str().unwrap().into(),
    ] {
        assert_eq!(
            call(
                &app,
                "openProfilePhoto",
                json!({"accountId":"owner","photoContext":context})
            )
            .await["ok"],
            false
        );
    }
    assert_eq!(
        call(
            &app,
            "openProfilePhoto",
            json!({"accountId":"foreign","photoContext":view["value"]["photoContext"]})
        )
        .await["ok"],
        false
    );
    assert_eq!(app.request_raw(r#"{"method":"openProfilePhoto","params":{"accountId":"owner","photoContext":"first","photoContext":"second"}}"#.into()).await["ok"],false);
    let context = view["value"]["photoContext"].as_str().unwrap();
    lock(&app.pinned.photo_contexts)
        .entries
        .get_mut(context)
        .unwrap()
        .expires = Instant::now() - Duration::from_secs(1);
    assert_eq!(open(&app, &view).await["ok"], false);
    assert_eq!(count(&app, "profile.photos"), 0);
    app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn registry_has_fixed_128_lifetime_no_live_eviction_and_installed_view_ignores_admission_expiry()
 {
    let (_root, app, thread, selection) = fixture("good").await;
    // Own-profile admission intentionally replaces self-photo authority. Fill
    // the same photo registry with independent non-self sender observations.
    let first = sender(&app, &thread, &selection).await;
    let key = first["value"]["photoContext"].as_str().unwrap();
    let expires = lock(&app.pinned.photo_contexts).entries[key].expires;
    for _ in 1..128 {
        assert!(sender(&app, &thread, &selection).await["value"]["photoContext"].is_string());
    }
    assert!(sender(&app, &thread, &selection).await["value"]["photoContext"].is_null());
    assert_eq!(lock(&app.pinned.photo_contexts).entries.len(), 128);
    assert_eq!(
        lock(&app.pinned.photo_contexts).entries[key].expires,
        expires
    );
    let id = session(&open(&app, &first).await);
    lock(&app.pinned.photo_contexts)
        .entries
        .get_mut(key)
        .unwrap()
        .expires = Instant::now() - Duration::from_secs(1);
    assert_eq!(open(&app, &first).await["ok"], false);
    assert_eq!(read(&app, &id).await.status, 200);
    close(&app, &id).await;
    app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn actual_file_root_links_container_pixel_trailing_and_replacement_checks_feed_profile_purpose()
 {
    for mode in [
        "foreign-path",
        "symlink",
        "hardlink",
        "empty",
        "oversize",
        "crc",
        "trailing",
        "html",
        "animated",
        "pixels",
        "replace",
        "mode",
    ] {
        let (_root, app, _, _) = fixture(if mode == "foreign-path" { mode } else { "good" }).await;
        let view = own(&app).await;
        let file = app
            .core
            .host()
            .config()
            .cache_dir("owner")
            .join("photo.png");
        match mode {
            "foreign-path" => {
                std::fs::write(
                    file.parent().unwrap().parent().unwrap().join("outside.png"),
                    PNG,
                )
                .unwrap();
            }
            "symlink" => {
                let actual = file.with_file_name("real.png");
                std::fs::rename(&file, &actual).unwrap();
                std::os::unix::fs::symlink(actual, &file).unwrap();
            }
            "hardlink" => std::fs::hard_link(&file, file.with_file_name("alias.png")).unwrap(),
            "empty" => std::fs::write(&file, []).unwrap(),
            "oversize" => std::fs::OpenOptions::new()
                .write(true)
                .open(&file)
                .unwrap()
                .set_len(2097153)
                .unwrap(),
            "crc" => {
                let mut b = PNG.to_vec();
                b[30] ^= 1;
                std::fs::write(&file, b).unwrap();
            }
            "trailing" => {
                let mut b = PNG.to_vec();
                b.push(0);
                std::fs::write(&file, b).unwrap();
            }
            "html" => std::fs::write(&file, b"<svg><script>literal</script></svg>").unwrap(),
            "animated" => {
                let mut b = PNG.to_vec();
                let at = b.len() - 12;
                b.splice(at..at, chunk(b"acTL", &[0; 8]));
                std::fs::write(&file, b).unwrap();
            }
            "pixels" => {
                let mut header = 10000u32.to_be_bytes().to_vec();
                header.extend(10000u32.to_be_bytes());
                header.extend([8, 6, 0, 0, 0]);
                let mut b = PNG.to_vec();
                b.splice(8..33, chunk(b"IHDR", &header));
                std::fs::write(&file, b).unwrap();
            }
            _ => {}
        }
        if matches!(mode, "replace" | "mode") {
            let id = session(&open(&app, &view).await);
            if mode == "replace" {
                let replacement = file.with_file_name("new.png");
                std::fs::write(&replacement, PNG).unwrap();
                std::fs::rename(replacement, &file).unwrap();
            } else {
                std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o400)).unwrap();
            }
            assert_ne!(read(&app, &id).await.status, 200);
            close(&app, &id).await;
        } else {
            assert_eq!(open(&app, &view).await["ok"], false, "{mode}");
        }
        app.shutdown().await;
    }
}
fn chunk(tag: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut out = (body.len() as u32).to_be_bytes().to_vec();
    out.extend(tag);
    out.extend(body);
    let mut crc = !0u32;
    for byte in &out[4..] {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ if crc & 1 == 1 { 0xedb8_8320 } else { 0 };
        }
    }
    out.extend((!crc).to_be_bytes());
    out
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn sender_original_row_topic_generation_and_admitted_related_user_action_revoke_bytes() {
    for field in [
        "sender_id",
        "sent_at",
        "created_at",
        "topic_birth",
        "deleted_at",
        "user_action",
    ] {
        let (_root, app, thread, selection) = fixture("good").await;
        let view = sender(&app, &thread, &selection).await;
        let id = session(&open(&app, &view).await);
        if field == "user_action" {
            assert_eq!(call(&app,"setUserBlocked",json!({"accountId":"owner","userId":"2","userContext":view["value"]["userContext"],"blocked":true})).await["ok"],true);
        } else {
            app.read(move |db| {
                let sql = match field {
                    "sender_id" => "UPDATE message SET sender_id='3' WHERE message_id='message'",
                    "sent_at" => "UPDATE message SET sent_at=sent_at+1 WHERE message_id='message'",
                    "created_at" => {
                        "UPDATE message SET created_at=created_at+1 WHERE message_id='message'"
                    }
                    "topic_birth" => {
                        "UPDATE topic SET created_at=created_at+1 WHERE topic_id='topic'"
                    }
                    _ => "UPDATE message SET deleted_at=123 WHERE message_id='message'",
                };
                db.conn().execute(sql, []).map_err(ch_db::Error::from)?;
                Ok(())
            })
            .await
            .unwrap();
        }
        assert_ne!(read(&app, &id).await.status, 200, "{field}");
        assert_eq!(open(&app, &view).await["ok"], false);
        close(&app, &id).await;
        app.shutdown().await;
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn original_cursor_vetoes_sender_delete_restore_and_clear_topic_retirement_even_with_equal_metadata()
 {
    for change in [
        Change::MessagesDeleted {
            chat_id: "chat".into(),
            message_ids: vec!["message".into()],
            tombstoned: true,
        },
        Change::TopicsUpserted {
            chat_id: "chat".into(),
            created: vec![],
            updated: vec![],
            gone: vec!["topic".into()],
        },
        Change::ConversationUpserted {
            chat_id: "chat".into(),
            created: false,
        },
    ] {
        let (_root, app, thread, selection) = fixture("good").await;
        let view = sender(&app, &thread, &selection).await;
        let id = session(&open(&app, &view).await);
        app.core.bus().publish_local(
            "synthetic-retirement",
            Applied {
                account_id: "owner".into(),
                event: "local.history_clear".into(),
                changes: vec![change],
                ..Default::default()
            },
        );
        assert_ne!(read(&app, &id).await.status, 200);
        assert_eq!(open(&app, &view).await["ok"], false);
        close(&app, &id).await;
        app.shutdown().await;
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn actual_profile_and_history_viewers_share_two_sessions_without_evicting_original() {
    let (_root, app, thread, selection) = fixture("good").await;
    let view = own(&app).await;
    let path = app
        .core
        .host()
        .config()
        .cache_dir("owner")
        .join("photo.png");
    app.core
        .ingest()
        .with_ingest(move |ingest| -> ch_db::Result<()> {
            let tx = ingest.db().transaction()?;
            let chat = ch_db::conversation_rowid(&tx, "owner", "chat")?.unwrap();
            let mut row = ch_db::get_message(&tx, chat, "message")?.unwrap();
            row.media = Some(serde_json::from_value(json!({"kind":"photo","path":path})).unwrap());
            assert!(ch_db::update_message(&tx, &row)?);
            tx.commit().map_err(ch_db::Error::from)
        })
        .await
        .expect("isolated History fixture writer")
        .expect("isolated History cached photo seed");
    let history = call(
        &app,
        "openCachedMedia",
        json!({"thread":thread,"selection":selection}),
    )
    .await;
    assert_eq!(history["ok"], true, "{history}");
    let old = history["value"]["sessionId"].as_str().unwrap();
    let id = session(&open(&app, &view).await);
    assert_eq!(open(&app, &view).await["ok"], false);
    assert_eq!(read(&app, old).await.status, 200);
    assert_eq!(read(&app, &id).await.status, 200);
    close(&app, old).await;
    close(&app, &id).await;
    app.shutdown().await;
}
#[derive(Default)]
struct Gate {
    count: AtomicUsize,
    open: Mutex<bool>,
    wake: Condvar,
}
impl Gate {
    fn hold(&self) {
        self.count.fetch_add(1, Ordering::SeqCst);
        let mut open = lock(&self.open);
        while !*open {
            open = self
                .wake
                .wait(open)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
    }
    fn release(&self) {
        *lock(&self.open) = true;
        self.wake.notify_all();
    }
    async fn reached(&self) {
        wait(|| self.count.load(Ordering::SeqCst) > 0).await;
    }
}
struct Checkpoint(Arc<Gate>);
impl Drop for Checkpoint {
    fn drop(&mut self) {
        self.0.release();
    }
}
fn checkpoint(app: &App, phase: &'static str, media: bool) -> Checkpoint {
    let gate = Arc::new(Gate::default());
    let held = gate.clone();
    if media {
        app.cached_media.test_checkpoint(Some(Arc::new(move |p| {
            if p == phase {
                held.hold();
            }
        })));
    } else {
        *lock(&app.pinned.checkpoint) = Some(Arc::new(move |p| {
            if p == phase {
                held.hold();
            }
        }));
    }
    Checkpoint(gate)
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn caller_loss_and_malformed_reply_retain_same_four_actual_metadata_jobs_until_late_settlement()
 {
    for mode in ["hold", "malformed-hold", "unknown-error"] {
        let (_root, app, _, _) = fixture(mode).await;
        let view = own(&app).await;
        let mut callers = Vec::new();
        for index in 0..4 {
            let original = app.clone();
            let view = view.clone();
            callers.push(tokio::spawn(async move { open(&original, &view).await }));
            wait(|| count(&app, "profile.photos") == index + 1).await;
        }
        for caller in callers {
            caller.abort();
            let _ = caller.await;
        }
        assert_eq!(app.pinned.slots.available_permits(), 0);
        assert_eq!(own(&app).await["error"]["code"], "conflict");
        assert_eq!(count(&app, "profile.photos"), 4);
        control(&app, "release").await;
        wait(|| app.pinned.slots.available_permits() == 4).await;
        assert_eq!(count(&app, "profile.photos"), 4);
        assert!(own(&app).await["value"]["photoContext"].is_string());
        app.shutdown().await;
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn lost_open_caller_during_actual_fd_work_keeps_metadata_owner_then_closes_unadopted_session()
{
    let (_root, app, _, _) = fixture("good").await;
    let view = own(&app).await;
    let gate = checkpoint(&app, "thumbnail_chunk", true);
    let original = app.clone();
    let call = tokio::spawn(async move { open(&original, &view).await });
    gate.0.reached().await;
    call.abort();
    let _ = call.await;
    assert_eq!(app.pinned.slots.available_permits(), 3);
    gate.0.release();
    wait(|| app.pinned.slots.available_permits() == 4).await;
    app.cached_media.test_checkpoint(None);
    app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn original_self_aba_and_source_change_during_held_result_cannot_adopt_late_photo() {
    for action in ["self-aba", "delete"] {
        let (_root, app, thread, selection) = fixture("hold").await;
        let view = sender(&app, &thread, &selection).await;
        let original = app.clone();
        let task = tokio::spawn(async move { open(&original, &view).await });
        wait(|| count(&app, "profile.photos") == 1).await;
        control(&app, action).await;
        control(&app, "release").await;
        assert_eq!(bounded(task).await.unwrap()["ok"], false);
        app.shutdown().await;
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn lost_shutdown_waiter_initiates_actual_host_exit_before_waiting_retained_photo_slots() {
    let (root, app, _, _) = fixture("malformed-hold").await;
    let view = own(&app).await;
    let original = app.clone();
    let call = tokio::spawn(async move { open(&original, &view).await });
    wait(|| count(&app, "profile.photos") == 1).await;
    call.abort();
    let _ = call.await;
    assert_eq!(app.pinned.slots.available_permits(), 3);
    let original = app.clone();
    let shutdown = tokio::spawn(async move { original.shutdown().await });
    wait(|| app.pinned.stop.is_cancelled()).await;
    shutdown.abort();
    let _ = shutdown.await;
    bounded(app.shutdown()).await;
    assert_eq!(app.pinned.slots.available_permits(), 4);
    assert!(trace(&app).iter().any(|r| r["method"] == "shutdown"));
    let demo = app._demo.clone();
    drop(app);
    let reopened = App::open(config(&root), None).await.unwrap();
    reopened.shutdown().await;
    drop(reopened);
    drop(demo);
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn held_original_db_or_fd_worker_keeps_core_and_directory_owned_through_lost_shutdown_waiter()
{
    for (phase, media) in [("profile_photo_check", false), ("thumbnail_chunk", true)] {
        let (root, app, _, _) = fixture("good").await;
        let view = own(&app).await;
        let gate = checkpoint(&app, phase, media);
        let original = app.clone();
        let call = tokio::spawn(async move { open(&original, &view).await });
        gate.0.reached().await;
        call.abort();
        let _ = call.await;
        let original = app.clone();
        let shutdown = tokio::spawn(async move { original.shutdown().await });
        wait(|| app.pinned.stop.is_cancelled()).await;
        shutdown.abort();
        let _ = shutdown.await;
        assert_eq!(app.pinned.slots.available_permits(), 3);
        assert!(
            app.core
                .host()
                .account("photo_fixture", "owner")
                .is_some_and(|a| a.phase == ch_core::host::AccountPhase::Running)
        );
        assert!(App::open(config(&root), None).await.is_err());
        gate.0.release();
        bounded(app.shutdown()).await;
        assert_eq!(app.pinned.slots.available_permits(), 4);
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn profile_purpose_range_worker_keeps_original_binding_until_actual_read_settles_after_close()
{
    let (_root, app, _, _) = fixture("good").await;
    let view = own(&app).await;
    let id = session(&open(&app, &view).await);
    let observed = app
        .core
        .accounts()
        .storage_observation_for("owner")
        .await
        .unwrap();
    let gate = checkpoint(&app, "range_chunk", true);
    let original = app.clone();
    let token = id.clone();
    let reader = tokio::spawn(async move { read(&original, &token).await });
    gate.0.reached().await;
    reader.abort();
    let _ = reader.await;
    close(&app, &id).await;
    let original = app.clone();
    let removing = tokio::spawn(async move { original.core.accounts().remove("owner").await });
    bounded(observed.revocation().cancelled()).await;
    assert!(!removing.is_finished());
    gate.0.release();
    bounded(removing).await.unwrap().unwrap();
    app.cached_media.test_checkpoint(None);
    app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn full_jpeg_and_webp_container_validation_uses_actual_profile_reader_independent_of_filename()
 {
    let jpeg = vec![
        255, 216, 255, 192, 0, 11, 8, 0, 1, 0, 1, 1, 1, 0x11, 0, 255, 218, 0, 8, 1, 1, 0, 0, 63, 0,
        0x12, 255, 0, 0x34, 255, 217,
    ];
    let mut webp = b"RIFF\x16\0\0\0WEBPVP8 \x0a\0\0\0".to_vec();
    webp.extend([0, 0, 0, 0x9d, 1, 0x2a, 1, 0, 1, 0]);
    for (bytes, mime) in [(jpeg, "image/jpeg"), (webp, "image/webp")] {
        let (_root, app, _, _) = fixture("good").await;
        let view = own(&app).await;
        let file = app
            .core
            .host()
            .config()
            .cache_dir("owner")
            .join("photo.png");
        std::fs::write(&file, &bytes).unwrap();
        let opened = open(&app, &view).await;
        let id = session(&opened);
        assert_eq!(opened["value"]["descriptor"]["mime"], mime);
        assert_eq!(read(&app, &id).await.body, bytes);
        close(&app, &id).await;
        let mut trailing = bytes;
        trailing.push(0);
        std::fs::write(&file, trailing).unwrap();
        assert_eq!(open(&app, &view).await["ok"], false);
        app.shutdown().await;
    }
}
