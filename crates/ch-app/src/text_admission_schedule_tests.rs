use super::*;
use ch_core::{
    ingest::Change,
    outbox::{OutboxChange, OutboxItem, OutboxState},
    runtime::CoreChange,
};

fn future_ms() -> i64 {
    ch_db::now_millis() / 1000 * 1000 + 300_000
}

fn schedule(thread: &Thread, ms: i64) -> Value {
    json!({"method":"enqueueText","params":{"thread":thread,"text":"exact original","scheduleAt":ms.to_string()}})
}

async fn start_connected(app: &App, account: &str) {
    let mut changes = app.core.subscribe();
    app.core.accounts().start(account).await.unwrap();
    // The host updates its connected token before delivering status to ingest.
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            if let CoreChange::Ingested { plugin_id, applied } =
                changes.recv().await.expect("fixture startup change")
                && plugin_id == "text_fixture"
                && applied.account_id == account
                && applied.changes.iter().any(|change| {
                    matches!(change, Change::AccountStatus { state, .. } if state == "connected")
                })
            {
                break;
            }
        }
    })
    .await
    .expect("original fixture's committed connected status");
    assert!(
        app.core
            .host()
            .connected_account_token("text_fixture", account)
            .is_some(),
        "original fixture's connected scheduling interval"
    );
}

async fn receipt(app: &App, thread: &Thread, id: &str, state: &str) -> Value {
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            let rows = app
                .request(json!({"method":"listOutbox","params":{"thread":thread}}))
                .await;
            if let Some(row) = rows["value"]
                .as_array()
                .and_then(|rows| rows.iter().find(|row| row["id"] == id))
                && row["state"] == state
            {
                return row.clone();
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("original scheduling receipt")
}

async fn settled(changes: &mut broadcast::Receiver<OutboxChange>, id: &str) -> OutboxItem {
    // listOutbox takes the same ingest lock that the actual first write must
    // acquire without blocking. Wait for settlement before reading the receipt.
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            if let OutboxChange::Item(item) = changes.recv().await.expect("fixture outbox change")
                && item.client_id == id
                && item.state.is_final()
            {
                return item;
            }
        }
    })
    .await
    .expect("original scheduling settlement")
}

