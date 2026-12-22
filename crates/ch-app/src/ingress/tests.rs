use super::*;
use crate::{App, SaveDialogCallback};
use ch_core::{
    host::MemorySecretStore,
    outbox::{OutboxChange, OutboxItem, OutboxKind, OutboxState},
    runtime::{CoreConfig, NewAccount},
};
use ch_db::{ConversationRow, TopicRow};
use std::{path::Path, time::Duration};
use tempfile::TempDir;

struct Fixture {
    root: TempDir,
    source: TempDir,
    thread: Thread,
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn staged_file_schedule_sends_only_the_exact_cached_bare_reply() {
    for confirmed in [true, false] {
        let mut capabilities = caps();
        capabilities["send.schedule"] = json!(true);
        capabilities["send.schedule_file"] = json!(true);
        let (f, app) = Fixture::new(capabilities).await;
        tokio::time::timeout(Duration::from_secs(5), async {
            while call(&app, "inventory", json!({})).await["value"]["composerAccess"]["scheduleFileReply"] != true {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }).await.unwrap();
        let foreign = app.core.ingest().with_ingest(|ingest| {
            let db = ingest.db().conn();
            let chat = ch_db::get_conversation(db, "fixture", "chat").unwrap().unwrap();
            ch_db::insert_message(db, &ch_db::MessageRow { conversation_id: chat.id, message_id: "42".into(),
                topic_id: Some("topic".into()), direction: "in".into(), text: Some("Original reply".into()),
                created_at: 20, sent_at: 20, ..Default::default() }).unwrap();
            ch_db::insert_message(db, &ch_db::MessageRow { conversation_id: chat.id, message_id: "43".into(),
                topic_id: Some("other-topic".into()), direction: "in".into(), text: Some("Sibling topic".into()),
                created_at: 21, sent_at: 21, ..Default::default() }).unwrap()
        }).await.unwrap();
        let history = call(&app, "history", json!({"thread":f.thread,"window":{"kind":"latest"},"limit":20})).await;
        let message = history["value"]["items"].as_array().unwrap().iter().map(|row| &row["message"])
            .find(|message| message["messageId"] == "42").unwrap();
        let selection = json!({"messageId":"42","rowKey":message["rowKey"],"ownerContext":history["value"]["ownerContext"]});
        assert_eq!(f.start(&app, "scheduled-reply").await["ok"], true);
        let ready = f.state(&app, "scheduled-reply", "ready").await;
        let stage = ready["stageId"].as_str().unwrap();
        tokio::time::timeout(Duration::from_secs(5), async {
            while {
                let ledger = lock(&app.ingress.ledger);
                ledger.entries[&ledger.ids[stage]].active.is_some()
            } {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }).await.unwrap();
        let mut request = f.enqueue(&app, stage);
        request["replyTo"] = selection;
        assert_eq!(call(&app, "enqueueFile", request.clone()).await["error"]["code"], "unsupported");
        let date = (ch_db::now_millis() / 1000 + 300) * 1000;
        request["scheduleAt"] = json!(date.to_string());
        let mut wrong = request.clone();
        wrong["replyTo"]["messageId"] = json!("43");
        wrong["replyTo"]["rowKey"] = json!(foreign.to_string());
        assert_eq!(call(&app, "enqueueFile", wrong).await["error"]["code"], "conflict");
        let mut stale = request.clone();
        stale["replyTo"]["rowKey"] = json!("9999");
        assert_eq!(call(&app, "enqueueFile", stale).await["error"]["code"], "conflict");
        let mut null = request.clone();
        null["replyTo"] = Value::Null;
        assert_eq!(call(&app, "enqueueFile", null).await["error"]["code"], "invalid_request");
        let envelope = json!({"id":"schedule-file-reply","request":{"method":"enqueueFile","params":request}}).to_string();
        assert!(crate::wire::valid_scheduled_text_transport_frame(&envelope));
        let duplicate = envelope.replacen(r#""replyTo":"#, r#""reply\u0054o":null,"replyTo":"#, 1);
        assert!(!crate::wire::valid_scheduled_text_transport_frame(&duplicate));
        assert!(f.calls().is_empty());
        if !confirmed { std::fs::write(f.root.path().join("missing-scheduled-file-reply"), b"").unwrap(); }
        let mut changes = app.outbox.subscribe();
        assert_eq!(call(&app, "enqueueFile", request.clone()).await["ok"], true);
        let final_item = f.settled_file_schedule(&mut changes, date).await;
        let accepted = f.state(&app, "scheduled-reply", "enqueued").await;
        let cid = accepted["outboxId"].as_str().unwrap();
        assert_eq!(final_item.client_id, cid);
        assert_eq!(final_item.echo_message_id, None);
        assert_eq!(final_item.schedule_at, Some(date));
        if confirmed {
            assert_eq!(final_item.state, OutboxState::Sent);
            assert_eq!(final_item.result_message_ids, Some(vec!["801".into()]));
        } else {
            assert_eq!(final_item.state, OutboxState::Failed);
            assert_eq!(final_item.last_error.and_then(|error| error.data).and_then(|data| data.reason).as_deref(),
                Some("outcome_unknown"));
            assert!(app.core.host().config().upload_dir("fixture").join(stage).join("bytes").exists());
            assert_eq!(call(&app, "retryOutbox", json!({"thread":f.thread,"id":cid})).await["ok"], false);
        }
        assert_eq!(call(&app, "enqueueFile", request).await["value"]["outboxId"], cid);
        let mut downgrade = f.enqueue(&app, stage);
        downgrade["scheduleAt"] = json!(date.to_string());
        assert_eq!(call(&app, "enqueueFile", downgrade).await["error"]["code"], "conflict");
        let calls = f.calls();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0]["reply_to"], json!({"message_id":"42"}));
        assert_eq!(calls[0]["topic_id"], "topic");
        let db = app.core.open_db().unwrap();
        assert_eq!(db.conn().query_row("SELECT count(*) FROM message", [], |row| row.get::<_, i64>(0)).unwrap(), 2);
        drop(db);
        app.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn staged_file_schedule_retires_only_confirmed_sources_and_preserves_same_id_history() {
    for outcome in ["confirmed", "wrong-scheduled-file-date", "lose-reply"] {
        let confirmed = outcome == "confirmed";
        let mut capabilities = caps();
        capabilities["send.schedule"] = json!(true);
        capabilities["send.schedule_file"] = json!(true);
        capabilities["send.file"]["source_release"] = json!("on_success");
        let (f, app) = Fixture::new(capabilities).await;
        tokio::time::timeout(Duration::from_secs(5), async {
            while call(&app, "inventory", json!({})).await["value"]["composerAccess"]["scheduleFile"] != true {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }).await.unwrap();
        if !confirmed { std::fs::write(f.root.path().join(outcome), b"").unwrap(); }
        let original = app.read(|db| {
            let chat = ch_db::get_conversation(db.conn(), "fixture", "chat")?.unwrap();
            let id = ch_db::insert_message(db.conn(), &ch_db::MessageRow {
                conversation_id: chat.id, message_id: "801".into(), topic_id: Some("topic".into()),
                direction: "out".into(), text: Some("Unrelated History message".into()),
                sent_at: ch_db::now_millis(), ..Default::default()
            })?;
            Ok(ch_db::get_message_by_id(db.conn(), id)?.unwrap())
        }).await.unwrap();
        assert_eq!(f.start(&app, "schedule-file").await["ok"], true);
        let ready = f.state(&app, "schedule-file", "ready").await;
        let stage = ready["stageId"].as_str().unwrap();
        tokio::time::timeout(Duration::from_secs(5), async {
            while {
                let ledger = lock(&app.ingress.ledger);
                ledger.entries[&ledger.ids[stage]].active.is_some()
            } {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }).await.unwrap();
        assert_eq!(app.ingress.store().unwrap().inventory().total.slots, 1);
        let stage_dir = app.core.host().config().upload_dir("fixture").join(stage);
        let date = (ch_db::now_millis() / 1000 + 300) * 1000;
        let mut request = f.enqueue(&app, stage);
        request["scheduleAt"] = json!(date.to_string());
        let frame = json!({"id":"schedule-file","request":{"method":"enqueueFile","params":request}}).to_string();
        assert!(crate::wire::valid_scheduled_text_transport_frame(&frame));
        let duplicate = frame.replacen(r#""scheduleAt":"#, r#""schedule\u0041t":null,"scheduleAt":"#, 1);
        assert!(!crate::wire::valid_scheduled_text_transport_frame(&duplicate));
        let mut null_date = request.clone();
        null_date["scheduleAt"] = Value::Null;
        assert_eq!(call(&app, "enqueueFile", null_date).await["ok"], false);
        let mut silent = request.clone();
        silent["silent"] = json!(true);
        assert_eq!(call(&app, "enqueueFile", silent).await["ok"], false);
        assert!(f.calls().is_empty());
        let mut changes = app.outbox.subscribe();
        assert_eq!(call(&app, "enqueueFile", request.clone()).await["ok"], true);
        let final_item = f.settled_file_schedule(&mut changes, date).await;
        let accepted = f.state(&app, "schedule-file", "enqueued").await;
        let cid = accepted["outboxId"].as_str().unwrap();
        assert_eq!(final_item.client_id, cid);
        let expected = if confirmed { OutboxState::Sent } else { OutboxState::Failed };
        assert_eq!(final_item.state, expected);
        assert_eq!(final_item.schedule_at, Some(date));
        assert_eq!(final_item.echo_message_id, None);
        if !confirmed {
            assert!(final_item.result_message_ids.is_none());
            assert_eq!(final_item.last_error.as_ref().and_then(|error| error.data.as_ref())
                .and_then(|data| data.reason.as_deref()), Some("outcome_unknown"));
            assert_eq!(call(&app, "retryOutbox", json!({"thread":f.thread,"id":cid})).await["ok"], false);
        } else {
            assert_eq!(final_item.result_message_ids, Some(vec!["801".into()]));
            tokio::time::timeout(Duration::from_secs(10), async {
                loop {
                    let db = app.core.open_db().unwrap();
                    let source: bool = db.conn().query_row(
                        "SELECT EXISTS(SELECT 1 FROM managed_source WHERE client_id=?1)", [cid], |row| row.get(0),
                    ).unwrap();
                    drop(db);
                    if !source && !stage_dir.exists() && app.ingress.store().unwrap().inventory().total.slots == 0 {
                        break;
                    }
                    assert!(!app.core.storage_failed());
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            }).await.unwrap();
            let db = app.core.open_db().unwrap();
            assert!(ch_db::get_outbox_by_client_id(db.conn(), cid).unwrap().is_none());
            drop(db);
            assert_eq!(app.outbox.get_by_client_id(cid).unwrap().unwrap(), final_item);
            let listing = call(&app, "listOutbox", json!({"thread":f.thread})).await;
            let rows = listing["value"].as_array().unwrap();
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0]["id"], cid);
            assert_eq!(rows[0]["scheduleAt"], date.to_string());
            assert_eq!(rows[0]["scheduledMessageId"], "801");
            assert!(!listing.to_string().contains(stage_dir.to_str().unwrap()));
            for topic in [None, Some("other-topic")] {
                let other = json!({"accountId":"fixture","chatId":"chat","topicId":topic});
                assert_eq!(call(&app, "listOutbox", json!({"thread":other})).await["value"], json!([]));
            }
            assert!(app.outbox.list_thread("another-account", "chat", Some("topic")).unwrap().is_empty());
            assert!(app.outbox.list_thread("fixture", "another-chat", Some("topic")).unwrap().is_empty());
        }
        assert_eq!(call(&app, "enqueueFile", request.clone()).await["value"]["outboxId"], cid);
        request["scheduleAt"] = json!((date + 1000).to_string());
        assert_eq!(call(&app, "enqueueFile", request).await["error"]["code"], "conflict");
        let calls = f.calls();
        assert_eq!(calls.len(), 1);
        let wire_date = ch_protocol::common::Timestamp::from_unix_millis(date).unwrap();
        assert_eq!(calls[0]["schedule_at"], json!(wire_date));
        assert_eq!(calls[0]["topic_id"], "topic");
        assert_eq!(calls[0]["caption"], " literal  ");
        let db = app.core.open_db().unwrap();
        let (messages, history_receipts, sources): (i64, i64, i64) = db.conn().query_row(
            "SELECT (SELECT count(*) FROM message), (SELECT count(*) FROM managed_sent_receipt),
                    (SELECT count(*) FROM managed_source WHERE state='retained' AND settled_dispatch_id IS NULL)", [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        ).unwrap();
        assert_eq!(messages, 1);
        assert_eq!(ch_db::get_message_by_id(db.conn(), original.id).unwrap(), Some(original));
        assert_eq!((history_receipts, sources), if confirmed { (1, 0) } else { (0, 1) });
        if !confirmed {
            assert!(stage_dir.join("bytes").exists());
            assert_eq!(app.ingress.store().unwrap().inventory().total.slots, 1);
        }
        drop(db);
        app.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn picker_mp4_delivers_the_reviewed_kind_and_settles_exact_native_receipt() {
    let bytes = b"\0\0\0\x10ftypmp42\0\0\0\0";
    for (mp4_video, as_file, format, kind, silent_capability, silent) in [
        (true, false, "mp4", "video", None, None),
        (true, true, "mp4", "document", Some(json!({})), Some(false)),
        (false, false, "other", "document", Some(json!(true)), Some(true)),
    ] {
        let mut capabilities = caps();
        capabilities["send.file"]["mp4_video"] = json!(mp4_video);
        if let Some(value) = silent_capability {
            capabilities["send.silent"] = value;
        }
        let (f, app) = Fixture::new(capabilities).await;
        assert_eq!(call(&app, "inventory", json!({})).await["value"]["composerAccess"]["silentFile"], true);
        std::fs::write(f.source.path().join("report.txt"), bytes).unwrap();
        assert_eq!(f.start(&app, "mp4").await["ok"], true);
        let ready = f.state(&app, "mp4", "ready").await;
        let stage = ready["stageId"].as_str().unwrap();
        assert_eq!(ready["format"], format);
        tokio::time::timeout(Duration::from_secs(5), async {
            while {
                let ledger = lock(&app.ingress.ledger);
                ledger.entries[&ledger.ids[stage]].active.is_some()
            } {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }).await.unwrap();
        let mut request = f.enqueue(&app, stage);
        request["asFile"] = json!(as_file);
        if silent != Some(true) {
            let mut unsupported = request.clone();
            unsupported["silent"] = json!(true);
            assert_eq!(call(&app, "enqueueFile", unsupported).await["error"]["code"], "unsupported");
            assert!(f.calls().is_empty());
        }
        if let Some(silent) = silent {
            request["silent"] = json!(silent);
        }
        assert_eq!(call(&app, "enqueueFile", request.clone()).await["ok"], true);
        let accepted = f.state(&app, "mp4", "enqueued").await;
        let id = accepted["outboxId"].as_str().unwrap();
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                if let Some(row) = app.outbox.get_by_client_id(id).unwrap() {
                    assert_ne!(row.state, OutboxState::Failed);
                    if row.state == OutboxState::Sent {
                        break;
                    }
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }).await.unwrap();
        let calls = f.calls();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0]["kind"], kind);
        assert_eq!(calls[0]["body"].as_str().unwrap().as_bytes(), bytes);
        let expected_silent = (silent == Some(true)).then_some(Value::Bool(true));
        assert_eq!(calls[0].get("silent"), expected_silent.as_ref());
        let row = ch_db::get_outbox_by_client_id(app.core.open_db().unwrap().conn(), id).unwrap().unwrap();
        assert_eq!(row.params.get("silent"), expected_silent.as_ref());
        let manifest_path = app.core.host().config().upload_dir("fixture").join(stage).join("manifest.json");
        let manifest: Value = serde_json::from_slice(&std::fs::read(manifest_path).unwrap()).unwrap();
        assert!(manifest["phase"]["consumed"].is_object());
        assert_eq!(manifest["phase"]["consumed"].get("silent"), expected_silent.as_ref());
        if silent == Some(true) {
            request["silent"] = json!(false);
            assert_eq!(call(&app, "enqueueFile", request).await["error"]["code"], "conflict");
        }
        app.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn core_stage_verifier_owns_exact_storage_and_rejects_changed_ready_bytes() {
    use ch_core::managed_stage::{Error, VerifiedStageBinding};
    use std::os::unix::fs::PermissionsExt;
    let (f, app) = Fixture::new(caps()).await;
    assert_eq!(f.start(&app, "core-proof").await["ok"], true);
    let ready = f.state(&app, "core-proof", "ready").await;
    let id = ready["stageId"].as_str().unwrap();
    let owner = app.core.accounts().storage_binding_for("fixture").await.unwrap();
    let bytes = app.core.host().config().upload_dir("fixture").join(id).join("bytes");
    let proof = VerifiedStageBinding::verify_ready(&owner, id, fs::MAX_BYTES, |_| Ok(())).unwrap();
    assert_eq!(proof.manifest().stage_id, id);
    assert!(proof.manifest().phase == fs::Phase::Ready);
    assert_eq!(std::fs::read(&bytes).unwrap(), b"reviewed bytes");
    // There is no second independent flock owner for the same configured stage.
    assert!(matches!(VerifiedStageBinding::verify_ready(&owner, id, fs::MAX_BYTES, |_| Ok(())), Err(Error::Busy)));
    drop(proof);
    assert!(matches!(VerifiedStageBinding::verify_ready(&owner, id, 1, |_| Ok(())), Err(Error::TooLarge)));
    let alias = bytes.parent().unwrap().parent().unwrap().join("outside-alias");
    std::fs::hard_link(&bytes, &alias).unwrap();
    assert!(matches!(VerifiedStageBinding::verify_ready(&owner, id, fs::MAX_BYTES, |_| Ok(())), Err(Error::StageChanged)));
    std::fs::remove_file(&alias).unwrap();
    std::fs::set_permissions(&bytes, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::fs::write(&bytes, b"changed bytes").unwrap();
    std::fs::set_permissions(&bytes, std::fs::Permissions::from_mode(0o400)).unwrap();
    assert!(VerifiedStageBinding::verify_ready(&owner, id, fs::MAX_BYTES, |_| Ok(())).is_err());
    drop(owner);
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn core_stage_proof_keeps_actual_lease_after_binding_drop_until_all_handles_close() {
    use ch_core::managed_stage::{Error, VerifiedStageBinding};
    let (f, app) = Fixture::new(caps()).await;
    assert_eq!(f.start(&app, "proof-lifetime").await["ok"], true);
    let ready = f.state(&app, "proof-lifetime", "ready").await;
    let id = ready["stageId"].as_str().unwrap();
    let binding = app.core.accounts().storage_binding_for("fixture").await.unwrap();
    let revoked = binding.revocation();
    let proof = VerifiedStageBinding::verify_ready(&binding, id, fs::MAX_BYTES, |_| Ok(())).unwrap();
    drop(binding);
    let accounts = app.core.accounts().clone();
    let remove = tokio::spawn(async move { accounts.remove("fixture").await });
    tokio::time::timeout(Duration::from_secs(5), revoked.cancelled()).await.unwrap();
    assert!(!remove.is_finished());
    assert!(matches!(proof.recheck_ready(), Err(Error::TargetChanged)));
    assert!(app.core.host().config().upload_dir("fixture").join(id).exists());
    drop(proof);
    assert!(matches!(tokio::time::timeout(Duration::from_secs(5), remove).await.unwrap().unwrap(),
        Err(ch_core::runtime::RuntimeError::SourceInUse)));
    assert!(app.core.host().config().upload_dir("fixture").join(id).exists(),
        "dropping the actual verifier drains its lease, but never certifies source closure");
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn core_stage_verifier_hash_callback_cancellation_and_changed_manifest_never_grant_proof() {
    use ch_core::managed_stage::{Error, VerifiedStageBinding};
    let (f, app) = Fixture::new(caps()).await;
    assert_eq!(f.start(&app, "proof-scope").await["ok"], true);
    let ready = f.state(&app, "proof-scope", "ready").await;
    let id = ready["stageId"].as_str().unwrap();
    let binding = app.core.accounts().storage_binding_for("fixture").await.unwrap();
    assert!(matches!(VerifiedStageBinding::verify_ready(&binding, id, fs::MAX_BYTES, |n| {
        if n > 0 { Err(Error::Cancelled) } else { Ok(()) }
    }), Err(Error::Cancelled)));
    let manifest = app.core.host().config().upload_dir("fixture").join(id).join("manifest.json");
    let original = std::fs::read(&manifest).unwrap();
    let mut value: Value = serde_json::from_slice(&original).unwrap();
    value["sha256"] = json!("0".repeat(64));
    std::fs::write(&manifest, value.to_string()).unwrap();
    assert!(matches!(VerifiedStageBinding::verify_ready(&binding, id, fs::MAX_BYTES, |_| Ok(())), Err(Error::StageChanged)));
    value = serde_json::from_slice(&original).unwrap();
    value["scope"]["account"] = json!("foreign");
    std::fs::write(&manifest, value.to_string()).unwrap();
    assert!(matches!(VerifiedStageBinding::verify_ready(&binding, id, fs::MAX_BYTES, |_| Ok(())), Err(Error::Integrity)));
    value["scope"]["account"] = json!("fixture");
    value["phase"] = json!({"consumed":{"caption":"","as_file":false,"spoiler":false}});
    std::fs::write(&manifest, value.to_string()).unwrap();
    assert!(matches!(VerifiedStageBinding::verify_ready(&binding, id, fs::MAX_BYTES, |_| Ok(())), Err(Error::Integrity)));
    drop(binding);
    app.shutdown().await;
}
impl Fixture {
    async fn new(caps: Value) -> (Self, App) {
        let root = tempfile::tempdir().unwrap();
        let source = tempfile::tempdir().unwrap();
        std::fs::write(source.path().join("report.txt"), b"reviewed bytes").unwrap();
        let album = caps["send.album"]["layout"].as_str();
        let plugin = match album {
            _ if caps["send.schedule_file"] == true => "telegram",
            Some("single_message") => "max",
            Some("grouped_messages") => "telegram",
            _ => "ingress_fixture",
        };
        let dir = root.path().join("plugins").join(plugin);
        std::fs::create_dir_all(&dir).unwrap();
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ingress_plugin.py");
        let api = match plugin {
            "telegram" if caps["send.schedule_album"] == true => "1.20.0",
            "telegram" if caps["send.schedule_file"] == true => "1.19.0",
            "max" => "1.18.0",
            "telegram" => "1.17.0",
            _ if caps["send.file"]["source_release"] == "on_success" => "1.2.0",
            _ => "1.0.0",
        };
        std::fs::write(dir.join("plugin.json"),json!({"id":plugin,"name":"Ingress fixture","version":"0.0.1","api_version":api,"entry":["python3","-B","-s",script],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
        std::fs::write(root.path().join("caps"), caps.to_string()).unwrap();
        let mut f = Self {
            root,
            source,
            thread: Thread {
                account_id: "fixture".into(),
                chat_id: "chat".into(),
                topic_id: (plugin != "max").then(|| "topic".into()),
            },
        };
        let app = f.reopen().await;
        let account = app
            .core
            .accounts()
            .add(NewAccount::new(plugin).id("fixture"))
            .await
            .unwrap();
        f.thread.account_id = account.account_id.clone();
        app.read(move |db| {
            let conv = ch_db::insert_conversation(
                db.conn(),
                &ConversationRow {
                    account_id: account.account_id,
                    chat_id: "chat".into(),
                    kind: "group".into(),
                    can_post: Some(true),
                    ..Default::default()
                },
            )?;
            for id in ["topic", "other-topic"] {
                ch_db::insert_topic(
                    db.conn(),
                    &TopicRow {
                        conversation_id: conv,
                        topic_id: id.into(),
                        title: "Topic".into(),
                        ..Default::default()
                    },
                )?;
            }
            Ok(())
        })
        .await
        .unwrap();
        (f, app)
    }
    async fn reopen(&self) -> App {
        let mut c = CoreConfig::new(self.root.path(), Arc::new(MemorySecretStore::new()));
        c.host.env.insert(
            "CH_FIXTURE_CAPS".into(),
            std::fs::read_to_string(self.root.path().join("caps")).unwrap(),
        );
        c.host.env.insert(
            "CH_FIXTURE_TRACE".into(),
            self.root.path().join("trace").to_str().unwrap().to_owned(),
        );
        let mut app = App::open(c, None).await.unwrap();
        app.set_open_file_dialog(Arc::new(Fixed(self.source.path().join("report.txt"))));
        app
    }
    fn calls(&self) -> Vec<Value> {
        std::fs::read_to_string(self.root.path().join("trace"))
            .unwrap_or_default()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }
    fn scope(&self, app: &App) -> Value {
        json!({"thread":self.thread,"sessionId":app.ingress.session})
    }
    fn enqueue(&self, app: &App, id: &str) -> Value {
        let mut p = self.scope(app);
        p["stageId"] = json!(id);
        p["caption"] = json!(" literal  ");
        p["asFile"] = json!(true);
        p["spoiler"] = json!(false);
        p
    }
    async fn start(&self, app: &App, key: &str) -> Value {
        let mut p = self.scope(app);
        p["requestKey"] = json!(key);
        call(app, "startFileSelection", p).await
    }
    async fn page(&self, app: &App, key: Option<&str>) -> Value {
        call(
            app,
            "listFileStages",
            json!({"thread":self.thread,"requestKey":key,"cursor":null}),
        )
        .await["value"]
            .clone()
    }
    async fn settled_file_schedule(
        &self,
        changes: &mut broadcast::Receiver<OutboxChange>,
        date: i64,
    ) -> OutboxItem {
        // Polling the outbox or reconciling the stage would contend with the
        // original ingest guard needed for the first native pipe write.
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                if let OutboxChange::Item(item) = changes.recv().await.unwrap()
                    && item.account_id == self.thread.account_id
                    && item.chat_id == self.thread.chat_id
                    && item.topic_id == self.thread.topic_id
                    && item.kind == OutboxKind::SendFile
                    && item.schedule_at == Some(date)
                    && matches!(item.state, OutboxState::Sent | OutboxState::Failed)
                {
                    break item;
                }
            }
        }).await.expect("scheduled file did not reach a terminal state")
    }
    async fn state(&self, app: &App, key: &str, want: &str) -> Value {
        let mut last=Value::Null;
        let result=tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let s = self.page(app, Some(key)).await["items"][0].clone();
                last=s.clone();
                if s["state"] == want {
                    return s;
                }
                assert_ne!(s["state"], "failed", "stage failed before {want}: {s}");
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }).await;
        result.unwrap_or_else(|_| {
            let db=app.core.open_db().unwrap();
            let coverage=ch_db::managed_reference_coverage(db.conn());
            panic!("stage {key} did not reach {want}: last={last}; coverage={coverage:?}")
        })
    }
    fn enqueue_diagnostics(&self, app: &App, stage: &str, reply: &Value) -> Value {
        // This is a later snapshot; the test-only send refusal log captures
        // whether Ready still had an active copy task at the actual boundary.
        let (entry, client, ledger) = {
            let l = lock(&app.ingress.ledger);
            let e = l.ids.get(stage).and_then(|n| l.entries.get(n));
            let entry = e.map(|e| {
                json!({"state":e.state,"active":e.active.is_some(),
                    "generationRevoked":e.generation.is_cancelled(),"bound":e.bound.is_some(),
                    "intentFrozen":e.intent.is_some(),"proven":e.proven,
                    "outboxRow":e.outbox_row,"problem":e.problem})
            });
            let client = e.and_then(|e| e.bound.as_ref()).map(|b| b.manifest.client_id.clone());
            let ledger = json!({"closed":l.closed,"unsettledCharge":l.unsettled_charge,
                "runningTasks":l.tasks.iter().filter(|t|!t.is_finished()).count()});
            (entry, client, ledger)
        };
        // Whitelist the wire category; never print the reply's free-form fields,
        // stage/client identities, caption, names, paths, or request parameters.
        let code = match reply["error"]["code"].as_str() {
            Some(code @ ("invalid_request" | "not_found" | "unsupported" | "conflict" | "unavailable" | "internal")) => Some(code),
            Some(_) => Some("invalid"),
            None => None,
        };
        json!({"replyCode":code,
            "storageUnavailable":reply["error"]["reason"]=="storageUnavailable",
            "outcomeUnknown":reply["error"]["outcomeUnknown"].as_bool(),
            "storageFailed":app.core.storage_failed(),"appStopped":app.stop.is_cancelled(),
            "entry":entry,"ledger":ledger,
            "delivery":client.map(|client|self.delivery_diagnostics(app,&client))})
    }
    // Only bounded synthetic status/counters, never native params, file paths,
    // payload bytes, random identities or untrusted error messages.
    fn delivery_diagnostics(&self, app: &App, client: &str) -> Value {
        let account=app.core.host().account("ingress_fixture","fixture");
        let plugin=app.core.host().plugin_state("ingress_fixture");
        let host=json!({"accountPresent":account.is_some(),
            "running":account.as_ref().is_some_and(|a|a.phase==ch_core::host::AccountPhase::Running),
            "connected":account.as_ref().is_some_and(|a|a.state==ch_protocol::events::AccountState::Connected),
            "reconnecting":account.as_ref().is_some_and(|a|a.reconnecting),
            "knownSelf":account.as_ref().is_some_and(|a|a.me.is_some()),
            "pluginRunning":plugin.as_ref().is_some_and(|p|p.is_running()),
            "fileCapability":plugin.as_ref().and_then(|p|p.capabilities()).is_some_and(|c|c.has("send.file"))});
        let wire=std::fs::read_to_string(self.root.path().join("trace")).unwrap_or_default()
            .lines().filter(|line|serde_json::from_str::<Value>(line).is_ok()).count();
        let Ok(db)=app.core.open_db() else {return json!({"host":host,"wireCalls":wire,"dbOpen":false});};
        let conn=db.conn();
        let stored=ch_db::get_outbox_by_client_id(conn,client);
        let sql_error=match &stored {Err(ch_db::Error::Sqlite(ch_db::rusqlite::Error::SqliteFailure(error,_)))=>Some(error.extended_code),_=>None};
        let row=stored.as_ref().ok().and_then(|row|row.as_ref()).map(|row|json!({
            "state":match row.state.as_str(){"queued"|"sending"|"sent"|"failed"|"cancelled"=>row.state.as_str(),_=>"invalid"},
            "attempts":row.attempts,"requestRecorded":row.request_id.is_some(),"resultsRecorded":row.result_message_ids.is_some(),
            "nextAttemptRecorded":row.next_attempt_at.is_some(),"errorNumericCode":row.last_error.as_ref().and_then(|e|e["code"].as_i64()),
            "outcomeUnknown":row.last_error.as_ref().is_some_and(|e|e["data"]["reason"]=="outcome_unknown")}));
        let coverage=ch_db::managed_reference_coverage(conn).ok().map(|c|json!({"complete":c.complete,"dirty":c.dirty,"blocked":c.blocked}));
        let mut counts=serde_json::Map::new();
        for table in ["managed_source","managed_dispatch","managed_sent_receipt"] {
            let count=conn.query_row(&format!("SELECT count(*) FROM {table} WHERE client_id=?1"),[client],|r|r.get::<_,i64>(0)).ok();
            counts.insert(table.into(),json!(count));
        }
        let phase=conn.query_row("SELECT state FROM managed_dispatch WHERE client_id=?1 ORDER BY id LIMIT 1",[client],|r|r.get::<_,String>(0)).ok()
            .map(|state|if matches!(state.as_str(),"prepared"|"exposed"|"positive"|"no_wire"|"unknown"|"scope_drained_unknown") {state} else {"invalid".into()});
        json!({"host":host,"wireCalls":wire,"dbOpen":true,"rowReadOk":stored.is_ok(),"rowSqliteExtendedCode":sql_error,
            "row":row,"coverage":coverage,"journalCounts":counts,"firstDispatchPhase":phase})
    }
}
struct Fixed(PathBuf);
impl OpenFileDialog for Fixed {
    fn choose_open(&self, cb: SaveDialogCallback) {
        cb(Ok(Some(self.0.clone())));
    }
}
#[derive(Default)]
struct Held(Mutex<Option<SaveDialogCallback>>);
impl OpenFileDialog for Held {
    fn choose_open(&self, cb: SaveDialogCallback) {
        *lock(&self.0) = Some(cb);
    }
}
async fn call(app: &App, method: &str, params: Value) -> Value {
    app.request(json!({"method":method,"params":params})).await
}
fn caps() -> Value {
    json!({"send.file":{},"send.as_file":true,"send.spoiler":true})
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn explicit_claim_sends_only_reviewed_bytes_and_recovery_survives_row_deletion() {
    let (f, app) = Fixture::new(caps()).await;
    assert_eq!(f.start(&app, "one").await["ok"], true);
    let ready = f.state(&app, "one", "ready").await;
    assert_eq!(ready["name"], "report.txt");
    assert_eq!(ready["bytes"], "14");
    assert_eq!(ready["format"], "other");
    assert!(f.calls().is_empty());
    assert!(
        !ready
            .to_string()
            .contains(f.source.path().to_str().unwrap())
    );
    std::fs::write(f.source.path().join("report.txt"), b"changed original").unwrap();
    assert_eq!(
        f.start(&app, "one").await["value"]["stageId"],
        ready["stageId"]
    );
    let id = ready["stageId"].as_str().unwrap();
    let p = f.enqueue(&app, id);
    let (x, y) = tokio::join!(
        call(&app, "enqueueFile", p.clone()),
        call(&app, "enqueueFile", p.clone())
    );
    assert_eq!(x["ok"], true, "{x}");
    assert_eq!(y["ok"], true, "{y}");
    let accepted = f.state(&app, "one", "enqueued").await;
    let cid = accepted["outboxId"].as_str().unwrap();
    let mut last=Value::Null;
    let delivery = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let rows = call(&app, "listOutbox", json!({"thread":f.thread})).await;
            let row = rows["value"].as_array().and_then(|rows|rows.iter().find(|row|row["id"]==cid));
            last=json!({"readOk":rows["ok"]==true,"matched":row.is_some(),"state":row.map(|r|&r["state"])});
            if let Some(row)=row&&row["state"] == "sent" {
                break row.clone();
            }
            assert!(!row.is_some_and(|row|row["state"]=="failed"),
                "exact accepted delivery failed before Sent; last={last}; diagnostics={}",f.delivery_diagnostics(&app,cid));
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    let sent=delivery.unwrap_or_else(|_|panic!("exact accepted delivery did not reach Sent within 10s; last={last}; diagnostics={}",f.delivery_diagnostics(&app,cid)));
    assert_eq!(sent["kind"], "sendFile");
    assert_eq!(sent["thread"]["topicId"], "topic");
    assert_eq!(sent["id"], cid);
    assert_eq!(f.calls().len(), 1);
    let sent_params = &f.calls()[0];
    assert_eq!(sent_params["body"], "reviewed bytes");
    assert_eq!(sent_params["caption"], " literal  ");
    assert!(sent_params.get("spoiler").is_none() && sent_params.get("client_id").is_none());
    let mut changed = p.clone();
    changed["asFile"] = json!(false);
    assert_eq!(
        call(&app, "enqueueFile", changed).await["error"]["code"],
        "conflict"
    );
    assert_eq!(
        call(&app, "retryOutbox", json!({"thread":f.thread,"id":cid})).await["error"]["code"],
        "unsupported"
    );
    // Consume and its directory sync may still be settling after the first positive receipt.
    app.shutdown().await;
    drop(app);
    let app = f.reopen().await;
    assert_eq!(
        call(&app, "enqueueFile", p).await["error"]["code"],
        "conflict"
    );
    assert_eq!(f.page(&app, None).await["items"][0]["outboxRow"], "present");
    let row = app.outbox.get_by_client_id(cid).unwrap().unwrap();
    app.read(move |db| {
        ch_db::delete_outbox(db.conn(), row.id)?;
        Ok(())
    })
    .await
    .unwrap();
    let recovered = f.page(&app, None).await;
    assert_eq!(recovered["items"][0]["state"], "enqueued");
    assert_eq!(recovered["items"][0]["outboxRow"], "missing");
    assert_eq!(app.outbox.get_by_client_id(cid).unwrap().unwrap().state,ch_core::outbox::OutboxState::Sent,
        "missing active row preserves actual logical delivery history");
    assert!(recovered["items"][0]["requestKey"].is_null());
    assert_eq!(f.calls().len(), 1);
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn claimed_before_core_and_damaged_bytes_recover_without_inserting() {
    let (f, app) = Fixture::new(caps()).await;
    f.start(&app, "claim").await;
    let ready = f.state(&app, "claim", "ready").await;
    let id = ready["stageId"].as_str().unwrap().to_owned();
    let a = app.core.accounts().get("fixture").await.unwrap().unwrap();
    let store = app.ingress.store().unwrap();
    let stage = store.recover(&app.ingress.fs_owner(&a), &id).unwrap();
    // Fixture crashes immediately after the durable claim, before its only initial core call.
    let i = fs::Intent {
        caption: " literal  ".into(),
        as_file: true,
        spoiler: false,
        silent: false,
        schedule_at: None, reply: None,
    };
    let claim = stage
        .verify(fs::MAX_BYTES, |_| Ok(()))
        .unwrap()
        .claim(i)
        .unwrap();
    let cid = claim.manifest().client_id.clone();
    drop(claim);
    std::fs::remove_file(stage.managed_path()).unwrap();
    // A process crash closes its real stage/flock descriptors. Reproduce that
    // before reopening: a live old stage now correctly retains kernel ownership.
    drop(stage);
    drop(store);
    app.shutdown().await;
    drop(app);
    let app = f.reopen().await;
    let p = f.page(&app, None).await;
    assert_eq!(p["items"][0]["state"], "admissionUnknown");
    assert_eq!(p["items"][0]["outboxRow"], "missing");
    let repeat = call(&app, "enqueueFile", f.enqueue(&app, &id)).await;
    assert_eq!(repeat["value"]["state"], "admissionUnknown");
    assert!(app.outbox.get_by_client_id(&cid).unwrap().is_none());
    assert!(f.calls().is_empty());
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn held_chooser_does_not_block_removal_or_shutdown_and_late_callback_has_no_authority() {
    for remove in [true, false] {
        let (f, mut app) = Fixture::new(caps()).await;
        let held = Arc::new(Held::default());
        app.set_open_file_dialog(held.clone());
        assert_eq!(f.start(&app, "held").await["ok"], true);
        let cb = tokio::time::timeout(Duration::from_secs(6), async {
            loop {
                if let Some(cb) = lock(&held.0).take() {
                    return cb;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        let upload = app.core.host().config().upload_dir("fixture");
        if remove {
            tokio::time::timeout(
                Duration::from_secs(5),
                app.core.accounts().remove("fixture"),
            )
            .await
            .unwrap()
            .unwrap();
        }
        tokio::time::timeout(Duration::from_secs(5), app.shutdown())
            .await
            .unwrap();
        cb(Ok(Some(f.source.path().join("report.txt"))));
        assert!(!upload.exists());
        assert!(f.calls().is_empty());
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stopped_run_revokes_pending_chooser_even_without_app_notifications() {
    let (f, mut app) = Fixture::new(caps()).await;
    f.start(&app, "ready").await;
    let ready = f.state(&app, "ready", "ready").await;
    let held = Arc::new(Held::default());
    app.set_open_file_dialog(held.clone());
    // Leave the handle for shutdown; no delayed stop notification can cancel this task.
    app.tasks.lock().await.pump.as_ref().unwrap().abort();
    assert_eq!(f.start(&app, "old-chooser").await["ok"], true);
    let cb = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(cb) = lock(&held.0).take() {
                return cb;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    let old = app
        .core
        .host()
        .running_account_token("ingress_fixture", "fixture")
        .unwrap();
    app.core
        .accounts()
        .set_enabled("fixture", false)
        .await
        .unwrap();
    assert!(old.is_cancelled());
    assert_eq!(
        f.page(&app, Some("ready")).await["items"][0]["state"],
        "ready"
    );
    app.core
        .accounts()
        .set_enabled("fixture", true)
        .await
        .unwrap();
    cb(Ok(Some(f.source.path().join("report.txt"))));
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let state = f.page(&app, Some("old-chooser")).await["items"][0]["state"].clone();
            if state == "failed" || state == "cancelled" {
                break;
            }
            assert_ne!(state, "ready");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(app.ingress.store().unwrap().inventory().total.slots, 1);
    let id = ready["stageId"].as_str().unwrap();
    assert_eq!(
        call(&app, "enqueueFile", f.enqueue(&app, id)).await["ok"],
        true
    );
    f.state(&app, "ready", "enqueued").await;
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn strict_scope_limits_and_explicit_discard_retain_a_referenced_ready_stage() {
    let (f, app) = Fixture::new(caps()).await;
    let mut p = f.scope(&app);
    p["requestKey"] = json!("one");
    p["path"] = json!("/denied");
    assert_eq!(
        call(&app, "startFileSelection", p).await["error"]["code"],
        "invalid_request"
    );
    assert_eq!(
        call(
            &app,
            "listFileStages",
            json!({"thread":f.thread,"cursor":null})
        )
        .await["error"]["code"],
        "invalid_request"
    );
    f.start(&app, "one").await;
    let ready = f.state(&app, "one", "ready").await;
    let id = ready["stageId"].as_str().unwrap();
    let mut bad = f.enqueue(&app, id);
    bad["thread"]["topicId"] = json!("other-topic");
    assert_eq!(
        call(&app, "enqueueFile", bad).await["error"]["code"],
        "not_found"
    );
    let mut bad = f.enqueue(&app, id);
    bad["caption"] = json!("a".repeat(1025));
    assert_eq!(
        call(&app, "enqueueFile", bad).await["error"]["code"],
        "invalid_request"
    );
    let a = app.core.accounts().get("fixture").await.unwrap().unwrap();
    let stage = app
        .ingress
        .store()
        .unwrap()
        .recover(&app.ingress.fs_owner(&a), id)
        .unwrap();
    let path = stage.managed_path();
    // This regression exercises stored aliases, rather than keeping a live
    // descriptor which independently vetoes the new reader-window inspection.
    drop(stage);
    // A generic pre-existing core reference may use a different absolute spelling.
    let alias = f.source.path().join("stage-alias");
    std::os::unix::fs::symlink(path.parent().unwrap(), &alias).unwrap();
    let saved = alias.join("bytes").to_str().unwrap().to_owned();
    app.read(move|db|{
        db.conn().execute("INSERT INTO media_file(path,account_id,kind,last_access_at,created_at) VALUES (?1,'fixture','full',1,1)",[saved]).map_err(ch_db::Error::from)?;
        Ok(())
    }).await.unwrap();
    let mut cancel = f.scope(&app);
    cancel["stageId"] = json!(id);
    assert_eq!(
        call(&app, "cancelFileSelection", cancel.clone()).await["ok"],
        true
    );
    let retained = f.state(&app, "one", "ready").await;
    assert!(retained["error"].is_object());
    assert!(path.is_file());
    app.read(|db| {
        db.conn()
            .execute("DELETE FROM media_file", [])
            .map_err(ch_db::Error::from)?;
        Ok(())
    })
    .await
    .unwrap();
    let alias = format!("{}/./bytes", path.parent().unwrap().display());
    app.read(move |db| {
        let params = json!({"account_id":"fixture","chat_id":"chat","path":alias});
        db.conn().execute("INSERT INTO outbox(account_id,chat_id,client_id,kind,method,params_json,state,created_at,updated_at) VALUES ('fixture','chat','old-file','send_file','messages.send_file',?1,'failed',0,0)",[params.to_string()]).map_err(ch_db::Error::from)?;
        Ok(())
    }).await.unwrap();
    assert_eq!(
        call(&app, "cancelFileSelection", cancel.clone()).await["ok"],
        true
    );
    f.state(&app, "one", "ready").await;
    assert!(path.is_file());
    // A legacy row with a missing required path cannot prove that no reference exists.
    app.read(|db| {
        db.conn()
            .execute(
                "UPDATE outbox SET params_json='{}' WHERE client_id='old-file'",
                [],
            )
            .map_err(ch_db::Error::from)?;
        Ok(())
    })
    .await
    .unwrap();
    assert_eq!(
        call(&app, "cancelFileSelection", cancel.clone()).await["ok"],
        true
    );
    f.state(&app, "one", "ready").await;
    assert!(path.is_file());
    app.read(|db| {
        db.conn()
            .execute("DELETE FROM outbox WHERE client_id='old-file'", [])
            .map_err(ch_db::Error::from)?;
        Ok(())
    })
    .await
    .unwrap();
    assert_eq!(call(&app, "cancelFileSelection", cancel).await["ok"], true);
    f.state(&app, "one", "cancelled").await;
    assert!(!path.exists());
    assert!(f.calls().is_empty());
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cap_shapes_and_optional_presence_are_checked_before_launch() {
    for cap in [
        json!(false),
        json!({"max_bytes":null}),
        json!({"max_bytes":0}),
        json!({"max_bytes":"100"}),
    ] {
        let (f, app) = Fixture::new(json!({"send.file":cap})).await;
        assert_eq!(f.start(&app, "bad").await["error"]["code"], "unsupported");
        assert!(
            f.page(&app, None).await["items"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        app.shutdown().await;
    }
    let (f, app) = Fixture::new(json!({"send.file":true})).await;
    f.start(&app, "no-as-file").await;
    let ready = f.state(&app, "no-as-file", "ready").await;
    let mut p = f.enqueue(&app, ready["stageId"].as_str().unwrap());
    assert_eq!(
        call(&app, "enqueueFile", p.clone()).await["error"]["code"],
        "unsupported"
    );
    p["asFile"] = json!(false);
    p["spoiler"] = json!(true);
    assert_eq!(
        call(&app, "enqueueFile", p).await["error"]["code"],
        "unsupported"
    );
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn uncertain_unlink_keeps_charge_and_full_store_refuses_new_keys() {
    let (f, app) = Fixture::new(caps()).await;
    f.start(&app, "discard").await;
    let ready = f.state(&app, "discard", "ready").await;
    let initial = f.page(&app, None).await["remainingRequestKeys"].clone();
    *lock(&app.ingress.checkpoint) = Some(Arc::new(|point| {
        if point == "discard-settlement" {
            Err(fs::Error::Unknown)
        } else {
            Ok(())
        }
    }));
    let mut p = f.scope(&app);
    p["stageId"] = ready["stageId"].clone();
    call(&app, "cancelFileSelection", p).await;
    f.state(&app, "discard", "failed").await;
    assert_eq!(app.ingress.store().unwrap().inventory().total.slots, 0);
    assert_eq!(f.start(&app, "new").await["error"]["code"], "conflict");
    assert_eq!(f.start(&app, "discard").await["value"]["state"], "failed");
    assert_eq!(f.page(&app, None).await["remainingRequestKeys"], initial);
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hidden_startup_manifests_are_imported_after_owner_lifecycle_refresh() {
    let (f, app) = Fixture::new(caps()).await;
    f.start(&app, "before").await;
    let ready = f.state(&app, "before", "ready").await;
    let root = app.core.host().config().upload_dir("fixture");
    app.shutdown().await;
    drop(app);
    let hidden = f.root.path().join("fixture-hidden-uploads");
    std::fs::rename(&root, &hidden).unwrap();
    let app = f.reopen().await;
    assert_eq!(
        f.page(&app, None).await["items"].as_array().unwrap().len(),
        0
    );
    app.core
        .accounts()
        .set_enabled("fixture", false)
        .await
        .unwrap();
    std::fs::rename(hidden, root).unwrap();
    app.core
        .accounts()
        .set_enabled("fixture", true)
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let page = f.page(&app, None).await;
            if page["items"][0]["stageId"] == ready["stageId"] {
                assert!(page["items"][0]["requestKey"].is_null());
                assert_eq!(page["items"][0]["state"], "ready");
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert!(f.calls().is_empty());
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn equal_birth_replacement_cannot_observe_old_terminal_metadata_or_reuse_key() {
    let (f, mut app) = Fixture::new(caps()).await;
    app.set_open_file_dialog(Arc::new(Held::default()));
    f.start(&app, "old").await;
    let ready = f.state(&app, "old", "choosing").await;
    let mut cancel=f.scope(&app);cancel["stageId"]=ready["stageId"].clone();
    assert_eq!(call(&app,"cancelFileSelection",cancel).await["ok"],true);
    f.state(&app,"old","cancelled").await;
    // Use a true terminal chooser receipt with no copied byte history. Actual
    // protected Ready stages independently veto removal instead of being erased.
    let owner = app.core.accounts().get("fixture").await.unwrap().unwrap();
    app.core.accounts().remove("fixture").await.unwrap();
    app.read(move|db|{
        // The same synthetic wall-clock millisecond is returned on both creations.
        let sql=format!("CREATE TRIGGER same_birth AFTER INSERT ON account BEGIN UPDATE account SET created_at={} WHERE account_id=NEW.account_id; END;",owner.created_at);
        db.conn().execute_batch(&sql).map_err(ch_db::Error::from)?;
        Ok(())
    }).await.unwrap();
    let replacement = app
        .core
        .accounts()
        .add(NewAccount::new("ingress_fixture").id("fixture"))
        .await
        .unwrap();
    assert_eq!(replacement.created_at, owner.created_at);
    let page = f.page(&app, None).await;
    assert_eq!(page["items"].as_array().unwrap().len(), 0);
    assert!(
        f.page(&app, Some("old")).await["items"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(f.start(&app, "old").await["error"]["code"], "not_found");
    let mut cancel = f.scope(&app);
    cancel["stageId"] = ready["stageId"].clone();
    assert_eq!(
        call(&app, "cancelFileSelection", cancel).await["error"]["code"],
        "not_found"
    );
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn copy_publication_guard_drains_before_removing_account_directory() {
    let (f, app) = Fixture::new(caps()).await;
    let app = Arc::new(app);
    let (reached, rx) = tokio::sync::oneshot::channel();
    let reached = Mutex::new(Some(reached));
    let (release, end) = std::sync::mpsc::channel();
    let end = Mutex::new(end);
    *lock(&app.ingress.checkpoint) = Some(Arc::new(move |point| {
        if point == "copy-publication"
            && let Some(signal) = lock(&reached).take()
        {
            let _ = signal.send(());
            lock(&end).recv_timeout(Duration::from_secs(8)).unwrap();
        }
        Ok(())
    }));
    let owner = app.core.accounts().get("fixture").await.unwrap().unwrap();
    let (revoked, lease) = app.core.accounts().storage_lease(&owner).await.unwrap();
    drop(lease);
    f.start(&app, "copy").await;
    tokio::time::timeout(Duration::from_secs(8), rx)
        .await
        .unwrap()
        .unwrap();
    let removing = app.clone();
    let task = tokio::spawn(async move {
        removing.core.accounts().remove("fixture").await.unwrap();
    });
    tokio::time::timeout(Duration::from_secs(5), revoked.cancelled())
        .await
        .unwrap();
    assert!(!task.is_finished());
    assert!(app.core.host().config().state_dir("fixture").exists());
    release.send(()).unwrap();
    task.await.unwrap();
    app.shutdown().await;
    assert!(!app.core.host().config().upload_dir("fixture").exists());
    assert!(f.calls().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn lost_consume_after_commit_recovers_exact_row_and_never_enqueues_again() {
    let (f, app) = Fixture::new(caps()).await;
    *lock(&app.ingress.checkpoint) = Some(Arc::new(|pt| {
        if pt == "committed" {
            Err(fs::Error::Unknown)
        } else {
            Ok(())
        }
    }));
    f.start(&app, "lost").await;
    let ready = f.state(&app, "lost", "ready").await;
    let id = ready["stageId"].as_str().unwrap();
    call(&app, "enqueueFile", f.enqueue(&app, id)).await;
    f.state(&app, "lost", "enqueued").await;
    app.shutdown().await;
    drop(app);
    let app = f.reopen().await;
    let row = f.page(&app, None).await["items"][0].clone();
    assert_eq!(row["state"], "enqueued");
    assert_eq!(row["outboxRow"], "present");
    assert_eq!(
        call(&app, "enqueueFile", f.enqueue(&app, id)).await["value"]["outboxId"],
        row["outboxId"]
    );
    assert_eq!(app.outbox.list("fixture").unwrap().len(), 1);
    assert!(f.calls().len() <= 1);
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn quota_and_receipt_bounds_preserve_exact_scope_and_continuations() {
    let (f, app) = Fixture::new(caps()).await;
    f.start(&app, "first").await;
    f.state(&app, "first", "ready").await;
    let owner = app.core.accounts().get("fixture").await.unwrap().unwrap();
    let fsowner = app.ingress.fs_owner(&owner);
    let mut inv = app.ingress.store().unwrap().inventory();
    assert!(inv.complete);
    inv.total.slots = 16;
    assert!(storage::budget(&inv, &fsowner, 1).is_err());
    inv.total.slots = 0;
    inv.total.bytes = (8u64 << 30) - 1;
    assert!(storage::budget(&inv, &fsowner, 1).is_ok());
    assert!(storage::budget(&inv, &fsowner, 2).is_err());
    inv.total.bytes = 0;
    inv.per_directory.values_mut().next().unwrap().bytes = (4u64 << 30) - 1;
    assert!(storage::budget(&inv, &fsowner, 1).is_ok());
    assert!(storage::budget(&inv, &fsowner, 2).is_err());
    // Populate synthetic process receipts without opening thousands of native dialogs.
    {
        let mut l = lock(&app.ingress.ledger);
        let base = l.entries.values().next().unwrap().clone();
        for k in 1..KEYS {
            let mut e = base.clone();
            e.stage = format!("{k:032x}");
            e.key = Some(format!("key{k}"));
            e.state = State::Cancelled;
            e.bound = None;
            e.active = None;
            l.insert(e);
        }
    }
    let page = f.page(&app, None).await;
    assert_eq!(page["items"].as_array().unwrap().len(), PAGE);
    assert!(serde_json::to_vec(&page).unwrap().len() <= MAX_REPLY);
    assert_eq!(page["remainingRequestKeys"], 0);
    let cursor = page["nextCursor"].clone();
    let next = call(
        &app,
        "listFileStages",
        json!({"thread":f.thread,"requestKey":null,"cursor":cursor}),
    )
    .await;
    assert_eq!(next["value"]["items"].as_array().unwrap().len(), PAGE);
    assert_ne!(
        next["value"]["items"][0]["stageId"],
        page["items"][0]["stageId"]
    );
    let mut other = f.thread.clone();
    other.topic_id = None;
    assert_eq!(
        call(
            &app,
            "listFileStages",
            json!({"thread":other,"requestKey":null,"cursor":cursor})
        )
        .await["error"]["code"],
        "invalid_request"
    );
    assert_eq!(f.start(&app, "fresh").await["error"]["code"], "conflict");
    assert_eq!(f.start(&app, "first").await["value"]["state"], "ready");
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn four_owned_jobs_refuse_a_fifth_before_binding_the_key() {
    let (f, mut app) = Fixture::new(caps()).await;
    let held = Arc::new(Held::default());
    app.set_open_file_dialog(held.clone());
    let mut callbacks = Vec::new();
    for n in 0..JOBS {
        assert_eq!(f.start(&app, &format!("hold-{n}")).await["ok"], true);
        let cb = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Some(cb) = lock(&held.0).take() {
                    return cb;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        callbacks.push(cb);
    }
    {
        let _preflight = app.ingress.starts.lock().await;
        let refusal = tokio::time::timeout(Duration::from_secs(1), f.start(&app, "preflight-busy"))
            .await
            .unwrap();
        assert_eq!(refusal["error"]["code"], "conflict");
        assert_eq!(f.start(&app, "hold-0").await["value"]["state"], "choosing");
    }
    assert_eq!(f.start(&app, "fifth").await["error"]["code"], "conflict");
    assert_eq!(f.start(&app, "hold-0").await["value"]["state"], "choosing");
    assert_eq!(
        f.page(&app, None).await["remainingRequestKeys"],
        KEYS - JOBS
    );
    for cb in callbacks {
        cb(Ok(None));
    }
    f.state(&app, "hold-0", "cancelled").await;
    assert!(f.calls().is_empty());
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn retained_bytes_and_orphan_entries_refuse_new_keys_but_allow_ready_send() {
    let (f, app) = Fixture::new(caps()).await;
    let mut ready = Value::Null;
    for n in 0..16 {
        let key = format!("keep-{n}");
        assert_eq!(f.start(&app, &key).await["ok"], true);
        ready = f.state(&app, &key, "ready").await;
        // Wait for the previous owned blocking task to release the single scan slot.
        let permit = app.ingress.scan.acquire().await.unwrap();
        drop(permit);
    }
    assert_eq!(app.ingress.store().unwrap().inventory().total.slots, 16);
    assert_eq!(f.start(&app, "excess").await["error"]["code"], "conflict");
    assert_eq!(
        f.start(&app, "keep-15").await["value"]["stageId"],
        ready["stageId"]
    );
    assert_eq!(f.page(&app, None).await["remainingRequestKeys"], KEYS - 16);
    let id = ready["stageId"].as_str().unwrap();
    assert_eq!(
        call(&app, "enqueueFile", f.enqueue(&app, id)).await["ok"],
        true
    );
    f.state(&app, "keep-15", "enqueued").await;
    let mut cancel = f.scope(&app);
    cancel["stageId"] = f.page(&app, Some("keep-0")).await["items"][0]["stageId"].clone();
    assert_eq!(call(&app, "cancelFileSelection", cancel).await["ok"], true);
    f.state(&app, "keep-0", "cancelled").await;
    let foreign = app
        .core
        .host()
        .config()
        .upload_dir("fixture")
        .join("unknown-entry");
    std::fs::create_dir(&foreign).unwrap();
    assert!(!app.ingress.store().unwrap().inventory().complete);
    assert_eq!(
        f.start(&app, "unaccounted").await["error"]["code"],
        "conflict"
    );
    assert_eq!(f.page(&app, None).await["remainingRequestKeys"], KEYS - 16);
    assert!(foreign.exists());
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn lost_plugin_reply_leaves_one_ambiguous_delivery_and_no_retry_route() {
    let (f, app) = Fixture::new(caps()).await;
    std::fs::write(f.root.path().join("lose-reply"), b"yes").unwrap();
    f.start(&app, "ambiguous").await;
    let ready = f.state(&app, "ambiguous", "ready").await;
    let id = ready["stageId"].as_str().unwrap();
    let params = f.enqueue(&app, id);
    call(&app, "enqueueFile", params.clone()).await;
    let accepted = f.state(&app, "ambiguous", "enqueued").await;
    let cid = accepted["outboxId"].as_str().unwrap();
    let row = tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let rows = call(&app, "listOutbox", json!({"thread":f.thread})).await;
            let row = &rows["value"][0];
            if row["state"] == "failed" {
                break row.clone();
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(row["outcomeUnknown"], true);
    assert_eq!(
        call(&app, "retryOutbox", json!({"thread":f.thread,"id":cid})).await["error"]["code"],
        "unsupported"
    );
    assert_eq!(
        call(&app, "enqueueFile", params).await["value"]["outboxId"],
        cid
    );
    assert_eq!(f.calls().len(), 1);
    assert_eq!(app.outbox.list("fixture").unwrap().len(), 1);
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rolled_back_removal_reimports_verified_manifest_with_retired_key_isolation() {
    let (f, app) = Fixture::new(caps()).await;
    assert_eq!(f.start(&app, "old-generation").await["ok"], true);
    let ready = f.state(&app, "old-generation", "ready").await;
    let id = ready["stageId"].as_str().unwrap();
    let ordinal = lock(&app.ingress.ledger).ids[id];
    // Leave a current, successful inventory. Rollback need not publish a new event.
    f.page(&app, None).await;
    app.tasks.lock().await.pump.as_ref().unwrap().abort();
    app.read(|db|{
        db.conn().execute_batch("CREATE TRIGGER refuse_remove BEFORE DELETE ON account BEGIN SELECT RAISE(ABORT,'synthetic failure'); END;").map_err(ch_db::Error::from)?;
        Ok(())
    }).await.unwrap();
    assert!(app.core.accounts().remove("fixture").await.is_err());
    let restored = f.page(&app, None).await;
    assert_eq!(restored["items"][0]["stageId"], ready["stageId"]);
    assert_eq!(lock(&app.ingress.ledger).ids[id], ordinal);
    assert_eq!(restored["items"][0]["state"], "ready");
    assert!(restored["items"][0]["requestKey"].is_null());
    assert_eq!(restored["remainingRequestKeys"], KEYS - 1);
    assert!(
        f.page(&app, Some("old-generation")).await["items"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        f.start(&app, "old-generation").await["error"]["code"],
        "not_found"
    );
    let mut cancel = f.scope(&app);
    cancel["stageId"] = ready["stageId"].clone();
    assert_eq!(call(&app, "cancelFileSelection", cancel).await["ok"], true);
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn cancelled_shutdown_waiters_keep_writer_lock_and_temp_directory_until_io_settles() {
    let (f, mut app) = Fixture::new(caps()).await;
    let disposable = tempfile::tempdir().unwrap();
    let disposable_path = disposable.path().to_owned();
    app._demo = Some(Arc::new(disposable));
    let app = Arc::new(app);
    let (reached, rx) = tokio::sync::oneshot::channel();
    let reached = Mutex::new(Some(reached));
    let (release, end) = std::sync::mpsc::channel();
    let end = Mutex::new(end);
    *lock(&app.ingress.checkpoint) = Some(Arc::new(move |pt| {
        if pt == "copy-publication"
            && let Some(signal) = lock(&reached).take()
        {
            let _ = signal.send(());
            lock(&end).recv_timeout(Duration::from_secs(10)).unwrap();
        }
        Ok(())
    }));
    assert_eq!(f.start(&app, "shutdown").await["ok"], true);
    tokio::time::timeout(Duration::from_secs(8), rx)
        .await
        .unwrap()
        .unwrap();
    let waiter_app = app.clone();
    let first = tokio::spawn(async move {
        waiter_app.shutdown().await;
    });
    tokio::time::timeout(Duration::from_secs(5), app.ingress.stop.cancelled())
        .await
        .unwrap();
    first.abort();
    let _ = first.await;
    assert!(
        tokio::time::timeout(Duration::from_millis(40), app.shutdown())
            .await
            .is_err()
    );
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(f.root.path().join("app.lock"))
        .unwrap();
    drop(app);
    assert!(file.try_lock().is_err());
    assert!(disposable_path.exists());
    release.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(8), async {
        while disposable_path.exists() || file.try_lock().is_err() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    assert!(f.calls().is_empty());
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn critical_live_journal_refusal_is_sticky_visible_and_never_unlinks_or_accepts_fresh_actions() {
    let (f,app)=Fixture::new(caps()).await;
    f.start(&app,"storage-failure").await;
    let ready=f.state(&app,"storage-failure","ready").await;
    let id=ready["stageId"].as_str().unwrap();
    let bytes=app.core.host().config().upload_dir("fixture").join(id).join("bytes");
    let metadata=bytes.with_file_name("manifest.json");
    let before=std::fs::read(&metadata).unwrap();
    app.core.open_db().unwrap().conn().execute("INSERT INTO managed_ready_retirement(stage_id,nonce,birth_nonce,
        client_id,account_id,plugin_id,account_created_at,path,identity_json,created_at,updated_at)
        SELECT stage_id,'dddddddddddddddddddddddddddddddd',nonce,client_id,account_id,plugin_id,account_created_at,
        path,identity_json,0,0 FROM managed_stage_publication WHERE stage_id=?1",[id]).unwrap();
    let mut events=app.subscribe();let mut cancel=f.scope(&app);cancel["stageId"]=ready["stageId"].clone();
    assert_eq!(call(&app,"cancelFileSelection",cancel).await["ok"],true);
    tokio::time::timeout(Duration::from_secs(6),async {
        loop {if matches!(events.recv().await.unwrap(),crate::Invalidation::StorageUnavailable) {break;}}
    }).await.unwrap();
    assert!(app.core.storage_failed());
    // Preferences cannot bypass the same actual sticky Core failure, even when
    // invoking their owned worker directly rather than the App request guard.
    assert!(matches!(app.preferences.get().await,Err(crate::wire::Failure::StorageUnavailable)));
    let preferences=crate::preferences::Preferences::default();
    assert!(matches!(app.preferences.save("0".into(),preferences).await,Err(crate::wire::Failure::StorageUnavailable)));
    // The cache-only shared read worker has the same sticky refusal even when
    // called directly, outside App::request's entry guard.
    assert!(matches!(app.pinned.search_cache(f.thread.clone(),"needle".into(),0,32,0,crate::pinned::SearchContext::Session(None)).await,
        Err(crate::wire::Failure::StorageUnavailable)));
    assert!(matches!(app.pinned.open_cached(f.thread.clone(),"saved-message".into(),50,None).await,
        Err(crate::wire::Failure::StorageUnavailable)));
    assert_eq!(call(&app,"inventory",json!({})).await["error"]["code"],"unavailable");
    assert_eq!(call(&app,"inventory",json!({})).await["error"]["reason"],"storageUnavailable");
    let mut late=app.subscribe();
    assert!(matches!(tokio::time::timeout(Duration::from_secs(3),late.recv()).await.unwrap().unwrap(),crate::Invalidation::StorageUnavailable));
    assert_eq!(std::fs::read(bytes).unwrap(),b"reviewed bytes");assert_eq!(std::fs::read(metadata).unwrap(),before);
    assert!(f.calls().is_empty());
    assert_eq!(app.core.open_db().unwrap().conn().query_row("SELECT count(*) FROM managed_ready_receipt",[],|r|r.get::<_,i64>(0)).unwrap(),0);
    app.shutdown().await;
}


#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn missing_protected_copy_does_not_free_a_new_selection_on_reopen() {
    let (f,app)=Fixture::new(caps()).await;
    f.start(&app,"original-charge").await;let original=f.state(&app,"original-charge","ready").await;
    let stage=app.core.host().config().upload_dir("fixture").join(original["stageId"].as_str().unwrap());
    app.shutdown().await;drop(app);
    std::fs::rename(stage,f.root.path().join("retained-original-stage")).unwrap();
    let app=f.reopen().await;
    assert_eq!(f.start(&app,"false-free-slot").await["error"]["code"],"conflict");
    assert!(app.ingress.store().unwrap().inventory().complete);
    assert_eq!(app.ingress.store().unwrap().inventory().total.slots,0,
        "named inventory alone would falsely offer another slot");
    assert!(f.root.path().join("retained-original-stage/bytes").exists());
    assert_eq!(f.calls().len(),0);app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn application_file_composer_keeps_exact_history_and_caption_while_real_gc_releases_the_sixteen_file_limit() {
    let mut capabilities=caps();capabilities["send.file"]["source_release"]=json!("on_success");
    let (f,app)=Fixture::new(capabilities).await;
    let mut first=None;
    for n in 0..17u32 {
        let key=format!("collected-{n}");assert_eq!(f.start(&app,&key).await["ok"],true);
        let ready=f.state(&app,&key,"ready").await;let stage=ready["stageId"].as_str().unwrap().to_owned();
        let params=f.enqueue(&app,&stage);let enqueued=call(&app,"enqueueFile",params.clone()).await;
        assert_eq!(enqueued["ok"],true,"file enqueue refused before GC: iteration={n}; diagnostics={}",
            f.enqueue_diagnostics(&app,&stage,&enqueued));
        let accepted=f.state(&app,&key,"enqueued").await;let client=accepted["outboxId"].as_str().unwrap().to_owned();
        let mut polls=0u32;let mut last_source=None;let mut last_capacity=None;let mut waiting="source";
        let collected=tokio::time::timeout(Duration::from_secs(10),async {
            loop {
                polls+=1;
                let db=app.core.open_db().unwrap();let source:bool=db.conn().query_row("SELECT EXISTS(SELECT 1 FROM managed_source WHERE stage_id=?1)",[&stage],|r|r.get(0)).unwrap();drop(db);
                last_source=Some(source);
                if !source {
                    waiting="binding";
                    let owner=app.core.accounts().storage_binding_for("fixture").await.unwrap();
                    waiting="capacity";
                    let capacity=app.core.stage_publisher().check_capacity(&owner,14).await;
                    last_capacity=Some(capacity);
                    if capacity.is_ok() {break;}
                }
                waiting="poll_delay";
                assert!(!app.core.storage_failed());tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }).await;
        collected.unwrap_or_else(|_| {
            // Timeout-only bounded metadata: no paths, payloads, random IDs or raw errors.
            let inventory=app.ingress.store().ok().map(|store| {
                let i=store.inventory();json!({"complete":i.complete,"slots":i.total.slots,"bytes":i.total.bytes})
            });
            let gc=app.core.open_db().ok().map(|db| {
                let conn=db.conn();let mut counts=serde_json::Map::new();
                for table in ["managed_source","managed_stage_publication","managed_source_retirement",
                    "managed_source_retained","managed_ready_retirement","managed_ready_retained"] {
                    let count=conn.query_row(&format!("SELECT count(*),coalesce(sum(stage_id=?1),0) FROM {table}"),[&stage],
                        |r|Ok(json!({"total":r.get::<_,i64>(0)?,"stage":r.get::<_,i64>(1)?}))).ok();
                    counts.insert(table.into(),json!(count));
                }
                let phase=|table:&str,column:&str|conn.query_row(&format!("SELECT coalesce((SELECT CASE
                    WHEN {column} IN ('intent','marked','bytes_absent','stage_absent') THEN {column} ELSE 'invalid' END
                    FROM {table} WHERE stage_id=?1),'absent')"),[&stage],|r|r.get::<_,String>(0)).ok();
                let refs=conn.query_row("SELECT count(*) FROM managed_ref WHERE source_id IN
                    (SELECT id FROM managed_source WHERE stage_id=?1)",[&stage],|r|r.get::<_,i64>(0)).ok();
                json!({"counts":counts,"sourcePhase":phase("managed_source_retirement","phase"),
                    "retainedPhase":phase("managed_source_retained","last_phase"),"sourceRefs":refs})
            });
            let stage_dir=app.core.host().config().upload_dir("fixture").join(&stage);
            panic!("file GC timed out: iteration={n}; polls={polls}; waiting={waiting}; last_source={last_source:?}; last_capacity={last_capacity:?}; storage_failed={}; stage_present={:?}; bytes_present={:?}; inventory={inventory:?}; gc={gc:?}; delivery={}",
                app.core.storage_failed(),stage_dir.try_exists().ok(),stage_dir.join("bytes").try_exists().ok(),f.delivery_diagnostics(&app,&client));
        });
        let resolved=f.state(&app,&key,"enqueued").await;assert_eq!(resolved["outboxRow"],"missing");
        assert_eq!(app.outbox.get_by_client_id(&client).unwrap().unwrap().state,ch_core::outbox::OutboxState::Sent);
        assert_eq!(app.ingress.store().unwrap().inventory().total.slots,0);
        assert!(!app.core.host().config().upload_dir("fixture").join(&stage).exists());
        assert_eq!(call(&app,"enqueueFile",params.clone()).await["ok"],true,"a repeated accepted intent reads history without reopening or resending");
        assert_eq!(f.calls().len(),n as usize+1);
        if first.is_none() {first=Some((key,stage,params));}
    }
    let (key,stage,params)=first.unwrap();
    assert_eq!(f.start(&app,&key).await["value"]["stageId"],stage);
    let mut changed=params;changed["caption"]=json!("different intent");
    assert_eq!(call(&app,"enqueueFile",changed).await["error"]["code"],"conflict");
    assert_eq!(f.calls().len(),17);
    assert!(f.calls().iter().all(|call|call["caption"]==" literal  " && call["body"]=="reviewed bytes"));
    app.shutdown().await;
}

const MP4_HEADER: &[u8] = b"\0\0\0\x10ftypmp42\0\0\0\0";

fn telegram_mp4_fixture() -> Vec<u8> {
    fn atom(kind: &[u8; 4], bytes: &[u8]) -> Vec<u8> {
        [(8 + bytes.len() as u32).to_be_bytes().as_slice(), kind, bytes].concat()
    }
    let dimensions = [vec![0; 76], (640_u32 << 16).to_be_bytes().to_vec(), (360_u32 << 16).to_be_bytes().to_vec()].concat();
    let duration = [vec![0; 12], 1000_u32.to_be_bytes().to_vec(), 2500_u32.to_be_bytes().to_vec()].concat();
    let media = [atom(b"mdhd", &duration), atom(b"hdlr", b"\0\0\0\0\0\0\0\0vide")].concat();
    let track = [atom(b"tkhd", &dimensions), atom(b"mdia", &media)].concat();
    [MP4_HEADER, &atom(b"moov", &atom(b"trak", &track))].concat()
}

async fn stage_album_input(f: &Fixture, app: &App, key: &str, bytes: &[u8]) -> String {
    std::fs::write(f.source.path().join("report.txt"), bytes).unwrap();
    assert_eq!(f.start(app, key).await["ok"], true);
    let ready = f.state(app, key, "ready").await;
    let id = ready["stageId"].as_str().unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while {
            let ledger = lock(&app.ingress.ledger);
            ledger.entries[&ledger.ids[id]].active.is_some()
        } {
            tokio::task::yield_now().await;
        }
    }).await.unwrap();
    id.to_owned()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn scheduled_album_keeps_exact_order_and_reply_and_only_collects_confirmed_stages() {
    for outcome in ["confirmed", "partial-scheduled-album", "lose-reply"] {
        let confirmed = outcome == "confirmed";
        let (f, app) = Fixture::new(json!({
            "send.file":{"mp4_video":true}, "send.album":{"max":10,"layout":"grouped_messages"},
            "send.schedule":true, "send.schedule_album":true,
        })).await;
        tokio::time::timeout(Duration::from_secs(5), async {
            while call(&app, "inventory", json!({})).await["value"]["composerAccess"]["scheduleAlbum"] != true {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }).await.unwrap();
        app.core.ingest().with_ingest(|ingest| {
            let db = ingest.db().conn();
            let chat = ch_db::get_conversation(db, "fixture", "chat").unwrap().unwrap();
            ch_db::insert_message(db, &ch_db::MessageRow { conversation_id: chat.id, topic_id: Some("topic".into()),
                message_id: "201".into(), direction: "in".into(), text: Some("Unrelated History message".into()),
                created_at: 20, sent_at: 20, ..Default::default() }).unwrap();
        }).await.unwrap();
        let history = call(&app, "history", json!({"thread":f.thread,"window":{"kind":"latest"},"limit":20})).await;
        let parent = history["value"]["items"].as_array().unwrap().iter()
            .map(|row| &row["message"]).find(|message| message["messageId"] == "201").unwrap();
        let selected = json!({"messageId":"201","rowKey":parent["rowKey"],"ownerContext":history["value"]["ownerContext"]});
        let photo = stage_album_input(&f, &app, "scheduled-photo", b"\xff\xd8\xffalbum fixture").await;
        let video = stage_album_input(&f, &app, "scheduled-video", &telegram_mp4_fixture()).await;
        let stage_ids = [video, photo];
        let date = (ch_db::now_millis() / 1000 + 300) * 1000;
        let mut request = f.scope(&app);
        request["caption"] = json!("Scheduled album caption");
        request["stageIds"] = json!(stage_ids);
        request["scheduleAt"] = json!(date.to_string());
        request["replyTo"] = selected;
        let envelope = json!({"id":"schedule-album","request":{"method":"sendStagedAlbum","params":request}}).to_string();
        assert!(crate::wire::valid_scheduled_text_transport_frame(&envelope));
        let duplicate = envelope.replacen(r#""scheduleAt":"#, r#""schedule\u0041t":null,"scheduleAt":"#, 1);
        assert!(!crate::wire::valid_scheduled_text_transport_frame(&duplicate));
        let mut silent = request.clone();
        silent["silent"] = json!(true);
        assert_eq!(call(&app, "sendStagedAlbum", silent).await["error"]["code"], "invalid_request");
        assert!(f.calls().is_empty());
        if !confirmed { std::fs::write(f.root.path().join(outcome), b"").unwrap(); }
        let result = call(&app, "sendStagedAlbum", request.clone()).await;
        if confirmed {
            assert_eq!(result["value"], json!({"status":"scheduled","scheduleAt":date.to_string(),
                "scheduledMessageIds":["201","202"]}), "{result}");
            tokio::time::timeout(Duration::from_secs(10), async {
                loop {
                    let closed = {
                        let ledger = lock(&app.ingress.ledger);
                        stage_ids.iter().all(|id| ledger.entries.get(&ledger.ids[id])
                            .is_some_and(|entry| entry.state == State::Cancelled && entry.bound.is_none()))
                    };
                    if closed && app.ingress.store().unwrap().inventory().total.slots == 0 { break; }
                    assert!(!app.core.storage_failed());
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            }).await.unwrap();
        } else {
            assert_eq!(result["error"]["outcomeUnknown"], true, "{result}");
            assert_eq!(app.ingress.store().unwrap().inventory().total.slots, 2);
            let items = f.page(&app, None).await["items"].as_array().unwrap().clone();
            assert_eq!(items.len(), 2);
            assert!(items.iter().all(|stage| stage["state"] == "albumUnknown"));
            for stage in &stage_ids {
                let mut discard = f.scope(&app);
                discard["stageId"] = json!(stage);
                assert_eq!(call(&app, "cancelFileSelection", discard).await["ok"], false);
            }
        }
        let db = app.core.open_db().unwrap();
        let original: (String, String, i64, Option<String>, Option<String>) = db.conn().query_row(
            "SELECT stage_ids_json,reply_id,schedule_at,result_ids_json,grouped_id FROM managed_scheduled_album", [],
            |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?,row.get(4)?)),
        ).unwrap();
        assert_eq!(serde_json::from_str::<Vec<String>>(&original.0).unwrap().as_slice(), stage_ids.as_slice());
        assert_eq!((original.1.as_str(), original.2), ("201", date));
        assert_eq!(original.3.as_deref(), confirmed.then_some(r#"["201","202"]"#));
        assert_eq!(original.4.as_deref(), confirmed.then_some("-23"));
        for mutation in [
            "DELETE FROM managed_scheduled_album",
            "DELETE FROM managed_album_attempt",
            "DELETE FROM managed_album_member",
            "UPDATE managed_album_member SET stage_id=stage_id",
            "INSERT INTO managed_album_member(stage_id,attempt_id) SELECT '00000000000000000000000000000000',id FROM managed_album_attempt",
        ] {
            assert!(db.conn().execute(mutation, []).is_err(), "{mutation}");
        }
        let saved: (i64, String) = db.conn().query_row(
            "SELECT (SELECT count(*) FROM message),text FROM message WHERE message_id='201'", [],
            |row| Ok((row.get(0)?,row.get(1)?)),
        ).unwrap();
        assert_eq!(saved, (1, "Unrelated History message".into()));
        drop(db);
        assert_eq!(call(&app, "sendStagedAlbum", request).await["ok"], false);
        let trace = f.calls();
        assert_eq!(trace.len(), 1);
        assert_eq!(trace[0]["scheduleAt"], json!(ch_protocol::common::Timestamp::from_unix_millis(date).unwrap()));
        assert_eq!(trace[0]["replyTo"], "201");
        assert_eq!(trace[0]["topicId"], "topic");
        assert_eq!(trace[0]["files"][0]["kind"], "video");
        assert_eq!(trace[0]["files"][1]["kind"], "photo");
        app.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn album_adopts_original_stages_together_and_never_replays_a_lost_reply() {
    for (layout, lose_reply, cutoff) in [
        ("single_message", false, false), ("single_message", true, false),
        ("grouped_messages", false, false), ("grouped_messages", true, false),
        ("grouped_messages", false, true),
    ] {
        let telegram = layout == "grouped_messages";
        let silent = telegram && !lose_reply && !cutoff;
        let (mut f, app) = Fixture::new(json!({
            "send.file": {"mp4_video":true},
            "send.album": {"max":10,"layout":layout},
            "send.silent": telegram,
        })).await;
        let unknown = lose_reply || cutoff;
        if cutoff {
            f.thread.topic_id = None;
            std::fs::write(f.root.path().join("mixed-watermark"), b"").unwrap();
            app.read(|db| {
                let db = db.conn();
                let chat = ch_db::get_conversation(db, "fixture", "chat")?.unwrap();
                // Use the canonical clear transaction to install an earlier
                // acknowledged boundary on an ordinary chat.
                let tx = db.unchecked_transaction().unwrap();
                tx.execute("DELETE FROM topic WHERE conversation_id=?1", [chat.id]).unwrap();
                let before = ch_db::history_generation(&tx, chat.id)?;
                ch_db::clear_history_in_transaction(&tx, &before, 201)?;
                tx.commit().unwrap();
                Ok(())
            }).await.unwrap();
        }
        let video = if telegram { telegram_mp4_fixture() } else { MP4_HEADER.to_vec() };
        let ids = [
            stage_album_input(&f, &app, "photo", b"\xff\xd8\xffalbum fixture").await,
            stage_album_input(&f, &app, "video", &video).await,
        ];
        let mut request = f.scope(&app);
        request["caption"] = json!("Album caption");
        request["stageIds"] = json!([ids[1], "f".repeat(32)]);
        assert_eq!(call(&app, "sendStagedAlbum", request.clone()).await["ok"], false);
        assert!(f.calls().is_empty());
        let db = app.core.open_db().unwrap();
        let count = |table| db.conn().query_row(&format!("SELECT count(*) FROM {table}"), [], |row| row.get::<_, i64>(0)).unwrap();
        assert_eq!(count("managed_album_member"), 0);
        for key in ["photo", "video"] { assert_eq!(f.page(&app, Some(key)).await["items"][0]["state"], "ready"); }
        request["stageIds"] = json!([ids[1], ids[0]]);
        if !telegram {
            let mut denied = request.clone();
            denied["silent"] = json!(true);
            let result = call(&app, "sendStagedAlbum", denied).await;
            assert_eq!(result["error"]["code"], "unsupported", "{result}");
            assert!(f.calls().is_empty());
        }
        if silent { request["silent"] = json!(true); }
        if !unknown {
            let topic = f.thread.topic_id.clone();
            app.core.ingest().with_ingest(move |ingest| {
                let db = ingest.db().conn();
                let chat = ch_db::get_conversation(db, "fixture", "chat").unwrap().unwrap();
                ch_db::insert_message(db, &ch_db::MessageRow {
                    conversation_id: chat.id, topic_id: topic, message_id: "17".into(), direction: "in".into(),
                    text: Some("Original reply".into()), created_at: 20, sent_at: 20,
                    ..Default::default()
                }).unwrap();
            }).await.unwrap();
            let page = call(&app, "history", json!({
                "thread":{"accountId":f.thread.account_id,"chatId":f.thread.chat_id,"topicId":f.thread.topic_id},
                "window":{"kind":"latest"},"limit":20
            })).await;
            let source = page["value"]["items"].as_array().unwrap().iter()
                .find(|row| row["message"]["messageId"] == "17").unwrap();
            request["replyTo"] = json!({"messageId":"17","rowKey":source["message"]["rowKey"],
                "ownerContext":page["value"]["ownerContext"]});
            let mut denied = request.clone();
            denied["replyTo"]["rowKey"] = json!("9999");
            assert_eq!(call(&app, "sendStagedAlbum", denied).await["error"]["code"], "conflict");
            assert!(f.calls().is_empty());
        }
        if lose_reply { std::fs::write(f.root.path().join("lose-reply"), b"").unwrap(); }
        let first = call(&app, "sendStagedAlbum", request.clone()).await;
        if unknown {
            assert_eq!(first["error"]["outcomeUnknown"], true, "{first}");
        } else {
            let first_id = if telegram { "201" } else { "100" };
            assert_eq!(first["value"], json!({"status":"sent","messageId":first_id}), "{first}");
        }
        if telegram {
            let chat = ch_db::get_conversation(db.conn(), "fixture", "chat").unwrap().unwrap();
            let first = ch_db::get_message(db.conn(), chat.id, "201").unwrap();
            let next = ch_db::get_message(db.conn(), chat.id, "202").unwrap();
            if unknown {
                assert!(first.is_none() && next.is_none());
                let settled: Option<String> = db.conn().query_row(
                    "SELECT message_id FROM managed_album_attempt", [], |row| row.get(0)
                ).unwrap();
                assert!(settled.is_none());
            } else {
                let (first, next) = (first.unwrap(), next.unwrap());
                assert_eq!(first.topic_id.as_deref(), Some("topic"));
                assert_eq!(next.topic_id, first.topic_id);
                assert_eq!(first.grouped_id.as_deref(), Some("-23"));
                assert_eq!(next.grouped_id, first.grouped_id);
                assert_eq!(first.text.as_deref(), Some("Album caption"));
                assert_eq!(next.text.as_deref(), Some(""));
                assert_eq!(first.media_kind().as_deref(), Some("video"));
                assert_eq!(next.media_kind().as_deref(), Some("photo"));
            }
        }
        assert_eq!(count("managed_album_attempt"), 1);
        assert_eq!(count("managed_album_member"), 2);
        let stages = f.page(&app, None).await["items"].as_array().unwrap().clone();
        assert!(stages.iter().all(|stage| stage["state"] == if unknown { "albumUnknown" } else { "albumSent" }));
        assert_eq!(call(&app, "sendStagedAlbum", request).await["ok"], false);
        for id in &ids { assert_eq!(call(&app, "enqueueFile", f.enqueue(&app, id)).await["ok"], false); }
        let mut native = json!({"caption":"Album caption","files":[
            {"kind":"video","bytes":video.iter().map(|byte| format!("{byte:02x}")).collect::<String>()},
            {"kind":"photo","bytes":"ffd8ff616c62756d2066697874757265"},
        ]});
        if telegram {
            native["topicId"] = if cutoff { Value::Null } else { json!("topic") };
            native["files"][0]["filename"] = json!("report.txt");
            native["files"][1]["filename"] = json!("report.txt");
        }
        if silent { native["silent"] = json!(true); }
        if !unknown { native["replyTo"] = json!("17"); }
        assert_eq!(f.calls(), vec![native]);
        drop(db);
        app.shutdown().await;
        drop(app);
        let reopened = f.reopen().await;
        let stages = f.page(&reopened, None).await["items"].as_array().unwrap().clone();
        assert_eq!(stages.len(), 2);
        assert!(stages.iter().all(|stage| stage["state"] == if unknown { "albumUnknown" } else { "albumSent" }));
        let mut after_restart = f.scope(&reopened);
        after_restart["stageIds"] = json!([ids[1], ids[0]]);
        after_restart["caption"] = json!("Album caption");
        assert_eq!(call(&reopened, "sendStagedAlbum", after_restart).await["ok"], false);
        assert_eq!(f.calls().len(), 1);
        reopened.shutdown().await;
    }
}


#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn malformed_telegram_mp4_keeps_original_stages_ready_without_allocating_send_work() {
    let (f, app) = Fixture::new(json!({
        "send.file": {"mp4_video":true},
        "send.album": {"max":10,"layout":"grouped_messages"},
    })).await;
    let photo = stage_album_input(&f, &app, "photo", b"\xff\xd8\xffalbum fixture").await;
    let malformed = stage_album_input(&f, &app, "invalid-video", MP4_HEADER).await;
    let mut request = f.scope(&app);
    request["caption"] = json!("Album caption");
    request["stageIds"] = json!([photo, malformed]);
    let refusal = call(&app, "sendStagedAlbum", request.clone()).await;
    assert_eq!(refusal["error"]["code"], "invalid_request", "{refusal}");
    assert_ne!(refusal["error"]["outcomeUnknown"], true);
    assert!(f.calls().is_empty());
    let db = app.core.open_db().unwrap();
    let attempts: i64 = db.conn().query_row("SELECT count(*) FROM managed_album_attempt", [], |row| row.get(0)).unwrap();
    assert_eq!(attempts, 0);
    for key in ["photo", "invalid-video"] {
        assert_eq!(f.page(&app, Some(key)).await["items"][0]["state"], "ready");
    }

    let mut single = f.enqueue(&app, &malformed);
    single["asFile"] = json!(false);
    assert_eq!(call(&app, "enqueueFile", single).await["ok"], true);
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let item = f.page(&app, Some("invalid-video")).await["items"][0].clone();
            if item["state"] == "ready" && item["error"]["reason"] == "invalidVideo" {
                assert_eq!(item["outboxId"], Value::Null);
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }).await.unwrap();
    assert!(f.calls().is_empty());

    let replacement = stage_album_input(&f, &app, "valid-video", &telegram_mp4_fixture()).await;
    request["stageIds"] = json!([photo, replacement]);
    assert_eq!(call(&app, "sendStagedAlbum", request).await["ok"], true);
    assert_eq!(f.calls().len(), 1);
    app.shutdown().await;
}

fn drop_bounds() -> crate::NativeDropBounds {
    serde_json::from_value(json!({"left":20,"top":30,"right":200,"bottom":100})).unwrap()
}

async fn wait_for_connected_drop_host(app: &App) {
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
    .unwrap();
}

fn hold_native_drop_copy(
    app: &App,
    checkpoint_name: &'static str,
) -> (
    tokio::sync::oneshot::Receiver<()>,
    std::sync::mpsc::Sender<()>,
) {
    let (reached, checkpoint) = tokio::sync::oneshot::channel();
    let reached = Mutex::new(Some(reached));
    let (resume, waiter) = std::sync::mpsc::channel();
    let waiter = Mutex::new(waiter);
    *lock(&app.ingress.checkpoint) = Some(Arc::new(move |point| {
        if point == checkpoint_name
            && let Some(signal) = lock(&reached).take()
        {
            signal.send(()).unwrap();
            lock(&waiter).recv_timeout(Duration::from_secs(8)).unwrap();
        }
        Ok(())
    }));
    (checkpoint, resume)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn desktop_drop_is_one_use_bound_to_original_composer_and_requires_explicit_send() {
    let (f, mut app) = Fixture::new(caps()).await;
    wait_for_connected_drop_host(&app).await;
    let chooser = Arc::new(Held::default());
    app.set_open_file_dialog(chooser.clone());
    let path = f.source.path().join("report.txt");
    let session = app.ingress.session.clone();
    let document = app.native_file_drop_document().unwrap();
    let thread = json!(f.thread);
    let view = "1".repeat(32);
    let later = "2".repeat(32);

    let delayed = app.arm_native_file_drop(
        &document,
        thread.clone(),
        session.clone(),
        view.clone(),
        42,
        drop_bounds(),
    );
    app.reset_native_file_drop(true);
    assert!(!delayed.await);
    let next_document = app.native_file_drop_document().unwrap();
    assert_ne!(document, next_document);
    assert!(!app.disarm_native_file_drop(&document, &view, 43));
    let document = next_document;
    assert!(!app.disarm_native_file_drop(&document, &view, 2));
    assert!(
        !app.arm_native_file_drop(
            &document,
            thread.clone(),
            session.clone(),
            view.clone(),
            1,
            drop_bounds()
        )
        .await
    );
    assert!(
        app.arm_native_file_drop(
            &document,
            thread.clone(),
            session.clone(),
            view.clone(),
            3,
            drop_bounds()
        )
        .await
    );
    assert!(
        app.capture_native_file_drop(std::slice::from_ref(&path), 25.0, 40.0)
            .is_empty()
    );
    app.enter_native_file_drop();
    assert!(
        app.capture_native_file_drop(std::slice::from_ref(&path), 200.0, 40.0)
            .is_empty()
    );
    app.enter_native_file_drop();
    assert!(
        app.arm_native_file_drop(
            &document,
            thread.clone(),
            session.clone(),
            later.clone(),
            4,
            drop_bounds()
        )
        .await
    );
    assert!(
        app.capture_native_file_drop(std::slice::from_ref(&path), 25.0, 40.0)
            .is_empty()
    );
    app.enter_native_file_drop();
    assert!(
        app.capture_native_file_drop(&[PathBuf::from("https://invalid/path")], 25.0, 40.0)
            .is_empty()
    );
    app.enter_native_file_drop();
    let paths: [PathBuf; 11] = std::array::from_fn(|_| path.clone());
    assert!(app.capture_native_file_drop(&paths, 25.0, 40.0).is_empty());
    app.enter_native_file_drop();
    let notices = app.capture_native_file_drop(&paths[..10], 25.0, 40.0);
    assert_eq!(notices.len(), 10);
    let notice = serde_json::to_value(&notices[0]).unwrap();
    let id = notice["dropId"].as_str().unwrap();
    let batch = notice["batchId"].as_str().unwrap();
    assert!(valid_id(batch));
    let mut unique = BTreeSet::new();
    for (index, item) in notices.iter().enumerate() {
        let item = serde_json::to_value(item).unwrap();
        let member = item["dropId"].as_str().unwrap();
        assert!(valid_id(member) && unique.insert(member.to_owned()));
        assert_eq!(
            item,
            json!({"dropId":member,"viewId":later,"batchId":batch,"index":index,"total":10,"x":25.0,"y":40.0})
        );
    }

    let mut other = thread.clone();
    other["topicId"] = json!("other-topic");
    assert_eq!(
        app.stage_native_file_drop(
            &document,
            other,
            session.clone(),
            later.clone(),
            id.into(),
            "other".into()
        )
        .await["ok"],
        false
    );
    assert_eq!(
        app.stage_native_file_drop(
            &document,
            thread.clone(),
            session.clone(),
            view,
            id.into(),
            "old".into()
        )
        .await["ok"],
        false
    );
    assert_eq!(
        app.stage_native_file_drop(
            &document,
            thread.clone(),
            "0".repeat(32),
            later.clone(),
            id.into(),
            "wrong-session".into()
        )
        .await["ok"],
        false
    );
    let sibling = serde_json::to_value(&notices[1]).unwrap();
    let sibling = sibling["dropId"].as_str().unwrap();
    let last = serde_json::to_value(notices.last().unwrap()).unwrap();
    let last = last["dropId"].as_str().unwrap();
    let select = |id: &str, key: &str| {
        app.stage_native_file_drop(
            &document,
            thread.clone(),
            session.clone(),
            later.clone(),
            id.into(),
            key.into(),
        )
    };
    assert_eq!(select(sibling, "wrong-order").await["ok"], false);
    let (checkpoint, resume) = hold_native_drop_copy(&app, "native-copy-scan-held");
    let admitted = select(id, "dropped").await;
    assert_eq!(admitted["ok"], true);
    let stage = admitted["value"]["stageId"].as_str().unwrap();
    tokio::time::timeout(Duration::from_secs(8), checkpoint)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(app.ingress.scan.available_permits(), 0);
    assert!(
        app.core
            .host()
            .config()
            .upload_dir("fixture")
            .join(stage)
            .join("manifest.json")
            .is_file()
    );
    assert_eq!(
        f.page(&app, Some("dropped")).await["items"][0]["state"],
        "copying"
    );
    assert_eq!(select(id, "replay").await["ok"], false);
    app.enter_native_file_drop();
    assert!(
        app.capture_native_file_drop(&paths[..1], 25.0, 40.0)
            .is_empty()
    );
    let moved =
        serde_json::from_value(json!({"left":30,"top":30,"right":200,"bottom":100})).unwrap();
    assert!(
        app.arm_native_file_drop(
            &document,
            thread.clone(),
            session.clone(),
            later.clone(),
            5,
            moved
        )
        .await
    );
    resume.send(()).unwrap();

    let ready = f.state(&app, "dropped", "ready").await;
    assert_eq!(ready["stageId"], stage);
    assert_eq!(ready["thread"], json!(f.thread));
    assert_eq!(ready["name"], "report.txt");
    assert_eq!(
        std::fs::read(
            app.core
                .host()
                .config()
                .upload_dir("fixture")
                .join(stage)
                .join("bytes")
        )
        .unwrap(),
        b"reviewed bytes"
    );
    assert_eq!(select(sibling, "next").await["ok"], true);
    assert_eq!(f.state(&app, "next", "ready").await["name"], "report.txt");
    assert!(!app.discard_native_file_drop_batch(&document, &later, &"0".repeat(32)));
    assert!(app.discard_native_file_drop_batch(&document, &later, batch));
    assert_eq!(select(last, "discarded").await["ok"], false);
    assert!(lock(&chooser.0).is_none());
    assert!(app.outbox.list("fixture").unwrap().is_empty());
    assert!(f.calls().is_empty());
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn leaving_composer_vetoes_pending_native_copy_and_revokes_unused_drop() {
    let (f, app) = Fixture::new(caps()).await;
    wait_for_connected_drop_host(&app).await;
    let view = "3".repeat(32);
    let thread = json!(f.thread);
    let session = app.ingress.session.clone();
    let document = app.native_file_drop_document().unwrap();
    assert!(
        app.arm_native_file_drop(
            &document,
            thread.clone(),
            session.clone(),
            view.clone(),
            1,
            drop_bounds()
        )
        .await
    );
    let (checkpoint, resume) = hold_native_drop_copy(&app, "copy-publication");

    let source = f.source.path().join("report.txt");
    app.enter_native_file_drop();
    let notices = app.capture_native_file_drop(&[source.clone(), source], 25.0, 40.0);
    let ids = notices
        .iter()
        .map(|notice| {
            serde_json::to_value(notice).unwrap()["dropId"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect::<Vec<_>>();
    assert_eq!(ids.len(), 2);
    let selection = app
        .stage_native_file_drop(
            &document,
            thread.clone(),
            session.clone(),
            view.clone(),
            ids[0].clone(),
            "blocked-copy".into(),
        )
        .await;
    assert_eq!(selection["ok"], true);
    tokio::time::timeout(Duration::from_secs(8), checkpoint)
        .await
        .unwrap()
        .unwrap();
    assert!(app.disarm_native_file_drop(&document, &view, 2));
    assert_eq!(app.ingress.scan.available_permits(), 0, "disarm cannot release the actual copy");
    resume.send(()).unwrap();
    let cancelled = f.state(&app, "blocked-copy", "cancelled").await;
    assert_eq!(cancelled["error"]["reason"], "interrupted", "{cancelled}");
    let stage = cancelled["stageId"].as_str().unwrap().to_owned();
    assert!(
        !app.core
            .host()
            .config()
            .upload_dir("fixture")
            .join(&stage)
            .exists()
    );
    let recorded = app.read(move |db| {
        let exists = db.conn().query_row(
            "SELECT EXISTS(SELECT 1 FROM managed_stage_publication WHERE stage_id=?1)",
            [stage], |row| row.get::<_, bool>(0),
        ).map_err(ch_db::Error::from)?;
        Ok(exists)
    }).await.unwrap();
    assert!(!recorded, "a disarmed copy cannot leave a protected birth");
    assert!(!lock(&app.ingress.ledger).unsettled_charge);
    assert!(
        app.arm_native_file_drop(
            &document,
            thread.clone(),
            session.clone(),
            view.clone(),
            3,
            drop_bounds()
        )
        .await
    );
    assert_eq!(
        app.stage_native_file_drop(
            &document,
            thread,
            session,
            view,
            ids[1].clone(),
            "old-drop".into()
        )
        .await["ok"],
        false
    );
    assert!(app.outbox.list("fixture").unwrap().is_empty());
    assert!(f.calls().is_empty());
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn native_drop_refuses_the_replaced_chat_cleared_interval_or_replaced_topic() {
    enum Change {
        Chat,
        Clear,
        Topic,
    }
    for change in [Change::Chat, Change::Clear, Change::Topic] {
        let (mut f, app) = Fixture::new(caps()).await;
        wait_for_connected_drop_host(&app).await;
        if !matches!(change, Change::Topic) {
            f.thread.topic_id = None;
            app.read(|db| {
                db.conn()
                    .execute("DELETE FROM topic", [])
                    .map_err(ch_db::Error::from)?;
                Ok(())
            })
            .await
            .unwrap();
        }
        let document = app.native_file_drop_document().unwrap();
        let session = app.ingress.session.clone();
        let thread = json!(f.thread);
        let view = "4".repeat(32);
        assert!(
            app.arm_native_file_drop(
                &document,
                thread.clone(),
                session.clone(),
                view.clone(),
                1,
                drop_bounds()
            )
            .await
        );
        app.enter_native_file_drop();
        let notices =
            app.capture_native_file_drop(&[f.source.path().join("report.txt")], 25.0, 40.0);
        let notice = serde_json::to_value(&notices[0]).unwrap();
        let id = notice["dropId"].as_str().unwrap();
        let stage = || {
            app.stage_native_file_drop(
                &document,
                thread.clone(),
                session.clone(),
                view.clone(),
                id.into(),
                "native-generation".into(),
            )
        };
        let hold = if matches!(change, Change::Chat) {
            None
        } else {
            let (checkpoint, resume) = hold_native_drop_copy(&app, "copy-publication");
            assert_eq!(stage().await["ok"], true);
            tokio::time::timeout(Duration::from_secs(8), checkpoint)
                .await
                .unwrap()
                .unwrap();
            Some(resume)
        };
        app.read(move |db| {
            let conn = db.conn();
            let tx = conn.unchecked_transaction().map_err(ch_db::Error::from)?;
            let chat = ch_db::get_conversation(&tx, "fixture", "chat")?.unwrap();
            let original = ch_db::history_generation(&tx, chat.id)?;
            match change {
                Change::Chat => {
                    ch_db::delete_conversation(&tx, chat.id)?;
                    let replacement = ch_db::insert_conversation(&tx, &chat)?;
                    assert_ne!(ch_db::history_generation(&tx, replacement)?, original);
                }
                Change::Clear => {
                    ch_db::clear_history_in_transaction(&tx, &original, 201)?;
                    assert_ne!(ch_db::history_generation(&tx, chat.id)?, original);
                }
                Change::Topic => {
                    let mut topic = ch_db::get_topic(&tx, chat.id, "topic")?.unwrap();
                    tx.execute("DELETE FROM topic WHERE id=?1", [topic.id])
                        .map_err(ch_db::Error::from)?;
                    topic.created_at += 1;
                    ch_db::insert_topic(&tx, &topic)?;
                    assert_eq!(ch_db::history_generation(&tx, chat.id)?, original);
                }
            }
            tx.commit().map_err(ch_db::Error::from)?;
            Ok(())
        })
        .await
        .unwrap();
        if let Some(resume) = hold {
            resume.send(()).unwrap();
            let failed = f.state(&app, "native-generation", "failed").await;
            assert_eq!(failed["error"]["reason"], "targetChanged");
            let stage = failed["stageId"].as_str().unwrap();
            assert!(
                !app.core
                    .host()
                    .config()
                    .upload_dir("fixture")
                    .join(stage)
                    .exists()
            );
        } else {
            assert_eq!(stage().await["ok"], false);
            assert_eq!(
                f.page(&app, Some("native-generation")).await["items"],
                json!([])
            );
        }
        assert!(app.outbox.list("fixture").unwrap().is_empty());
        assert!(f.calls().is_empty());
        app.shutdown().await;
    }
}

#[path = "import_tests.rs"]
mod byte_import;
