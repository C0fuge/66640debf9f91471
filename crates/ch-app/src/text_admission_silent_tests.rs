use super::*;

fn silent_request(thread: &Thread) -> Value {
    json!({"method":"enqueueText","params":{"thread":thread,"text":" original 😀 ","silent":true}})
}

fn wire_calls(root: &Path) -> Vec<Value> {
    std::fs::read_to_string(root.join("trace"))
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

async fn wait_for(mut condition: impl FnMut() -> bool) {
    tokio::time::timeout(Duration::from_secs(8), async {
        while !condition() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("isolated silent-text checkpoint");
}

async fn row_with_state(app: &App, client: String, state: &'static str) -> ch_db::OutboxRow {
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            let client = client.clone();
            let row = app
                .read(move |db| Ok(ch_db::get_outbox_by_client_id(db.conn(), &client)?))
                .await
                .unwrap()
                .expect("admitted text intent");
            if row.state == state {
                break row;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("original outbox state")
}

#[tokio::test]
async fn normal_silent_and_silent_reply_use_exact_original_host_writer_and_echo() {
    let (root, app, thread) = fixture_mode("text-silent-good").await;
    assert_eq!(
        app.request(json!({"method":"inventory","params":{}})).await["value"]["composerAccess"]["silentText"],
        true
    );
    app.core.accounts().start(&thread.account_id).await.unwrap();
    let mut reply = reply_request(&app, &thread).await;
    reply["params"]["silent"] = json!(true);
    for (response, silent, reply_to, remote) in [
        (send(&app, &thread).await, false, false, "71"),
        (
            app.request(silent_request(&thread)).await,
            true,
            false,
            "72",
        ),
        (app.request(reply).await, true, true, "73"),
    ] {
        assert_eq!(response["ok"], true, "{response}");
        let receipt = &response["value"];
        assert_eq!(receipt["kind"], "sendText");
        assert_eq!(receipt["state"], "queued");
        let client = receipt["id"].as_str().unwrap().to_owned();
        let echo_row = receipt["echoRowKey"]
            .as_str()
            .unwrap()
            .parse::<i64>()
            .unwrap();
        let row = row_with_state(&app, client.clone(), "sent").await;
        assert_eq!(row.echo_message_id, Some(echo_row));
        assert_eq!(row.params["client_id"], client);
        assert_eq!(
            row.params.get("silent"),
            silent.then_some(&Value::Bool(true))
        );
        assert_eq!(row.params.get("reply_to").is_some(), reply_to);
        let wire = wire_calls(&root);
        let frame = wire
            .iter()
            .find(|call| call["params"]["client_id"] == client)
            .unwrap();
        assert_eq!(frame["method"], "messages.send");
        assert_eq!(frame["params"], row.params);
        app.read(move |db| {
            let echo = ch_db::get_message_by_id(db.conn(), echo_row)?.unwrap();
            assert_eq!(echo.message_id, remote);
            assert_eq!(echo.delivery.as_deref(), Some("sent"));
            assert_eq!(
                echo.reply_to
                    .as_ref()
                    .map(|reply| reply.message_id.as_str()),
                reply_to.then_some("parent")
            );
            Ok(())
        })
        .await
        .unwrap();
    }
    assert_eq!(wire_calls(&root).len(), 3);
    app.shutdown().await;
}

#[tokio::test]
async fn explicit_nontrue_unsupported_and_unnegotiated_silent_never_journal() {
    let (root, app, thread) = fixture_mode("text-silent-unsupported").await;
    assert_eq!(
        app.request(silent_request(&thread)).await["error"]["code"],
        "unavailable"
    );
    app.core.accounts().start(&thread.account_id).await.unwrap();
    for invalid in [
        json!(false),
        json!(null),
        json!("true"),
        json!(1),
        json!({}),
    ] {
        let mut request = silent_request(&thread);
        request["params"]["silent"] = invalid;
        let reply = app.request_raw(request.to_string()).await;
        assert_eq!(reply["error"]["code"], "invalid_request", "{reply}");
    }
    assert_eq!(
        app.request(silent_request(&thread)).await["error"]["code"],
        "unsupported"
    );
    assert_eq!(counts(&app).await, (0, 0));
    assert!(wire_calls(&root).is_empty());
    assert_eq!(send(&app, &thread).await["ok"], true);
    wait_for(|| wire_calls(&root).len() == 1).await;
    assert!(wire_calls(&root)[0]["params"].get("silent").is_none());
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn replaced_equal_negotiation_does_not_authorize_held_original_admission() {
    let (root, app, thread) = fixture_mode("text-silent-offline").await;
    let host = app.core.host();
    host.enable_plugin("text_fixture").await.unwrap();
    let orig = host
        .plugin_state("text_fixture")
        .unwrap()
        .capabilities()
        .unwrap()
        .clone();
    let gate = checkpoint(&app, "before-writer");
    let source = app.clone();
    let request = tokio::spawn(async move { source.request(silent_request(&thread)).await });
    gate.reached(1).await;
    host.restart_plugin("text_fixture").await.unwrap();
    wait_for(|| {
        host.plugin_state("text_fixture")
            .and_then(|state| state.capabilities().cloned())
            .is_some_and(|caps| !Arc::ptr_eq(&orig, &caps) && caps == orig)
    })
    .await;
    gate.release();
    let reply = request.await.unwrap();
    assert_eq!(reply["error"]["code"], "conflict", "{reply}");
    assert_eq!(counts(&app).await, (0, 0));
    assert!(wire_calls(&root).is_empty());
    app.shutdown().await;
}

#[tokio::test]
async fn queued_silent_text_refuses_replacement_absent_or_parameterized_capability() {
    for replacement in ["absent", "params"] {
        let (root, app, thread) = fixture_mode("text-silent-offline").await;
        app.core.accounts().start(&thread.account_id).await.unwrap();
        let reply = app.request(silent_request(&thread)).await;
        assert_eq!(reply["ok"], true, "{reply}");
        let id = reply["value"]["id"].as_str().unwrap().to_owned();
        assert_eq!(
            row_with_state(&app, id.clone(), "queued").await.params["silent"],
            true
        );
        std::fs::write(root.join("trace.silent-off"), replacement).unwrap();
        let host = app.core.host();
        host.restart_plugin("text_fixture").await.unwrap();
        let failed = row_with_state(&app, id, "failed").await;
        let state = host.plugin_state("text_fixture").unwrap();
        let advertised = state.capabilities().unwrap().get("send.silent");
        assert_eq!(failed.params["silent"], true);
        assert_eq!(
            failed.last_error.unwrap()["data"]["capability"],
            "send.silent"
        );
        assert!(
            wire_calls(&root).is_empty(),
            "{replacement}: any write is unsafe"
        );
        if replacement == "params" {
            assert!(matches!(advertised, Some(ch_protocol::Flag::Params(fields))
                if fields.get("fixture") == Some(&Value::Bool(true))));
            // The generic Host API still follows the protocol's capability
            // semantics. Only the durable silent text path requires literal true.
            let generic = host
                .call_raw(
                    "text_fixture",
                    "messages.send",
                    json!({
                        "account_id": &thread.account_id, "chat_id": &thread.chat_id,
                        "topic_id": &thread.topic_id, "text": "synthetic control", "silent": true,
                    }),
                    None,
                )
                .await
                .unwrap();
            assert_eq!(generic["message"]["silent"], true);
            assert_eq!(wire_calls(&root).len(), 1);
        } else {
            assert!(advertised.is_none());
        }
        app.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn silent_text_keeps_existing_shutdown_and_ambiguous_commit_rules() {
    let (root, app, thread) = fixture_mode("text-silent-offline").await;
    app.core.host().enable_plugin("text_fixture").await.unwrap();
    *lock(&app.text_admissions.checkpoint) = Some(Arc::new(|phase| {
        if phase == "committed" {
            panic!("synthetic lost admission result");
        }
    }));
    let request = silent_request(&thread);
    let unknown = app.request(request.clone()).await;
    assert_eq!(unknown["error"]["outcomeUnknown"], true);
    assert_eq!(unknown["error"]["retrySafe"], false);
    app.text_admissions.drain().await;
    assert_eq!(counts(&app).await, (1, 1));
    let gate = checkpoint(&app, "before-writer");
    let source = app.clone();
    let waiting = tokio::spawn(async move { source.request(request).await });
    gate.reached(1).await;
    let owner = app.clone();
    let shutdown = tokio::spawn(async move { owner.shutdown().await });
    tokio::time::timeout(Duration::from_secs(5), app.text_admissions.stop.cancelled())
        .await
        .unwrap();
    gate.release();
    assert_eq!(waiting.await.unwrap()["error"]["code"], "unavailable");
    shutdown.await.unwrap();
    assert_eq!(counts(&app).await, (1, 1));
    assert!(wire_calls(&root).is_empty());
}

#[tokio::test]
async fn lost_native_confirmation_preserves_the_original_silent_attempt_for_reconciliation() {
    let (root, app, thread) = fixture_mode("text-silent-lost").await;
    app.core.accounts().start(&thread.account_id).await.unwrap();
    let reply = app.request(silent_request(&thread)).await;
    assert_eq!(reply["ok"], true, "{reply}");
    let id = reply["value"]["id"].as_str().unwrap().to_owned();
    let row = tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            let row = row_with_state(&app, id.clone(), "sending").await;
            if row.last_error.is_some() {
                break row;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("lost original text submission is being reconciled");
    assert_eq!(row.params["silent"], true);
    assert_eq!(row.attempts, 1);
    assert_eq!(row.last_error.unwrap()["data"]["reason"], "outcome_unknown");
    let calls = wire_calls(&root);
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0]["method"], "messages.send");
    assert_eq!(calls[0]["params"], row.params);
    app.shutdown().await;
}
