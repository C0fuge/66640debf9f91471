//! Synthetic original writer/fence regressions. These never start a plugin.
use super::*;
use crate::{
    host::MemorySecretStore,
    ingest::{IngestOptions, LocalEcho},
    runtime::{CoreConfig, NewAccount},
};
use ch_protocol::{Event, dto::Message};
use serde_json::json;

async fn fixture() -> (Core, tempfile::TempDir) {
    let temp = tempfile::tempdir().unwrap();
    let plugin = temp.path().join("plugins/synthetic");
    std::fs::create_dir_all(&plugin).unwrap();
    std::fs::write(plugin.join("plugin.json"),json!({"id":"synthetic","name":"Synthetic clear","version":"0.0.1","api_version":"1.11.0","entry":["python3","-B","-c","pass"],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
    let mut config = CoreConfig::new(temp.path(), Arc::new(MemorySecretStore::new()));
    config.autostart = false;
    let core = Core::open(config).await.unwrap();
    core.accounts()
        .add(NewAccount::new("synthetic").id("acc").no_start())
        .await
        .unwrap();
    #[cfg(target_os = "linux")]
    core.drain_initial_references_for_test().await;
    core.ingest()
        .with_ingest(|ingest| {
            ch_db::set_account_me(ingest.db().conn(), "acc", "100").unwrap();
            ch_db::insert_conversation(
                ingest.db().conn(),
                &ch_db::ConversationRow {
                    account_id: "acc".into(),
                    chat_id: "42".into(),
                    kind: "dm".into(),
                    created_at: 1,
                    updated_at: 1,
                    ..Default::default()
                },
            )
            .unwrap();
        })
        .await
        .unwrap();
    (core, temp)
}
fn incoming(id: &str, text: &str) -> Message {
    serde_json::from_value(json!({"id":id,"chat_id":"42","direction":"in","sent_at":"2026-01-01T00:00:00.000Z","text":text})).unwrap()
}
fn upsert(ingest: &Ingest, messages: Vec<Message>) -> Applied {
    let event = Event::from_params(
        "messages.upsert",
        json!({"account_id":"acc","messages":messages}),
    )
    .unwrap()
    .unwrap();
    ingest.apply("synthetic", event).unwrap()
}
async fn observation(core: &Core) -> ClearHistoryConversation {
    let owner = core
        .accounts()
        .storage_observation_for("acc")
        .await
        .unwrap();
    core.capture_clear_history_conversation(&owner, "42")
        .await
        .unwrap()
}

#[tokio::test]
async fn real_producer_fence_refuses_new_echo_and_allows_it_only_after_actual_clear_guard_drop() {
    let (core, _temp) = fixture().await;
    let observed = observation(&core).await;
    let guard = core.admit_clear_history(&observed).await.unwrap();
    assert!(guard.publication_check());
    let outbox = crate::outbox::Outbox::for_core(&core, crate::outbox::OutboxPolicy::default());
    assert!(
        outbox
            .enqueue(
                "acc",
                crate::outbox::OutboxRequest::SendText(ch_protocol::methods::MessagesSendParams {
                    chat_id: "42".into(),
                    text: "blocked".into(),
                    ..Default::default()
                }),
                None
            )
            .is_err()
    );
    let fence = core
        .ingest()
        .with_ingest(|i| i.ordinary_send_fence())
        .await
        .unwrap();
    assert!(fence.send("acc", "42").is_err());
    assert!(fence.send("other", "42").is_ok());
    assert!(fence.send("acc", "other").is_ok());
    assert!(
        core.ingest()
            .with_ingest(|i| i.apply_local_echo(
                "acc",
                &LocalEcho {
                    chat_id: "42".into(),
                    client_id: "queued".into(),
                    text: Some("retained".into()),
                    ..Default::default()
                }
            ))
            .await
            .unwrap()
            .is_err()
    );
    // The original actual owner retains the same guard after its waiter drops.
    let actual = Arc::new(guard);
    let holder = actual.clone();
    drop(actual);
    assert!(fence.send("acc", "42").is_err());
    drop(holder);
    assert!(fence.send("acc", "42").is_ok());
}

#[tokio::test]
async fn earlier_actual_send_must_settle_before_clear_admission_no_cancellation_or_echo_removal() {
    let (core, _temp) = fixture().await;
    let observed = observation(&core).await;
    let send = core
        .ingest()
        .with_ingest(|i| i.ordinary_send_fence().send("acc", "42").unwrap())
        .await
        .unwrap();
    assert!(core.admit_clear_history(&observed).await.is_err());
    assert!(!core.clear_history_is_ready(&observed).await.unwrap());
    let owner = core
        .accounts()
        .storage_observation_for("acc")
        .await
        .unwrap();
    assert!(
        core.capture_clear_history_conversation(&owner, "42")
            .await
            .is_err()
    );
    drop(send);
    assert!(core.clear_history_is_ready(&observed).await.unwrap());
    assert!(core.admit_clear_history(&observed).await.is_ok());
    core.ingest()
        .with_ingest(|i| {
            i.apply_local_echo(
                "acc",
                &LocalEcho {
                    chat_id: "42".into(),
                    client_id: "pending".into(),
                    text: Some("retained".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        })
        .await
        .unwrap();
    assert!(core.admit_clear_history(&observed).await.is_err());
    assert!(
        core.ingest()
            .with_ingest(|i| ch_db::get_message(
                i.db().conn(),
                ch_db::conversation_rowid(i.db().conn(), "acc", "42")
                    .unwrap()
                    .unwrap(),
                "local:pending"
            )
            .unwrap()
            .is_some())
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn original_publication_vetoes_busy_writer_and_equal_conversation_replacement() {
    let (core, _temp) = fixture().await;
    let observed = observation(&core).await;
    let guard = Arc::new(core.admit_clear_history(&observed).await.unwrap());
    let shared = core.ingest().shared_ingest();
    let held = shared.lock().unwrap();
    assert!(!guard.publication_check());
    drop(held);
    assert!(guard.publication_check());
    core.ingest()
        .with_ingest(|i| {
            let row = ch_db::get_conversation(i.db().conn(), "acc", "42")
                .unwrap()
                .unwrap();
            ch_db::delete_conversation(i.db().conn(), row.id).unwrap();
            assert_eq!(
                ch_db::insert_conversation(i.db().conn(), &row).unwrap(),
                row.id
            );
        })
        .await
        .unwrap();
    assert!(!guard.publication_check());
    assert!(core.admit_clear_history(&observed).await.is_err());
}

#[tokio::test]
async fn restart_live_edit_history_and_retained_sent_observations_cannot_resurrect_covered_ids() {
    let (core, temp) = fixture().await;
    core.ingest()
        .with_ingest(|i| {
            upsert(i, vec![incoming("1", "old"), incoming("2", "survivor")]);
            let c = ch_db::conversation_rowid(i.db().conn(), "acc", "42")
                .unwrap()
                .unwrap();
            let epoch = ch_db::history_generation(i.db().conn(), c).unwrap();
            let tx = i.db().transaction().unwrap();
            ch_db::clear_history_in_transaction(&tx, &epoch, 1).unwrap();
            tx.commit().unwrap();
        })
        .await
        .unwrap();
    // A genuinely new reader/writer opened on the same synthetic durable file.
    let restarted = Ingest::new(core.open_db().unwrap(), IngestOptions::default());
    let result = upsert(
        &restarted,
        vec![incoming("1", "stale live"), incoming("3", "fresh")],
    );
    assert!(!result.changes.iter().any(
        |c| matches!(c,Change::MessagesUpserted {created,..} if created.iter().any(|id|id=="1"))
    ));
    let edit = Event::from_params(
        "message.edited",
        json!({"account_id":"acc","message":incoming("1","stale edit")}),
    )
    .unwrap()
    .unwrap();
    restarted.apply("synthetic", edit).unwrap();
    restarted
        .apply_sent(
            "synthetic",
            "acc",
            None,
            &[
                incoming("1", "late receipt"),
                incoming("4", "fresh receipt"),
            ],
        )
        .unwrap();
    assert!(
        restarted
            .apply_history_page(
                "synthetic",
                "acc",
                "42",
                None,
                &[incoming("1", "stale page")],
                Some(Some("old-cursor"))
            )
            .is_err()
    );
    let c = ch_db::conversation_rowid(restarted.db().conn(), "acc", "42")
        .unwrap()
        .unwrap();
    assert!(
        ch_db::get_message(restarted.db().conn(), c, "1")
            .unwrap()
            .is_none()
    );
    for id in ["2", "3", "4"] {
        assert!(
            ch_db::get_message(restarted.db().conn(), c, id)
                .unwrap()
                .is_some()
        );
    }
    assert!(
        ch_db::get_history_state(restarted.db().conn(), c, "")
            .unwrap()
            .is_none()
    );
    let state = ch_db::history_generation(restarted.db().conn(), c).unwrap();
    assert_eq!(state.watermark, 1);
    let mut scheduled = incoming("1", "scheduled");
    scheduled.is_scheduled = Some(true);
    upsert(&restarted, vec![scheduled]);
    let mut partial = incoming("1", "scheduled updated");
    partial.is_scheduled = None;
    upsert(&restarted, vec![partial]);
    assert_eq!(
        ch_db::get_message(restarted.db().conn(), c, "1")
            .unwrap()
            .unwrap()
            .text
            .as_deref(),
        Some("scheduled updated")
    );
    // The temp owner lives until every restarted handle is dropped.
    drop(restarted);
    drop(core);
    drop(temp);
}

#[tokio::test]
async fn original_review_rechecks_unknown_outbox_record_after_actual_sender_settles() {
    let (core, _temp) = fixture().await;
    let observed = observation(&core).await;
    assert!(observed.review_check());
    let send = core
        .ingest()
        .with_ingest(|i| i.ordinary_send_fence().send("acc", "42").unwrap())
        .await
        .unwrap();
    assert!(!observed.review_check());
    core.ingest()
        .with_ingest(|i| {
            ch_db::insert_outbox(
                i.db().conn(),
                &ch_db::OutboxRow {
                    account_id: "acc".into(),
                    chat_id: "42".into(),
                    client_id: "unknown-during-read".into(),
                    kind: "send_text".into(),
                    method: "messages.send".into(),
                    state: "failed".into(),
                    params: json!({}),
                    last_error: Some(json!({"data":{"reason":"outcome_unknown"}})),
                    ..Default::default()
                },
            )
            .unwrap();
        })
        .await
        .unwrap();
    drop(send);
    assert!(observed.send_work_is_idle());
    assert!(!observed.review_check());
    assert!(!core.clear_history_is_ready(&observed).await.unwrap());
    assert!(core.admit_clear_history(&observed).await.is_err());
}
