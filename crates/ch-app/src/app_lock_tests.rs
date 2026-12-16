use super::*;
use ch_core::{host::MemorySecretStore, runtime::CoreConfig};

async fn open(path: &std::path::Path) -> App {
    App::open(
        CoreConfig::new(path.to_owned(), Arc::new(MemorySecretStore::new())),
        None,
    )
    .await
    .unwrap()
}
async fn call(app: &App, method: &str, params: Value) -> Value {
    app.request_raw(json!({"method":method,"params":params}).to_string())
        .await
}
async fn setup(app: &App) {
    assert_eq!(
        call(
            app,
            "configureAppLock",
            json!({"existingPasscode":null,"passcode":"synthetic-only-passcode","idleSeconds":60})
        )
        .await["ok"],
        true
    );
}

#[tokio::test]
async fn startup_explicit_idle_and_every_private_renderer_entry_are_guarded() {
    let temp = tempfile::tempdir().unwrap();
    let app = open(temp.path()).await;
    assert_eq!(
        call(&app, "getAppLock", json!({})).await["value"]["configured"],
        false
    );
    setup(&app).await;
    let stored = app
        .read(|db| Ok(ch_db::get_setting::<Value>(db.conn(), KEY)?))
        .await
        .unwrap()
        .unwrap();
    assert!(!stored.to_string().contains("synthetic-only-passcode"));
    assert_eq!(stored["rounds"], ROUNDS);
    let stop = app.shutdown_signal();
    assert_eq!(
        call(&app, "lockApp", json!({})).await["value"]["locked"],
        true
    );
    assert!(!stop.is_cancelled(), "Lock must leave Core and sync alive");
    let mut redacted = app.subscribe_renderer();
    let _ = app.changes.send(Invalidation::ProfileInvalidated {
        account_id: "synthetic-owner".into(),
        user_id: "synthetic-user".into(),
    });
    let _ = app.changes.send(Invalidation::Reset);
    let event = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let event=redacted.recv().await.unwrap();
            if !matches!(event,Invalidation::AppLockChanged) {break event;}
        }
    })
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_value(event).unwrap(),
        json!({"kind":"reset"})
    );
    for method in [
        "inventory",
        "getAppPreferences",
        "saveAppPreferences",
        "addAccount",
        "history",
        "enqueueText",
        "getSettings",
        "reviewAccountSignOut",
        "accountSignOutStatus",
        "reviewFolderRules",
        "folderRulesStatus",
        "reviewPinnedOrder",
        "pinnedOrderStatus",
        "reviewChatLeave",
        "chatLeaveStatus",
        "readOwnProfileEdit",
        "ownProfileUpdateStatus",
        "reviewClearHistory",
        "clearHistoryStatus",
    ] {
        let request = json!({"method":method,"params":{}});
        assert_eq!(
            app.request(request.clone()).await["error"]["reason"],
            "appLocked",
            "{method}"
        );
        assert_eq!(
            app.request_with_creation_liveness(request.clone(), CancellationToken::new())
                .await["error"]["reason"],
            "appLocked",
            "{method}"
        );
        assert_eq!(
            app.request_with_admitted_liveness(
                Value::String(request.to_string()),
                CancellationToken::new(),
                crate::RequestAdmission::new()
            )
            .await["error"]["reason"],
            "appLocked",
            "{method}"
        );
        assert_eq!(
            app.request_raw(request.to_string()).await["error"]["reason"],
            "appLocked",
            "{method}"
        );
    }
    assert_eq!(
        app.clear_history_request(
            r#"{"method":"clearHistoryStatus","params":{"attempt":"synthetic"}}"#.into()
        )
        .await["error"]["reason"],
        "appLocked"
    );
    let media = app
        .cached_media_response(crate::CachedMediaRequest {
            session_id: "1".repeat(32),
            range: None,
            head: false,
        })
        .await;
    assert_eq!(media.status, 423);
    assert_eq!(
        call(
            &app,
            "configureAppLock",
            json!({"existingPasscode":"synthetic-only-passcode","passcode":null,"idleSeconds":60})
        )
        .await["error"]["reason"],
        "appLocked"
    );
    assert_eq!(
        call(&app, "appLockActivity", json!({})).await["value"]["locked"],
        true
    );
    app.shutdown().await;
    drop(app);
    let app = open(temp.path()).await;
    assert_eq!(
        call(&app, "getAppLock", json!({})).await["value"]["locked"],
        true
    );
    assert_eq!(
        call(
            &app,
            "unlockApp",
            json!({"passcode":"synthetic-only-passcode"})
        )
        .await["value"]["locked"],
        false
    );
    #[cfg(target_os = "linux")]
    assert!(app.can_capture_recording());
    app.app_lock.state.lock().unwrap().last_activity = Instant::now() - Duration::from_secs(61);
    #[cfg(target_os = "linux")]
    {
        assert!(!app.app_lock.is_locked());
        assert!(!app.can_capture_recording());
    }
    assert_eq!(
        call(&app, "appLockActivity", json!({})).await["value"]["locked"],
        true,
        "Late activity cannot undo idle locking"
    );
    app.shutdown().await;
}