fn calls(root: &Path) -> Vec<Value> {
    std::fs::read_to_string(root.join("trace"))
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scheduled_reply_uses_exact_original_writer_and_cannot_overwrite_history_id() {
    let (root, app, thread) = fixture_mode("text-schedule-good").await;
    start_connected(&app, &thread.account_id).await;
    let mut request = reply_request(&app, &thread).await;
    let date = future_ms();
    request["params"]["scheduleAt"] = json!(date.to_string());
    request["params"]["entities"] = json!([{"type":"bold","offset":1,"length":7}]);
    app.read(|db| {
        let c = ch_db::get_conversation(db.conn(), "owner", "chat")?.unwrap();
        ch_db::insert_message(
            db.conn(),
            &ch_db::MessageRow {
                conversation_id: c.id,
                message_id: "42".into(),
                direction: "in".into(),
                sent_at: 2,
                created_at: 2,
                text: Some("existing message".into()),
                ..Default::default()
            },
        )?;
        Ok(())
    })
    .await
    .unwrap();
    let mut changes = app.outbox.subscribe();
    let result = app.request(request).await;
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(result["value"]["scheduleAt"], date.to_string());
    assert_eq!(result["value"]["state"], "queued");
    assert!(
        result["value"]["echoRowKey"].is_null()
            && result["value"].get("scheduledMessageId").is_none()
    );
    let id = result["value"]["id"].as_str().unwrap();
    let item = settled(&mut changes, id).await;
    assert_eq!(item.state, OutboxState::Sent, "{item:?}");
    let sent = receipt(&app, &thread, id, "sent").await;
    assert_eq!(sent["scheduledMessageId"], "42");
    assert_eq!(sent["scheduleAt"], date.to_string());
    assert!(sent["echoRowKey"].is_null());
    let wire = calls(&root);
    assert_eq!(wire.len(), 1);
    let at = Timestamp::from_unix_millis(date).unwrap().to_string();
    assert_eq!(
        wire[0],
        json!({"method":"messages.send","params":{
            "account_id":"owner","chat_id":"chat","topic_id":"topic","text":" literal reply 😀 ",
            "schedule_at":at,"reply_to":{"message_id":"parent"},"client_id":id,
            "entities":[{"type":"bold","offset":1,"length":7}]
        }})
    );
    assert_eq!(counts(&app).await, (1, 2));
    app.read(|db| {
        let c = ch_db::get_conversation(db.conn(), "owner", "chat")?.unwrap();
        let original = ch_db::get_message(db.conn(), c.id, "42")?.unwrap();
        assert_eq!(original.text.as_deref(), Some("existing message"));
        assert!(!original.is_scheduled);
        assert!(ch_db::list_scheduled(db.conn(), c.id)?.is_empty());
        Ok(())
    })
    .await
    .unwrap();
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn invalid_schedules_and_nonliteral_capability_never_journal() {
    let (root, app, thread) = fixture_mode("text-schedule-params").await;
    start_connected(&app, &thread.account_id).await;
    for value in [
        Value::Null,
        json!(future_ms()),
        json!(format!("0{}", future_ms())),
        json!((future_ms() + 1).to_string()),
        json!((future_ms() - 300_000).to_string()),
        json!("2147483646000"),
        json!("2147483648000"),
    ] {
        let mut bad = schedule(&thread, future_ms());
        bad["params"]["scheduleAt"] = value;
        let reply = app.request_raw(bad.to_string()).await;
        assert_eq!(reply["error"]["code"], "invalid_request", "{reply}");
    }
    let mut bad = schedule(&thread, future_ms());
    bad["params"]["silent"] = json!(true);
    assert_eq!(app.request(bad).await["error"]["code"], "invalid_request");
    let refused = app.request(schedule(&thread, future_ms())).await;
    assert_eq!(refused["error"]["code"], "unsupported", "{refused}");
    assert_eq!(counts(&app).await, (0, 0));
    assert!(calls(&root).is_empty());
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn malformed_or_lost_actual_scheduling_reply_never_becomes_history_or_retries() {
    for mode in [
        "text-schedule-immediate",
        "text-schedule-wrong-date",
        "text-schedule-wrong-topic",
        "text-schedule-photo",
        "text-schedule-forward",
        "text-schedule-lost",
    ] {
        let (root, app, thread) = fixture_mode(mode).await;
        start_connected(&app, &thread.account_id).await;
        let mut changes = app.outbox.subscribe();
        let accepted = app.request(schedule(&thread, future_ms())).await;
        assert_eq!(accepted["ok"], true, "{mode}: {accepted}");
        let id = accepted["value"]["id"].as_str().unwrap();
        let item = settled(&mut changes, id).await;
        assert_eq!(calls(&root).len(), 1, "{mode}: {item:?}");
        assert_eq!(item.state, OutboxState::Failed, "{mode}: {item:?}");
        let failed = receipt(&app, &thread, id, "failed").await;
        assert_eq!(failed["outcomeUnknown"], true, "{mode}: {failed}");
        assert!(
            failed.get("scheduledMessageId").is_none(),
            "{mode}: {failed}"
        );
        let retry = app
            .request(json!({"method":"retryOutbox","params":{"thread":thread,"id":id}}))
            .await;
        assert_eq!(retry["ok"], false, "{mode}: {retry}");
        assert_eq!(counts(&app).await, (1, 0));
        assert_eq!(calls(&root).len(), 1);
        app.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_new_connected_transport_cannot_adopt_original_scheduling_admission() {
    let (root, app, thread) = fixture_mode("text-schedule-good").await;
    start_connected(&app, &thread.account_id).await;
    let host = app.core.host();
    let old = host
        .connected_account_token("text_fixture", &thread.account_id)
        .unwrap();
    let gate = checkpoint(&app, "before-writer");
    let app_for_request = app.clone();
    let pending = tokio::spawn(async move {
        app_for_request
            .request(schedule(&thread, future_ms()))
            .await
    });
    gate.reached(1).await;
    let restarted = tokio::time::timeout(Duration::from_secs(8), async {
        host.restart_plugin("text_fixture").await.unwrap();
        old.cancelled().await;
    })
    .await;
    gate.release();
    restarted.expect("replacement ended the original connected interval");
    let rejected = pending.await.unwrap();
    assert!(old.is_cancelled());
    assert_eq!(rejected["error"]["code"], "conflict", "{rejected}");
    assert_eq!(counts(&app).await, (0, 0));
    assert!(calls(&root).is_empty());
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn durable_rows_after_restart_do_not_reacquire_original_scheduling_authority() {
    let (root, app, thread) = fixture_mode("text-schedule-good").await;
    let scope = thread.clone();
    app.read(move |db| {
        let date = Timestamp::from_unix_millis(future_ms()).unwrap().to_string();
        for (client_id, state) in [("queued-original", "queued"), ("exposed-original", "sending")] {
            let id = ch_db::insert_outbox(db.conn(), &ch_db::OutboxRow {
                account_id: scope.account_id.clone(), chat_id: scope.chat_id.clone(),
                topic_id: scope.topic_id.clone(), client_id: client_id.into(),
                kind: "send_text".into(), method: "messages.send".into(),
                params: json!({"account_id":scope.account_id,"chat_id":scope.chat_id,"topic_id":scope.topic_id,
                    "client_id":client_id,"text":"exact original","schedule_at":date}),
                created_at: ch_db::now_millis(), ..Default::default()
            })?;
            db.conn().execute("UPDATE outbox SET state=?2 WHERE id=?1", (id, state))
                .map_err(ch_db::Error::from)?;
        }
        Ok(())
    }).await.unwrap();
    start_connected(&app, &thread.account_id).await;
    let unexposed = receipt(&app, &thread, "queued-original", "failed").await;
    let exposed = receipt(&app, &thread, "exposed-original", "failed").await;
    assert_ne!(unexposed["outcomeUnknown"], true);
    assert_eq!(exposed["outcomeUnknown"], true);
    assert_eq!(counts(&app).await, (2, 0));
    assert!(calls(&root).is_empty());
    app.shutdown().await;
}

#[test]
fn raw_socket_cannot_collapse_an_explicit_scheduled_option_into_immediate_send() {
    use crate::wire::valid_scheduled_text_transport_frame;
    let thread = json!({"accountId":"owner","chatId":"chat","topicId":null});
    let valid = json!({"id":"send","request":{"method":"enqueueText","params":{"thread":thread,"text":"send","scheduleAt":future_ms().to_string()}}});
    assert!(valid_scheduled_text_transport_frame(&valid.to_string()));
    let duplicate = format!(
        r#"{{"id":"send","request":{{"method":"enqueueText","params":{{"thread":{thread},"text":"send","scheduleAt":"{}","schedule\u0041t":null}}}}}}"#,
        future_ms()
    );
    assert!(!valid_scheduled_text_transport_frame(&duplicate));
    let mixed = format!(
        r#"{{"id":"send","request":{},"requ\u0065st":{{"method":"enqueueText","params":{{"thread":{thread},"text":"send"}}}}}}"#,
        valid["request"]
    );
    assert!(!valid_scheduled_text_transport_frame(&mixed));
}
