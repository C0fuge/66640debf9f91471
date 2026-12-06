//! Genuine isolated App/Core/Host regression sources. Executed by cloud CI only.
use super::*;
use crate::{App, CachedMediaRequest};
use ch_core::{
    host::MemorySecretStore,
    runtime::{CoreChange, CoreConfig, NewAccount, SpecDefaults},
};
use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::{
        Condvar,
        atomic::{AtomicUsize, Ordering},
    },
};

fn config(root: &Path) -> CoreConfig {
    let mut config = CoreConfig::new(root, Arc::new(MemorySecretStore::new()));
    config.host.shutdown_grace = Duration::from_millis(100);
    config.host.exit_grace = Duration::from_millis(100);
    config.host.env.insert(
        "CH_OWN_PROFILE_APP_TRACE".into(),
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
        .expect("isolated own profile checkpoint")
}
async fn wait(mut condition: impl FnMut() -> bool) {
    bounded(async {
        while !condition() {
            tokio::task::yield_now().await;
        }
    })
    .await;
}
async fn fixture(mode: &str, owners: &[&str]) -> (PathBuf, Arc<App>) {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().to_owned();
    let folder = root.join("plugins/own_fixture");
    std::fs::create_dir_all(&folder).unwrap();
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/own_profile_plugin.py");
    std::fs::write(folder.join("plugin.json"),json!({"id":"own_fixture","name":"Synthetic own profile","version":"0.0.1","api_version":"1.12.0","entry":["python3","-B","-s",script,mode],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
    let app = Arc::new(App::open(config(&root), Some(temp)).await.unwrap());
    app.core.accounts().set_spec_defaults(SpecDefaults {
        ghost: true,
        ..Default::default()
    });
    for owner in owners {
        let mut startup = app.core.subscribe();
        app.core
            .accounts()
            .add(NewAccount::new("own_fixture").id(*owner))
            .await
            .unwrap();
        bounded(async {
            loop {
                if let CoreChange::Ingested { applied, .. } = startup.recv().await.unwrap()
                    && applied.account_id == *owner
                    && applied.event == "status"
                {
                    break;
                }
            }
        })
        .await;
        let cache = app.core.host().config().cache_dir(owner);
        std::fs::create_dir_all(&cache).unwrap();
        let path = cache.join("photo.png");
        std::fs::write(
            &path,
            include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../app/src-tauri/icons/icon.png"
            )),
        )
        .unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    (root, app)
}
fn trace(app: &App) -> Vec<Value> {
    std::fs::read_to_string(
        app.core
            .host()
            .config()
            .env
            .get("CH_OWN_PROFILE_APP_TRACE")
            .unwrap(),
    )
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
async fn call(app: &App, method: &str, params: Value) -> Value {
    app.request_raw(json!({"method":method,"params":params}).to_string())
        .await
}
async fn read(app: &App, account: &str) -> Value {
    let reply = call(app, "readOwnProfileEdit", json!({"accountId":account})).await;
    assert_eq!(reply["ok"], true, "{reply}");
    reply["value"].clone()
}
fn change() -> Value {
    json!({"firstName":{"kind":"set","value":"Exact 🦀 <literal>"},"lastName":{"kind":"preserve"},"bio":{"kind":"clear"}})
}
async fn review(app: &App, account: &str, read: &Value, change: Value) -> Value {
    let reply = call(
        app,
        "reviewOwnProfileUpdate",
        json!({"accountId":account,"context":read["context"],"change":change}),
    )
    .await;
    assert_eq!(reply["ok"], true, "{reply}");
    reply["value"].clone()
}
async fn final_call(app: &App, account: &str, review: &Value) -> Value {
    let reply = call(
        app,
        "updateOwnProfile",
        json!({"accountId":account,"context":review["context"]}),
    )
    .await;
    assert_eq!(reply["ok"], true, "{reply}");
    reply["value"].clone()
}
async fn status(app: &App, receipt: &Value) -> Value {
    let reply = call(
        app,
        "ownProfileUpdateStatus",
        json!({"attempt":receipt["attempt"]}),
    )
    .await;
    assert_eq!(reply["ok"], true, "{reply}");
    reply["value"].clone()
}
async fn settled(app: &App, receipt: &Value) -> Value {
    bounded(async {
        loop {
            let value = status(app, receipt).await;
            if value["status"] != "pending" {
                break value;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
}
async fn release(app: &App) {
    let _: Value = app
        .core
        .host()
        .call(
            "own_fixture",
            "messages.fetch_recent",
            &json!({"account_id":"owner","chat_id":"release","limit":1}),
        )
        .await
        .unwrap();
}
async fn discard(app: &App, account: &str, view: &Value) -> Value {
    call(
        app,
        "discardOwnProfileUpdate",
        json!({"accountId":account,"context":view["context"]}),
    )
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn known_empty_fields_immutable_local_review_single_final_safe_receipt_and_no_database_write()
{
    let (_root, app) = fixture("valid", &["owner"]).await;
    let before = app
        .read(|db| {
            db.conn()
                .query_row("SELECT total_changes()", [], |row| row.get::<_, i64>(0))
                .map_err(ch_db::Error::from)
                .map_err(Failure::from)
        })
        .await
        .unwrap();
    let observed = read(&app, "owner").await;
    assert_eq!(
        observed["profile"],
        json!({"firstName":"Original <literal>","lastName":"","bio":""})
    );
    assert_eq!(observed["canEdit"], true);
    assert_eq!(lock(&app.pinned.user_controls).context_count(), 1);
    assert_eq!(app.pinned.slots.available_permits(), 4);
    let deadline = lock(&app.pinned.user_controls).own_contexts
        [observed["context"].as_str().unwrap()]
    .source
    .expires;
    let reviewed = review(&app, "owner", &observed, change()).await;
    assert_ne!(observed["context"], reviewed["context"]);
    assert_eq!(reviewed["before"], observed["profile"]);
    assert_eq!(
        reviewed["after"],
        json!({"firstName":"Exact 🦀 <literal>","lastName":"","bio":""})
    );
    assert_eq!(reviewed["changedFields"], json!(["firstName"]));
    assert_eq!(
        lock(&app.pinned.user_controls).own_contexts[reviewed["context"].as_str().unwrap()]
            .source
            .expires,
        deadline
    );
    assert_eq!(count(&app, "profile.get"), 1);
    assert_eq!(count(&app, "profile.update"), 0);
    assert_eq!(
        call(
            &app,
            "reviewOwnProfileUpdate",
            json!({"accountId":"owner","context":observed["context"],"change":change()})
        )
        .await["ok"],
        false
    );
    let receipt = final_call(&app, "owner", &reviewed).await;
    assert_eq!(receipt["status"], "pending");
    assert_eq!(receipt.as_object().unwrap().len(), 4);
    assert_eq!(settled(&app, &receipt).await["status"], "acknowledged");
    wait(|| app.pinned.slots.available_permits() == 4).await;
    assert_eq!(
        call(
            &app,
            "updateOwnProfile",
            json!({"accountId":"owner","context":reviewed["context"]})
        )
        .await["ok"],
        false
    );
    for _ in 0..3 {
        assert_eq!(status(&app, &receipt).await["status"], "acknowledged");
    }
    assert_eq!(count(&app, "profile.get"), 1);
    assert_eq!(count(&app, "profile.update"), 1);
    let request = trace(&app)
        .into_iter()
        .find(|row| row["method"] == "profile.update")
        .unwrap();
    assert_eq!(request["params"]["first_name"], "Exact 🦀 <literal>");
    assert!(request["params"].get("last_name").is_none());
    assert!(request["params"].get("bio").is_none());
    assert_eq!(
        app.read(|db| db
            .conn()
            .query_row("SELECT total_changes()", [], |row| row.get::<_, i64>(0))
            .map_err(ch_db::Error::from)
            .map_err(Failure::from))
            .await
            .unwrap(),
        before
    );
    assert!(!receipt.to_string().contains("Exact"));
    app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn pure_discard_old_generation_and_consumed_final_never_poison_new_source_or_pending_receipt()
{
    let (_root, app) = fixture("hold-final", &["owner"]).await;
    let old = read(&app, "owner").await;
    let fresh = read(&app, "owner").await;
    assert_eq!(
        discard(&app, "owner", &old).await,
        json!({"ok":true,"value":null})
    );
    assert_eq!(
        discard(&app, "foreign", &fresh).await,
        json!({"ok":true,"value":null})
    );
    let reviewed = review(&app, "owner", &fresh, change()).await;
    let pending = final_call(&app, "owner", &reviewed).await;
    wait(|| count(&app, "profile.update") == 1).await;
    for view in [&old, &fresh, &reviewed] {
        assert_eq!(
            discard(&app, "owner", view).await,
            json!({"ok":true,"value":null})
        );
    }
    assert_eq!(status(&app, &pending).await["status"], "pending");
    assert_eq!(count(&app, "profile.get"), 2);
    assert_eq!(count(&app, "profile.update"), 1);
    release(&app).await;
    assert_eq!(settled(&app, &pending).await["status"], "acknowledged");
    let again = read(&app, "owner").await;
    assert_eq!(discard(&app, "owner", &again).await["ok"], true);
    assert_eq!(discard(&app, "owner", &again).await["ok"], true);
    assert_eq!(
        call(
            &app,
            "reviewOwnProfileUpdate",
            json!({"accountId":"owner","context":again["context"],"change":change()})
        )
        .await["ok"],
        false
    );
    app.shutdown().await;
}
#[test]
fn exact_five_raw_closed_shapes_recursive_duplicates_unicode_and_local_limits() {
    let c = "0".repeat(32);
    let valid = json!({"method":"reviewOwnProfileUpdate","params":{"accountId":"owner","context":c,"change":change()}});
    assert!(crate::wire::parse_own_profile(&valid.to_string()).is_ok());
    for value in [
        json!({"method":"readOwnProfileEdit","params":{"accountId":"owner","extra":null}}),
        json!({"method":"updateOwnProfile","params":{"accountId":"owner","context":c,"change":change()}}),
        json!({"method":"ownProfileUpdateStatus","params":{"attempt":c,"accountId":"owner"}}),
        json!({"method":"discardOwnProfileUpdate","params":{"accountId":"owner"}}),
    ] {
        assert!(crate::wire::parse_own_profile(&value.to_string()).is_err());
    }
    for raw in [
        r#"{"method":"readOwnProfileEdit","params":{"accountId":"owner","accountId":"other"}}"#,
        r#"{"method":"reviewOwnProfileUpdate","params":{"accountId":"owner","context":"0","change":{"firstName":{"kind":"preserve","kind":"set","value":"X"},"lastName":{"kind":"preserve"},"bio":{"kind":"clear"}}}}"#,
        r#"{"method":"readOwnProfileEdit","params":{"accountId":"\ud800"}}"#,
    ] {
        assert!(crate::wire::parse_own_profile(raw).is_err());
        assert!(!crate::valid_own_profile_transport_frame(&format!(
            r#"{{"id":"one","request":{raw}}}"#
        )));
    }
    for bad in ["", "\0", &"🦀".repeat(33), "   "] {
        let mut value = change();
        value["firstName"]["value"] = json!(bad);
        assert!(
            serde_json::from_value::<Change>(value)
                .unwrap()
                .patch()
                .is_err()
        );
    }
    for value in [
        json!({"firstName":{"kind":"clear"},"lastName":{"kind":"preserve"},"bio":{"kind":"preserve"}}),
        json!({"firstName":{"kind":"preserve"},"lastName":{"kind":"set","value":""},"bio":{"kind":"preserve"}}),
        json!({"firstName":{"kind":"preserve"},"lastName":{"kind":"preserve"},"bio":null}),
    ] {
        assert!(
            serde_json::from_value::<Change>(value)
                .map(|value| value.patch().is_err())
                .unwrap_or(true)
        );
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn unsupported_and_unknown_self_are_nonactionable_and_long_known_preserve_does_not_resend() {
    for mode in ["readonly", "no-cap", "unknown-self"] {
        let (_root, app) = fixture(mode, &["owner"]).await;
        let observed = read(&app, "owner").await;
        assert_eq!(observed["canEdit"], false);
        assert!(observed["context"].is_null());
        assert!(observed["profile"].is_null());
        if mode == "unknown-self" {
            assert!(observed["userId"].is_null());
        }
        app.shutdown().await;
    }
    let (_root, app) = fixture("long", &["owner"]).await;
    let observed = read(&app, "owner").await;
    assert_eq!(observed["profile"]["bio"].as_str().unwrap().len(), 100);
    let patch = json!({"firstName":{"kind":"set","value":"New"},"lastName":{"kind":"preserve"},"bio":{"kind":"preserve"}});
    let reviewed = review(&app, "owner", &observed, patch).await;
    let receipt = final_call(&app, "owner", &reviewed).await;
    assert_eq!(settled(&app, &receipt).await["status"], "acknowledged");
    let request = trace(&app)
        .into_iter()
        .find(|row| row["method"] == "profile.update")
        .unwrap();
    assert!(request["params"].get("bio").is_none());
    app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn definite_refusal_and_malformed_or_lost_reply_are_nonreplayable_and_late_success_cannot_heal()
 {
    for mode in ["refused", "malformed-final", "unmarked"] {
        let (_root, app) = fixture(mode, &["owner"]).await;
        let observed = read(&app, "owner").await;
        let reviewed = review(&app, "owner", &observed, change()).await;
        let receipt = final_call(&app, "owner", &reviewed).await;
        let end = settled(&app, &receipt).await;
        assert_eq!(
            end["status"],
            if mode == "refused" {
                "refused"
            } else {
                "unknown"
            }
        );
        if mode != "refused" {
            assert_eq!(app.pinned.slots.available_permits(), 3);
            release(&app).await;
            wait(|| app.pinned.slots.available_permits() == 4).await;
            assert_eq!(status(&app, &receipt).await["status"], "unknown");
        }
        assert_eq!(
            call(
                &app,
                "updateOwnProfile",
                json!({"accountId":"owner","context":reviewed["context"]})
            )
            .await["error"]["retrySafe"],
            false
        );
        assert_eq!(count(&app, "profile.update"), 1);
        app.shutdown().await;
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn lost_original_caller_and_four_actual_final_jobs_hold_global_slots_account_coordination_and_root()
 {
    let (root, app) = fixture("hold-final", &["owner", "two", "three", "four"]).await;
    let mut receipts = Vec::new();
    let mut cancels = Vec::new();
    // Capture/review all four before finals fill the shared actual queue.
    let mut reviews = Vec::new();
    for account in ["owner", "two", "three", "four"] {
        let view = read(&app, account).await;
        reviews.push((account, review(&app, account, &view, change()).await));
    }
    for (account, review) in reviews {
        let caller = CancellationToken::new();
        let raw=json!({"method":"updateOwnProfile","params":{"accountId":account,"context":review["context"]}}).to_string();
        let receipt = app
            .request_with_creation_liveness(Value::String(raw), caller.clone())
            .await;
        assert_eq!(receipt["ok"], true, "{receipt}");
        receipts.push(receipt["value"].clone());
        cancels.push(caller);
    }
    wait(|| count(&app, "profile.update") == 4).await;
    assert_eq!(app.pinned.slots.available_permits(), 0);
    for caller in cancels {
        caller.cancel();
    }
    for receipt in &receipts {
        assert_eq!(status(&app, receipt).await["status"], "unknown");
    }
    assert_eq!(
        call(&app, "readOwnProfileEdit", json!({"accountId":"owner"})).await["error"]["code"],
        "conflict"
    );
    assert_eq!(lock(&app.pinned.user_controls).users.len(), 4);
    assert!(App::open(config(&root), None).await.is_err());
    let removing = app.core.accounts().remove("owner").await;
    assert!(removing.is_err());
    assert!(app.core.accounts().get("owner").await.unwrap().is_some());
    release(&app).await;
    wait(|| app.pinned.slots.available_permits() == 4).await;
    assert!(lock(&app.pinned.user_controls).users.is_empty());
    for receipt in &receipts {
        assert_eq!(status(&app, receipt).await["status"], "unknown");
    }
    assert_eq!(count(&app, "profile.update"), 4);
    app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn combined_context_capacity_preserves_known_read_and_receipt_capacity_never_evicts_unknown()
{
    let (_root, app) = fixture("valid", &["owner", "other"]).await;
    for _ in 0..128 {
        let value = call(
            &app,
            "lookupUsername",
            json!({"accountId":"other","username":"literal_alias"}),
        )
        .await;
        assert!(value["value"]["contactContext"].is_string(), "{value}");
    }
    assert_eq!(lock(&app.pinned.user_controls).context_count(), 128);
    let readonly = read(&app, "owner").await;
    assert_eq!(readonly["canEdit"], false);
    assert!(readonly["context"].is_null());
    assert!(readonly["profile"].is_object());
    assert_eq!(lock(&app.pinned.user_controls).context_count(), 128);
    app.pinned
        .invalidate_own_profile_external(Some("other"), None);
    lock(&app.pinned.user_controls).invalidate_account("other");
    let observed = read(&app, "owner").await;
    let reviewed = review(&app, "owner", &observed, change()).await;
    // Safe terminal entries share the production ledger, with no draft/native tuple.
    let source = lock(&app.pinned.user_controls).own_contexts
        [reviewed["context"].as_str().unwrap()]
    .source
    .clone();
    {
        let mut registry = lock(&app.pinned.user_controls);
        for number in 1..=64 {
            registry.own_receipts.insert(
                format!("{number:032x}"),
                Receipt {
                    source: source.clone(),
                    caller: CancellationToken::new(),
                    status: Status::Unknown,
                },
            );
        }
    }
    assert_eq!(
        call(
            &app,
            "updateOwnProfile",
            json!({"accountId":"owner","context":reviewed["context"]})
        )
        .await["error"]["code"],
        "conflict"
    );
    assert_eq!(lock(&app.pinned.user_controls).own_receipts.len(), 64);
    assert_eq!(count(&app, "profile.update"), 0);
    assert!(
        lock(&app.pinned.user_controls)
            .own_contexts
            .contains_key(reviewed["context"].as_str().unwrap())
    );
    app.shutdown().await;
}
#[derive(Default)]
struct Gate {
    entered: AtomicUsize,
    open: Mutex<bool>,
    wake: Condvar,
}
impl Gate {
    fn hold(&self) {
        self.entered.fetch_add(1, Ordering::SeqCst);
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
        wait(|| self.entered.load(Ordering::SeqCst) > 0).await;
    }
}
struct Release(Arc<Gate>);
impl Drop for Release {
    fn drop(&mut self) {
        self.0.release();
    }
}
fn checkpoint(app: &App, phase: &'static str, media: bool) -> Release {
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
    Release(gate)
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn original_db_result_lost_waiter_and_shutdown_keep_actual_owner_until_projection_returns() {
    for phase in ["own_profile_projection", "own_profile_final_projection"] {
        let (root, app) = fixture("valid", &["owner"]).await;
        let reviewed = if phase == "own_profile_final_projection" {
            let view = read(&app, "owner").await;
            Some(review(&app, "owner", &view, change()).await)
        } else {
            None
        };
        let gate = checkpoint(&app, phase, false);
        let original = app.clone();
        let operation = tokio::spawn(async move {
            if let Some(review) = reviewed {
                final_call(&original, "owner", &review).await
            } else {
                read(&original, "owner").await
            }
        });
        gate.0.reached().await;
        operation.abort();
        let _ = operation.await;
        assert_eq!(app.pinned.slots.available_permits(), 3);
        let original = app.clone();
        let shutdown = tokio::spawn(async move { original.shutdown().await });
        wait(|| app.pinned.stop.is_cancelled()).await;
        shutdown.abort();
        let _ = shutdown.await;
        assert_eq!(app.pinned.slots.available_permits(), 3);
        assert!(App::open(config(&root), None).await.is_err());
        gate.0.release();
        bounded(app.shutdown()).await;
        assert_eq!(app.pinned.slots.available_permits(), 4);
    }
}
async fn photo(app: &App, view: &Value) -> String {
    let value = call(
        app,
        "openProfilePhoto",
        json!({"accountId":"owner","photoContext":view["value"]["photoContext"]}),
    )
    .await;
    assert_eq!(value["ok"], true, "{value}");
    value["value"]["descriptor"]["sessionId"]
        .as_str()
        .unwrap()
        .into()
}
async fn bytes(app: &App, id: &str) -> crate::CachedMediaResponse {
    app.cached_media_response(CachedMediaRequest {
        session_id: id.into(),
        range: None,
        head: false,
    })
    .await
}
fn no_extra_profile_notice(events: &mut tokio::sync::broadcast::Receiver<crate::Invalidation>) {
    loop {
        match events.try_recv() {
            // The fixture observes committed startup on a separate Core receiver.
            // App's independent relay may publish its owner lifecycle notice later.
            Ok(crate::Invalidation::Account {account_id}) if account_id=="owner"=>{},
            Err(tokio::sync::broadcast::error::TryRecvError::Empty)=>return,
            other=>panic!("one admission must not enqueue a duplicate self invalidation or unrelated event: {other:?}"),
        }
    }
}
// Raw App operations emit one narrow notice per account-observation family. Direct internal
// profile revocation has no new App admission and must emit none.
async fn one_profile_notice(events: &mut tokio::sync::broadcast::Receiver<crate::Invalidation>, pinned_admission:bool) {
    let mut profile=false;
    let mut pinned=false;
    let mut rules=false;
    let mut sign_out=false;
    bounded(async {
        loop {
            match events.recv().await.unwrap() {
                // Startup row readiness and the App relay remain independent.
                crate::Invalidation::Account {account_id} if account_id=="owner"=>{},
                crate::Invalidation::PinnedOrderInvalidated {account_id}
                    if account_id=="owner"&&pinned_admission&&!pinned=>pinned=true,
                crate::Invalidation::FolderRulesInvalidated {account_id}
                    if account_id=="owner"&&pinned_admission&&!rules=>rules=true,
                crate::Invalidation::AccountSignOutInvalidated {account_id}
                    if account_id=="owner"&&pinned_admission&&!sign_out=>sign_out=true,
                crate::Invalidation::ProfileInvalidated {account_id,user_id}
                    if account_id=="owner"&&user_id=="1"&&!profile=>profile=true,
                other=>panic!("duplicate self notification or unexpected scope/cache event: {other:?}"),
            }
            if profile&&pinned==pinned_admission&&rules==pinned_admission&&sign_out==pinned_admission {break;}
        }
    }).await;
    no_extra_profile_notice(events);
}
async fn own_jobs_settled(app: &App) {
    wait(|| app.pinned.slots.available_permits() == 4
        && !lock(&app.pinned.user_controls).users.iter().any(|(_, id, _)| id == "owner")).await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn admission_closes_only_self_photo_and_cross_client_narrow_event_without_closing_other_person()
 {
    let (_root, app) = fixture("valid", &["owner"]).await;
    let other = call(
        &app,
        "lookupUsername",
        json!({"accountId":"owner","username":"literal_alias"}),
    )
    .await;
    let other_id = photo(&app, &other).await;
    let own = call(&app, "getOwnProfile", json!({"accountId":"owner"})).await;
    let own_id = photo(&app, &own).await;
    let mut first = app.subscribe();
    let mut second = app.subscribe();
    let observed = read(&app, "owner").await;
    assert_eq!(observed["canEdit"], true);
    for events in [&mut first, &mut second] {
        one_profile_notice(events,true).await;
    }
    assert_ne!(bytes(&app, &own_id).await.status, 200);
    assert_eq!(bytes(&app, &other_id).await.status, 200);
    assert_eq!(
        call(
            &app,
            "openProfilePhoto",
            json!({"accountId":"owner","photoContext":own["value"]["photoContext"]})
        )
        .await["ok"],
        false
    );
    let reviewed = review(&app, "owner", &observed, change()).await;
    assert_eq!(bytes(&app, &other_id).await.status, 200);
    assert_eq!(discard(&app, "owner", &reviewed).await["ok"], true);
    assert_eq!(bytes(&app, &other_id).await.status, 200);
    app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn first_self_discovery_and_overlapping_context_receipts_notify_once_per_admission() {
    let (_root, app) = fixture("valid", &["owner"]).await;
    // Nothing in the App can identify self during the first synchronous
    // admission. The original Host read's later self discovery still notifies.
    assert!(lock(&app.pinned.user_controls).own_targets(Some("owner")).is_empty());
    assert!(lock(&app.pinned.photo_contexts).self_targets(Some("owner")).is_empty());
    let mut first = app.subscribe();
    let mut second = app.subscribe();
    for index in 0..2 {
        let observed = read(&app, "owner").await;
        assert_eq!(observed["canEdit"], true);
        for events in [&mut first, &mut second] { one_profile_notice(events,true).await; }
        own_jobs_settled(&app).await;
        let mut next = change();
        next["firstName"]["value"] = json!(format!("Original admission {index}"));
        let reviewed = review(&app, "owner", &observed, next).await;
        for events in [&mut first, &mut second] { one_profile_notice(events,true).await; }
        let receipt = final_call(&app, "owner", &reviewed).await;
        assert_eq!(settled(&app, &receipt).await["status"], "acknowledged");
        own_jobs_settled(&app).await;
        for events in [&mut first, &mut second] { one_profile_notice(events,true).await; }
    }
    let observed = read(&app, "owner").await;
    for events in [&mut first, &mut second] { one_profile_notice(events,true).await; }
    own_jobs_settled(&app).await;
    assert_eq!(lock(&app.pinned.user_controls).own_targets(Some("owner")).len(), 3,
        "one live read and two retained receipts all name the same original self");
    let next = read(&app, "owner").await;
    assert_ne!(observed["context"], next["context"]);
    assert_eq!(next["canEdit"], true);
    for events in [&mut first, &mut second] { one_profile_notice(events,true).await; }
    // A separate external admission is not hidden by this operation's set,
    // even when retained contexts/receipts/photo hints overlap its explicit ID.
    app.pinned.invalidate_own_profile_external(Some("owner"), Some("1"));
    for events in [&mut first, &mut second] { one_profile_notice(events,false).await; }
    assert_eq!(call(&app, "reviewOwnProfileUpdate",
        json!({"accountId":"owner","context":next["context"],"change":change()})).await["ok"], false);
    assert_eq!(count(&app, "profile.update"), 2);
    app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn another_external_admission_still_notifies_and_fences_a_held_original_read() {
    let (_root, app) = fixture("valid", &["owner"]).await;
    let own = call(&app, "getOwnProfile", json!({"accountId":"owner"})).await;
    assert!(own["value"]["photoContext"].is_string());
    let mut first = app.subscribe();
    let mut second = app.subscribe();
    let gate = checkpoint(&app, "own_profile_projection", false);
    let original = app.clone();
    let reading = tokio::spawn(async move {
        call(&original, "readOwnProfileEdit", json!({"accountId":"owner"})).await
    });
    gate.0.reached().await;
    for events in [&mut first, &mut second] { one_profile_notice(events,true).await; }
    assert_eq!(count(&app, "profile.get"), 2);
    app.pinned.invalidate_own_profile_external(Some("owner"), Some("1"));
    for events in [&mut first, &mut second] { one_profile_notice(events,false).await; }
    gate.0.release();
    assert_eq!(bounded(reading).await.unwrap()["ok"], false,
        "a genuine second operation still revokes the held original projection");
    for events in [&mut first, &mut second] { no_extra_profile_notice(events); }
    wait(|| app.pinned.slots.available_permits() == 4).await;
    assert_eq!(count(&app, "profile.get"), 2, "invalidation must not refresh");
    app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn actual_self_fd_read_and_late_install_remain_owned_but_cannot_resurrect_after_edit_admission()
 {
    for phase in ["range_chunk", "thumbnail_chunk"] {
        let (_root, app) = fixture("valid", &["owner"]).await;
        let own = call(&app, "getOwnProfile", json!({"accountId":"owner"})).await;
        let id = if phase == "range_chunk" {
            Some(photo(&app, &own).await)
        } else {
            None
        };
        let old_context = own["value"]["photoContext"].clone();
        let old_session = id.clone();
        let gate = checkpoint(&app, phase, true);
        let original = app.clone();
        let task = tokio::spawn(async move {
            if let Some(id) = id {
                let _ = bytes(&original, &id).await;
            } else {
                let _ = photo(&original, &own).await;
            }
        });
        gate.0.reached().await;
        let observed = read(&app, "owner").await;
        assert_eq!(observed["canEdit"], true);
        assert_eq!(call(&app, "openProfilePhoto",
            json!({"accountId":"owner","photoContext":old_context})).await["ok"], false);
        if let Some(id) = old_session {
            assert_eq!(bytes(&app, &id).await.status, 404);
        } else {
            assert_eq!(app.pinned.slots.available_permits(), 3);
        }
        task.abort();
        let _ = task.await;
        let owner = app
            .core
            .accounts()
            .storage_observation_for("owner")
            .await
            .unwrap();
        let original = app.clone();
        let removing = tokio::spawn(async move { original.core.accounts().remove("owner").await });
        // Both actual file workers retain the original storage binding. Removal
        // revokes it, then must wait for that binding before checking root work.
        // Awaiting removal before releasing thumbnail_chunk deadlocks this test.
        bounded(owner.revocation().cancelled()).await;
        assert!(!removing.is_finished());
        gate.0.release();
        let removed = bounded(removing).await.unwrap();
        if phase == "range_chunk" {
            removed.unwrap();
        } else if let Err(error) = removed {
            // After FD release, the original App/Host work may still veto this
            // removal until its own return. Neither order may install a photo.
            assert!(matches!(error, ch_core::runtime::RuntimeError::SourceInUse), "{error}");
        }
        wait(|| app.pinned.slots.available_permits() == 4).await;
        assert_eq!(call(&app, "openProfilePhoto",
            json!({"accountId":"owner","photoContext":old_context})).await["ok"], false);
        app.cached_media.test_checkpoint(None);
        app.shutdown().await;
    }
}
type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;
async fn socket_reply(socket: &mut Socket, id: &str) -> Value {
    use futures_util::StreamExt;
    bounded(async {
        loop {
            let frame = socket.next().await.unwrap().unwrap();
            if let tokio_tungstenite::tungstenite::Message::Text(raw) = frame {
                let value: Value = serde_json::from_str(&raw).unwrap();
                if value["id"] == id {
                    break value["reply"].clone();
                }
            }
        }
    })
    .await
}
async fn socket_call(socket: &mut Socket, id: &str, method: &str, params: Value) -> Value {
    use futures_util::SinkExt;
    socket
        .send(tokio_tungstenite::tungstenite::Message::text(
            json!({"id":id,"request":{"method":method,"params":params}}).to_string(),
        ))
        .await
        .unwrap();
    socket_reply(socket, id).await
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn production_socket_all_five_closed_ops_and_tauri_raw_seam_keep_lost_final_receipt_unknown()
{
    use crate::development_transport::{Operations, dispatch_frames_admitted};
    let (_root, app) = fixture("hold-final", &["owner"]).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let original = app.clone();
    let admission = app.clone();
    let events = app.subscribe();
    let operations = Operations::new();
    let running = operations.clone();
    let server = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let ws = tokio_tungstenite::accept_async(socket).await.unwrap();
        dispatch_frames_admitted(
            ws,
            events,
            running,
            move |raw,previous| admission.admit_transport_frame_reused(raw,previous),
            move |request, caller, admission| {
                let app = original.clone();
                async move { app.request_with_admitted_liveness(request, caller, admission).await }
            },
        )
        .await
    });
    let (mut socket, _) = tokio_tungstenite::connect_async(format!("ws://{address}"))
        .await
        .unwrap();
    let initial = socket_call(
        &mut socket,
        "first",
        "readOwnProfileEdit",
        json!({"accountId":"owner"}),
    )
    .await;
    assert_eq!(initial["ok"], true);
    assert_eq!(
        socket_call(
            &mut socket,
            "discard",
            "discardOwnProfileUpdate",
            json!({"accountId":"owner","context":initial["value"]["context"]})
        )
        .await,
        json!({"ok":true,"value":null})
    );
    let observed = socket_call(
        &mut socket,
        "read",
        "readOwnProfileEdit",
        json!({"accountId":"owner"}),
    )
    .await;
    let reviewed = socket_call(
        &mut socket,
        "review",
        "reviewOwnProfileUpdate",
        json!({"accountId":"owner","context":observed["value"]["context"],"change":change()}),
    )
    .await;
    assert_eq!(reviewed["ok"], true, "{reviewed}");
    assert_eq!(app.request(json!({"method":"updateOwnProfile","params":{"accountId":"owner","context":reviewed["value"]["context"]}})).await["ok"],false);
    let pending = socket_call(
        &mut socket,
        "final",
        "updateOwnProfile",
        json!({"accountId":"owner","context":reviewed["value"]["context"]}),
    )
    .await;
    assert_eq!(pending["ok"], true, "{pending}");
    wait(|| count(&app, "profile.update") == 1).await;
    assert_eq!(
        socket_call(
            &mut socket,
            "status",
            "ownProfileUpdateStatus",
            json!({"attempt":pending["value"]["attempt"]})
        )
        .await["value"]["status"],
        "pending"
    );
    socket.close(None).await.unwrap();
    drop(socket);
    let _ = bounded(server).await.unwrap();
    bounded(operations.drain()).await;
    assert_eq!(status(&app, &pending["value"]).await["status"], "unknown");
    assert_eq!(app.pinned.slots.available_permits(), 3);
    release(&app).await;
    wait(|| app.pinned.slots.available_permits() == 4).await;
    assert_eq!(status(&app, &pending["value"]).await["status"], "unknown");
    assert_eq!(count(&app, "profile.update"), 1);
    app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn synchronous_external_admission_revokes_edit_before_any_dispatch_await_and_status_does_not()
{
    let (_root, app) = fixture("valid", &["owner"]).await;
    let observed = read(&app, "owner").await;
    let reviewed = review(&app, "owner", &observed, change()).await;
    app.admit_transport_frame(&json!({"id":"external","request":{"method":"lookupUsername","params":{"accountId":"owner","username":"literal_alias"}}}).to_string());
    assert_eq!(
        call(
            &app,
            "updateOwnProfile",
            json!({"accountId":"owner","context":reviewed["context"]})
        )
        .await["ok"],
        false
    );
    assert_eq!(count(&app, "profile.update"), 0);
    let observed = read(&app, "owner").await;
    let reviewed = review(&app, "owner", &observed, change()).await;
    app.admit_transport_frame(&json!({"id":"status","request":{"method":"ownProfileUpdateStatus","params":{"attempt":"0".repeat(32)}}}).to_string());
    let receipt = final_call(&app, "owner", &reviewed).await;
    assert_eq!(settled(&app, &receipt).await["status"], "acknowledged");
    app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn held_final_account_coordination_refuses_contact_write_with_free_global_slots() {
    let (_root, app) = fixture("hold-final", &["owner"]).await;
    let observed = read(&app, "owner").await;
    let reviewed = review(&app, "owner", &observed, change()).await;
    let receipt = final_call(&app, "owner", &reviewed).await;
    wait(|| count(&app, "profile.update") == 1).await;
    let lookup = call(
        &app,
        "lookupUsername",
        json!({"accountId":"owner","username":"literal_alias"}),
    )
    .await;
    assert!(lookup["value"]["contactContext"].is_string());
    let result=call(&app,"setContact",json!({"accountId":"owner","userId":"2","contactContext":lookup["value"]["contactContext"],"change":{"kind":"add","fields":{"firstName":{"kind":"preserve"},"lastName":{"kind":"preserve"},"phone":{"kind":"preserve"}}}})).await;
    assert_eq!(result["error"]["code"], "conflict");
    assert_eq!(count(&app, "contacts.set"), 0);
    assert_eq!(app.pinned.slots.available_permits(), 3);
    assert_eq!(status(&app, &receipt).await["status"], "unknown");
    release(&app).await;
    wait(|| app.pinned.slots.available_permits() == 4).await;
    assert_eq!(status(&app, &receipt).await["status"], "unknown");
    app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn editing_self_preserves_installed_main_history_viewer_and_original_thread_data() {
    let (_root, app) = fixture("valid", &["owner"]).await;
    let file = app
        .core
        .host()
        .config()
        .cache_dir("owner")
        .join("photo.png");
    let row = app
        .read(move |db| {
            let chat = ch_db::insert_conversation(
                db.conn(),
                &ch_db::ConversationRow {
                    account_id: "owner".into(),
                    chat_id: "chat".into(),
                    kind: "group".into(),
                    created_at: 1,
                    ..Default::default()
                },
            )?;
            Ok(ch_db::insert_message(
                db.conn(),
                &ch_db::MessageRow {
                    conversation_id: chat,
                    message_id: "message".into(),
                    direction: "in".into(),
                    sender_id: Some("2".into()),
                    created_at: 1,
                    sent_at: 1,
                    text: Some("Unrelated history".into()),
                    media: Some(
                        serde_json::from_value(json!({"kind":"photo","path":file})).unwrap(),
                    ),
                    ..Default::default()
                },
            )?)
        })
        .await
        .unwrap();
    let thread = json!({"accountId":"owner","chatId":"chat","topicId":null});
    let page = call(
        &app,
        "history",
        json!({"thread":thread,"window":{"kind":"latest"},"limit":32}),
    )
    .await;
    assert_eq!(page["ok"], true, "{page}");
    let selection = json!({"messageId":"message","rowKey":row.to_string(),"ownerContext":page["value"]["ownerContext"]});
    let history = call(
        &app,
        "openCachedMedia",
        json!({"thread":thread,"selection":selection}),
    )
    .await;
    assert_eq!(history["ok"], true, "{history}");
    let session = history["value"]["sessionId"].as_str().unwrap();
    let own = call(&app, "getOwnProfile", json!({"accountId":"owner"})).await;
    let self_photo = photo(&app, &own).await;
    let observed = read(&app, "owner").await;
    assert_ne!(bytes(&app, &self_photo).await.status, 200);
    assert_eq!(bytes(&app, session).await.status, 200);
    let reviewed = review(&app, "owner", &observed, change()).await;
    let receipt = final_call(&app, "owner", &reviewed).await;
    assert_eq!(settled(&app, &receipt).await["status"], "acknowledged");
    assert_eq!(bytes(&app, session).await.status, 200);
    let text = app
        .read(|db| {
            let chat = ch_db::get_conversation(db.conn(), "owner", "chat")?.unwrap();
            Ok(ch_db::get_message(db.conn(), chat.id, "message")?
                .unwrap()
                .text)
        })
        .await
        .unwrap();
    assert_eq!(text, Some("Unrelated history".into()));
    app.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn expired_context_and_all_preserve_review_are_consumed_without_native_write_or_renewal() {
    let (_root, app) = fixture("valid", &["owner"]).await;
    let observed = read(&app, "owner").await;
    {
        let mut registry = lock(&app.pinned.user_controls);
        registry
            .own_contexts
            .get_mut(observed["context"].as_str().unwrap())
            .unwrap()
            .source
            .expires = Instant::now() - Duration::from_secs(1);
    }
    assert_eq!(
        call(
            &app,
            "reviewOwnProfileUpdate",
            json!({"accountId":"owner","context":observed["context"],"change":change()})
        )
        .await["ok"],
        false
    );
    assert_eq!(discard(&app, "owner", &observed).await["ok"], true);
    let fresh = read(&app, "owner").await;
    let preserve = json!({"firstName":{"kind":"preserve"},"lastName":{"kind":"preserve"},"bio":{"kind":"preserve"}});
    assert_eq!(
        call(
            &app,
            "reviewOwnProfileUpdate",
            json!({"accountId":"owner","context":fresh["context"],"change":preserve})
        )
        .await["ok"],
        false
    );
    assert_eq!(
        call(
            &app,
            "reviewOwnProfileUpdate",
            json!({"accountId":"owner","context":fresh["context"],"change":change()})
        )
        .await["ok"],
        false
    );
    assert_eq!(count(&app, "profile.update"), 0);
    assert_eq!(count(&app, "profile.get"), 2);
    app.shutdown().await;
}