#[tokio::test]
async fn manual_only_passcode_stays_unlocked_during_idle_and_locks_at_startup() {
    let temp = tempfile::tempdir().unwrap();
    let app = open(temp.path()).await;
    assert_eq!(
        call(&app, "getAppLock", json!({})).await["value"]["idleSeconds"],
        0
    );
    let saved = call(
        &app,
        "configureAppLock",
        json!({"existingPasscode":null,"passcode":"synthetic-only-passcode","idleSeconds":0}),
    )
    .await;
    assert_eq!(saved["ok"], true);
    assert_eq!(saved["value"]["idleSeconds"], 0);
    {
        let mut state = app.app_lock.state.lock().unwrap();
        state.last_activity_wall = 0;
    }
    assert!(!app.app_lock.expired());
    assert_eq!(
        call(&app, "appLockActivity", json!({})).await["value"]["locked"],
        false
    );
    assert_eq!(
        call(&app, "lockApp", json!({})).await["value"]["locked"],
        true
    );
    assert_eq!(
        call(&app, "unlockApp", json!({"passcode":"synthetic-only-passcode"}))
            .await["value"]["locked"],
        false
    );
    app.shutdown().await;
    drop(app);
    let reopened = open(temp.path()).await;
    let state = call(&reopened, "getAppLock", json!({})).await;
    assert_eq!(state["value"]["idleSeconds"], 0);
    assert_eq!(state["value"]["locked"], true);
    reopened.shutdown().await;
}

#[tokio::test]
async fn verified_changes_removal_persistent_retry_and_fail_closed_wire() {
    let temp = tempfile::tempdir().unwrap();
    let app = open(temp.path()).await;
    setup(&app).await;
    // Exercise the saturated budget without five expensive KDF invocations.
    app.app_lock
        .state
        .lock()
        .unwrap()
        .stored
        .as_mut()
        .unwrap()
        .failures = 4;
    assert_eq!(
        call(
            &app,
            "configureAppLock",
            json!({"existingPasscode":null,"passcode":null,"idleSeconds":60})
        )
        .await["ok"],
        false
    );
    assert_eq!(
        call(
            &app,
            "configureAppLock",
            json!({"existingPasscode":"wrong-synthetic","passcode":null,"idleSeconds":60})
        )
        .await["ok"],
        false
    );
    let retry = call(&app, "getAppLock", json!({})).await["value"]["retryAfterMs"]
        .as_u64()
        .unwrap();
    assert!(retry > 0);
    // Correct guesses are also bounded until the persisted delay expires.
    assert_eq!(
        call(
            &app,
            "configureAppLock",
            json!({"existingPasscode":"synthetic-only-passcode","passcode":null,"idleSeconds":60})
        )
        .await["ok"],
        false
    );
    app.shutdown().await;
    drop(app);
    let app = open(temp.path()).await;
    assert!(
        call(&app, "getAppLock", json!({})).await["value"]["retryAfterMs"]
            .as_u64()
            .unwrap()
            > 0
    );
    assert_eq!(
        call(
            &app,
            "unlockApp",
            json!({"passcode":"synthetic-only-passcode"})
        )
        .await["value"]["locked"],
        true
    );
    // Advance only the synthetic retry record, avoiding wall-clock sleeps.
    app.app_lock
        .state
        .lock()
        .unwrap()
        .stored
        .as_mut()
        .unwrap()
        .retry_until = 0;
    assert_eq!(
        call(
            &app,
            "unlockApp",
            json!({"passcode":"synthetic-only-passcode"})
        )
        .await["value"]["locked"],
        false
    );
    for params in [
        json!({"existingPasscode":"synthetic-only-passcode","passcode":null,"idleSeconds":2}),
        json!({"existingPasscode":"synthetic-only-passcode","passcode":"x","idleSeconds":60}),
        json!({"existingPasscode":"synthetic-only-passcode","passcode":null,"idleSeconds":60,"extra":true}),
    ] {
        let reply = call(&app, "configureAppLock", params).await;
        assert_eq!(reply["ok"], false);
        assert!(!reply.to_string().contains("synthetic-only-passcode"));
    }
    assert_eq!(call(&app,"configureAppLock",json!({"existingPasscode":"synthetic-only-passcode","passcode":"replacement-synthetic","idleSeconds":18000})).await["value"]["idleSeconds"],18000);
    let replacement = app
        .read(|db| Ok(ch_db::get_setting::<Value>(db.conn(), KEY)?))
        .await
        .unwrap()
        .unwrap();
    assert!(!replacement.to_string().contains("replacement-synthetic"));
    assert_eq!(
        call(
            &app,
            "configureAppLock",
            json!({"existingPasscode":"replacement-synthetic","passcode":null,"idleSeconds":300})
        )
        .await["value"]["configured"],
        false
    );
    assert!(
        app.read(|db| Ok(ch_db::get_setting::<Value>(db.conn(), KEY)?))
            .await
            .unwrap()
            .is_none()
    );
    app.shutdown().await;
}
