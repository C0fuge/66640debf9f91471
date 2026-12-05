//! Cloud-only sources: real isolated Host reader, peer, writer and actual guards.
use super::*;
use crate::{
    host::MemorySecretStore,
    runtime::{Core, CoreConfig, NewAccount},
};
use serde_json::json;
use std::{fs, sync::atomic::AtomicUsize};
struct Fixture {
    dir: tempfile::TempDir,
    core: Arc<Core>,
}
impl Fixture {
    async fn new(mode: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let plugin = dir.path().join("plugins/fixture");
        fs::create_dir_all(&plugin).unwrap();
        fs::write(
            plugin.join("peer.py"),
            include_bytes!("profile_photos_peer.py"),
        )
        .unwrap();
        fs::write(plugin.join("plugin.json"),json!({"id":"fixture","name":"Synthetic","version":"0.0.1","api_version":"1.11.0","entry":["python3","-I","./peer.py"],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
        let mut config = CoreConfig::new(dir.path(), Arc::new(MemorySecretStore::new()));
        config.autostart = false;
        config.host.plugin_log_dir = None;
        config.host.shutdown_grace = Duration::from_millis(100);
        config.host.exit_grace = Duration::from_millis(100);
        config
            .host
            .env
            .insert("CH_TEST_PHOTO_MODE".into(), mode.into());
        config.host.env.insert(
            "CH_TEST_PHOTO_LOG".into(),
            dir.path()
                .join("events.jsonl")
                .to_string_lossy()
                .into_owned(),
        );
        let core = Arc::new(Core::open(config).await.unwrap());
        core.accounts()
            .add(NewAccount::new("fixture").id("owner").no_start())
            .await
            .unwrap();
        core.accounts().start("owner").await.unwrap();
        until(|| {
            core.host()
                .account("fixture", "owner")
                .is_some_and(|a| a.me.as_ref().is_some_and(|m| m.id == "1"))
        })
        .await;
        // Metadata delivery, not merely Host status, supplies the observed self.
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                if core
                    .accounts()
                    .storage_observation_for("owner")
                    .await
                    .unwrap()
                    .owner()
                    .me_user_id
                    .as_deref()
                    == Some("1")
                {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        Self { dir, core }
    }
    async fn origin(&self) -> ProfilePhotoOrigin {
        self.core
            .host()
            .capture_profile_photo_origin(
                self.core
                    .accounts()
                    .storage_observation_for("owner")
                    .await
                    .unwrap(),
            )
            .await
            .unwrap()
    }
    fn trace(&self) -> Vec<Value> {
        fs::read_to_string(self.dir.path().join("events.jsonl"))
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect()
    }
    fn count(&self, method: &str) -> usize {
        self.trace()
            .iter()
            .filter(|v| v["method"] == method)
            .count()
    }
    fn last_id(&self, method: &str) -> i64 {
        self.trace()
            .into_iter()
            .rev()
            .find(|v| v["method"] == method)
            .unwrap()["id"]
            .as_i64()
            .unwrap()
    }
    fn control_params(action: &str, extra: Value) -> Value {
        // Vendor methods are intentionally denied as unreviewed file inputs.
        // Only this isolated peer interprets this exact known-read sentinel.
        let mut params = json!({"account_id":"fixture-control","chat_id":"-42",
            "fixture_profile_photo_control":true,"action":action});
        params
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        params
    }
    async fn control(&self, action: &str, extra: Value) {
        self.core
            .host()
            .call_raw("fixture", "chats.get", Self::control_params(action, extra), None)
            .await
            .unwrap();
    }
    async fn complete(
        &self,
        origin: &ProfilePhotoOrigin,
        action: &str,
        actual: ProfilePhotoWorkOwner,
    ) -> ProfilePhotoRead {
        let before = self.count(METHOD);
        let (result, ()) = tokio::join!(
            self.core.host().read_original_profile_photo(
                origin,
                "2".into(),
                CancellationToken::new(),
                actual,
                deadline()
            ),
            async {
                until(|| self.count(METHOD) == before + 1).await;
                self.control(action, json!({})).await;
            }
        );
        result.unwrap()
    }
    fn begin(
        &self,
        origin: ProfilePhotoOrigin,
        actual: ProfilePhotoWorkOwner,
        expires: Instant,
    ) -> JoinHandle<Result<ProfilePhotoRead, HostError>> {
        let core = self.core.clone();
        tokio::spawn(async move {
            core.host()
                .read_original_profile_photo(
                    &origin,
                    "2".into(),
                    CancellationToken::new(),
                    actual,
                    expires,
                )
                .await
        })
    }
    async fn no_mutations(&self) {
        assert!(self.trace().iter().all(|v| !matches!(
            v["method"].as_str(),
            Some("downloads.avatar" | "group.photo" | "messages.send")
        )));
        self.core
            .ingest()
            .with_ingest(|ing| {
                for table in ["message", "message_version", "outbox", "managed_source"] {
                    let count: i64 = ing
                        .db()
                        .conn()
                        .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
                        .unwrap();
                    assert_eq!(count, 0, "{table}");
                }
            })
            .await
            .unwrap();
    }
}
fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(60)
}
async fn until(f: impl Fn() -> bool) {
    tokio::time::timeout(Duration::from_secs(4), async {
        while !f() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
}
struct Actual(Arc<AtomicUsize>);
impl Drop for Actual {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}
fn job() -> (ProfilePhotoWorkOwner, Arc<AtomicUsize>) {
    let drops = Arc::new(AtomicUsize::new(0));
    (Arc::new(Actual(drops.clone())), drops)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn genuine_original_zero_and_one_path_keep_the_actual_guard_until_io_adoption() {
    for action in ["valid", "empty"] {
        let f = Fixture::new("valid").await;
        let origin = f.origin().await;
        let (actual, drops) = job();
        let result = f.complete(&origin, action, actual).await;
        assert!(result.is_current());
        assert_eq!(result.user_id(), "2");
        assert_eq!(result.origin().self_id(), "1");
        assert_eq!(
            result.path().map(|p| p.to_str().unwrap()),
            if action == "valid" {
                Some("/synthetic/account-cache/photo.jpg")
            } else {
                None
            }
        );
        let authority = result.authority();
        assert!(authority.is_current());
        assert_eq!(drops.load(Ordering::SeqCst), 0);
        drop(result);
        until(|| drops.load(Ordering::SeqCst) == 1).await;
        assert!(authority.is_current());
        let row = f
            .trace()
            .into_iter()
            .find(|v| v["method"] == METHOD)
            .unwrap();
        assert_eq!(
            row["params"],
            json!({"account_id":"owner","user_id":"2","limit":1})
        );
        f.no_mutations().await;
        f.core.shutdown().await;
        assert!(!authority.is_current());
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn uncertainty_never_releases_same_actual_work_until_genuine_late_reply_or_process_drain() {
    for malformed in [
        "duplicate",
        "alias",
        "string_alias",
        "nested_duplicate",
        "mixed",
        "two",
        "extra",
        "blank",
        "no_data",
        "wrong_pair",
        "unknown",
    ] {
        for process_drain in [false, true] {
            let f = Fixture::new("valid").await;
            let (actual, drops) = job();
            let caller = f.begin(f.origin().await, actual, deadline());
            until(|| f.count(METHOD) == 1).await;
            f.control(malformed, json!({})).await;
            assert!(caller.await.unwrap().is_err());
            assert_eq!(drops.load(Ordering::SeqCst), 0, "{malformed}");
            f.control(malformed, json!({})).await;
            assert_eq!(drops.load(Ordering::SeqCst), 0);
            if process_drain {
                f.core.host().restart_plugin("fixture").await.unwrap();
            } else {
                f.control("valid", json!({})).await;
            }
            until(|| drops.load(Ordering::SeqCst) == 1).await;
            f.no_mutations().await;
            f.core.shutdown().await;
        }
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn caller_loss_timeout_and_explicit_cancel_revoke_adoption_without_releasing_work() {
    for kind in ["caller", "timeout", "cancel"] {
        let f = Fixture::new("valid").await;
        let origin = f.origin().await;
        let (actual, drops) = job();
        let cancel = CancellationToken::new();
        let external = cancel.clone();
        let core = f.core.clone();
        let expires = if kind == "timeout" {
            Instant::now() + Duration::from_millis(200)
        } else {
            deadline()
        };
        let caller = tokio::spawn(async move {
            core.host()
                .read_original_profile_photo(&origin, "2".into(), cancel, actual, expires)
                .await
        });
        until(|| f.count(METHOD) == 1).await;
        match kind {
            "caller" => {
                caller.abort();
                assert!(matches!(caller.await,Err(error) if error.is_cancelled()));
            }
            "cancel" => {
                external.cancel();
                assert!(caller.await.unwrap().is_err());
            }
            _ => {
                assert!(caller.await.unwrap().is_err());
            }
        }
        assert_eq!(drops.load(Ordering::SeqCst), 0);
        f.control("alias", json!({})).await;
        assert_eq!(drops.load(Ordering::SeqCst), 0);
        f.control("valid", json!({})).await;
        until(|| drops.load(Ordering::SeqCst) == 1).await;
        f.core.shutdown().await;
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn strict_known_error_settles_without_new_receipt_or_remote_error_details() {
    let f = Fixture::new("valid").await;
    let (actual, drops) = job();
    let caller = f.begin(f.origin().await, actual, deadline());
    until(|| f.count(METHOD) == 1).await;
    f.control("error", json!({})).await;
    let Err(error) = caller.await.unwrap() else {
        panic!("expected sanitized read error")
    };
    assert_eq!(error.error_code(), Some(ErrorCode::Unavailable));
    assert_eq!(
        error.to_string(),
        "plugin error UNAVAILABLE: original profile photo unavailable"
    );
    until(|| drops.load(Ordering::SeqCst) == 1).await;
    f.core.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn old_id_collision_revokes_metadata_and_both_actual_candidate_records_before_projection() {
    let f = Fixture::new("valid").await;
    let (actual, drops) = job();
    let result = f.complete(&f.origin().await, "valid", actual).await;
    let authority = result.authority();
    let old = f.last_id(METHOD);
    drop(result);
    until(|| drops.load(Ordering::SeqCst) == 1).await;
    f.control("old_alias", json!({"request_id":old})).await;
    assert!(!authority.is_current());
    let (a, ad) = job();
    let first = f.begin(f.origin().await, a, deadline());
    until(|| f.count(METHOD) == 2).await;
    let aid = f.last_id(METHOD);
    let (b, bd) = job();
    let second = f.begin(f.origin().await, b, deadline());
    until(|| f.count(METHOD) == 3).await;
    let bid = f.last_id(METHOD);
    f.control("cross", json!({"first":aid,"second":bid})).await;
    assert!(first.await.unwrap().is_err());
    assert!(second.await.unwrap().is_err());
    assert_eq!(ad.load(Ordering::SeqCst), 0);
    assert_eq!(bd.load(Ordering::SeqCst), 0);
    f.control("valid", json!({"request_id":aid})).await;
    f.control("valid", json!({"request_id":bid})).await;
    until(|| ad.load(Ordering::SeqCst) == 1 && bd.load(Ordering::SeqCst) == 1).await;
    f.core.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn all_four_real_work_slots_remain_held_after_malformed_and_caller_loss() {
    let f = Fixture::new("valid").await;
    let mut held = Vec::new();
    for index in 1..=4 {
        let (actual, drops) = job();
        let call = f.begin(f.origin().await, actual, deadline());
        until(|| f.count(METHOD) == index).await;
        let id = f.last_id(METHOD);
        call.abort();
        let _ = call.await;
        held.push((id, drops));
    }
    let (actual, drops) = job();
    assert!(
        f.core
            .host()
            .read_original_profile_photo(
                &f.origin().await,
                "2".into(),
                CancellationToken::new(),
                actual,
                deadline()
            )
            .await
            .is_err()
    );
    until(|| drops.load(Ordering::SeqCst) == 1).await;
    assert_eq!(f.count(METHOD), 4);
    for (id, drops) in held {
        assert_eq!(drops.load(Ordering::SeqCst), 0);
        f.control("alias", json!({"request_id":id})).await;
        assert_eq!(drops.load(Ordering::SeqCst), 0);
        f.control("valid", json!({"request_id":id})).await;
        until(|| drops.load(Ordering::SeqCst) == 1).await;
    }
    f.core.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn equal_ids_and_aba_self_capability_run_and_account_replacement_cannot_recapture() {
    for change in ["self", "caps", "equal_caps", "run", "account", "reconnect"] {
        let f = Fixture::new("valid").await;
        let origin = f.origin().await;
        let registry = f.core.host().test_registry();
        match change {
            "self" => {
                for id in ["2", "1"] {
                    registry.update_account("fixture", "owner", |r| {
                        r.info.me.as_mut().unwrap().id = id.into()
                    });
                }
            }
            "caps" | "equal_caps" => {
                let original = registry.plugin_state("fixture").unwrap();
                let PluginState::Running {
                    api_version,
                    plugin_version,
                    capabilities,
                } = original.clone()
                else {
                    panic!()
                };
                let mut next = (*capabilities).clone();
                if change == "caps" {
                    next.0.insert(METHOD.into(), ch_protocol::Flag::Bool(false));
                }
                registry.set_plugin_state(
                    "fixture",
                    PluginState::Running {
                        api_version,
                        plugin_version,
                        capabilities: Arc::new(next),
                    },
                );
                registry.set_plugin_state("fixture", original);
            }
            "run" => {
                f.core
                    .host()
                    .stop_account("fixture", "owner")
                    .await
                    .unwrap();
                f.core.accounts().start("owner").await.unwrap();
            }
            "account" => {
                f.core.accounts().remove("owner").await.unwrap();
                f.core
                    .accounts()
                    .add(NewAccount::new("fixture").id("owner").no_start())
                    .await
                    .unwrap();
                f.core.accounts().start("owner").await.unwrap();
            }
            _ => {
                for value in [true, false] {
                    registry.update_account("fixture", "owner", |r| r.info.reconnecting = value);
                }
            }
        }
        assert!(!origin.is_current(), "{change}");
        let (actual, drops) = job();
        assert!(
            f.core
                .host()
                .read_original_profile_photo(
                    &origin,
                    "2".into(),
                    CancellationToken::new(),
                    actual,
                    deadline()
                )
                .await
                .is_err()
        );
        until(|| drops.load(Ordering::SeqCst) == 1).await;
        assert_eq!(f.count(METHOD), 0);
        f.core.shutdown().await;
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn missing_or_nonliteral_support_and_generic_raw_bypass_never_publish() {
    for mode in ["no_cap", "object_cap"] {
        let f = Fixture::new(mode).await;
        assert!(
            f.core
                .host()
                .capture_profile_photo_origin(
                    f.core
                        .accounts()
                        .storage_observation_for("owner")
                        .await
                        .unwrap()
                )
                .await
                .is_err()
        );
        assert_eq!(f.count(METHOD), 0);
        f.core.shutdown().await;
    }
    let f = Fixture::new("valid").await;
    for user in ["0", "01", "-1", "true", "1.0", "9223372036854775808"] {
        let (actual, _) = job();
        assert!(
            f.core
                .host()
                .read_original_profile_photo(
                    &f.origin().await,
                    user.into(),
                    CancellationToken::new(),
                    actual,
                    deadline()
                )
                .await
                .is_err()
        );
    }
    assert!(
        f.core
            .host()
            .call_raw(
                "fixture",
                METHOD,
                json!({"account_id":"owner","user_id":"2","limit":1}),
                None
            )
            .await
            .is_err()
    );
    assert_eq!(f.count(METHOD), 0);
    let vendor = f.core.host().call_raw(
        "fixture", "x-fixture.control", json!({"action":"valid"}), None,
    ).await.unwrap_err();
    assert_eq!(vendor.error_code(), Some(ErrorCode::NotSupported));
    assert_eq!(f.count("x-fixture.control"), 0);
    f.core.shutdown().await;
}

#[test]
fn exact_response_byte_budgets_and_known_error_grammar_precede_projection() {
    let valid = br#"{"jsonrpc":"2.0","id":7,"result":{"paths":["/synthetic/photo"]}}"#;
    assert!(matches!(decode_response(valid, 7), Some(Ok(Some(_)))));
    for body in [
        "null",
        "[]",
        "{}",
        r#"{"paths":null}"#,
        r#"{"paths":[1]}"#,
        r#"{"paths":[],"more":false}"#,
        r#"{"paths":["/a","/b"]}"#,
        r#"{"paths":[" "]}"#,
    ] {
        let raw = format!(r#"{{"jsonrpc":"2.0","id":7,"result":{body}}}"#);
        assert!(decode_response(raw.as_bytes(), 7).is_none(), "{body}");
    }
    for error in [
        r#"{"code":-32603,"message":"x"}"#,
        r#"{"code":-32603,"message":"x","data":null}"#,
        r#"{"code":-32603,"message":"x","data":{"code":"UNKNOWN"}}"#,
        r#"{"code":-32603,"message":"x","data":{"code":"NOT_SUPPORTED"}}"#,
        r#"{"code":-32603,"message":"x","data":{"code":"INTERNAL"},"extra":1}"#,
        r#"{"code":-32603,"message":"x","data":{"code":"INTERNAL","extra":{"x":1,"x":2}}}"#,
    ] {
        let raw = format!(r#"{{"jsonrpc":"2.0","id":7,"error":{error}}}"#);
        assert!(decode_response(raw.as_bytes(), 7).is_none(), "{error}");
    }
    for (size, ok) in [(8192, true), (8193, false)] {
        let raw = json!({"jsonrpc":"2.0","id":7,"result":{"paths":["a".repeat(size)]}}).to_string();
        assert_eq!(decode_response(raw.as_bytes(), 7).is_some(), ok);
    }
    let body = r#"{"paths":[]}"#;
    let raw = format!(
        r#"{{"jsonrpc":"2.0","id":7,"result":{}{} }}"#,
        " ".repeat(16384 - body.len() - 1),
        body
    );
    assert!(decode_response(raw.as_bytes(), 7).is_some());
    assert!(
        decode_response(raw.replacen("\"result\":", "\"result\": ", 1).as_bytes(), 7).is_none()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cross_family_duplicate_ids_revoke_both_records_and_keep_original_guards() {
    let f = Fixture::new("valid").await;
    let create = f
        .core
        .host()
        .capture_group_creation_origin(
            f.core
                .accounts()
                .storage_observation_for("owner")
                .await
                .unwrap(),
        )
        .await
        .unwrap();
    let core = f.core.clone();
    let (a, ad) = job();
    let first = tokio::spawn(async move {
        core.host()
            .read_group_creation_choices(&create, CancellationToken::new(), a, deadline())
            .await
    });
    until(|| f.count("contacts.list") == 1).await;
    let aid = f.last_id("contacts.list");
    let (b, bd) = job();
    let second = f.begin(f.origin().await, b, deadline());
    until(|| f.count(METHOD) == 1).await;
    let bid = f.last_id(METHOD);
    f.control("cross", json!({"first":aid,"second":bid})).await;
    assert!(first.await.unwrap().is_err());
    assert!(second.await.unwrap().is_err());
    assert_eq!(ad.load(Ordering::SeqCst), 0);
    assert_eq!(bd.load(Ordering::SeqCst), 0);
    f.control("valid", json!({"request_id":aid})).await;
    f.control("valid", json!({"request_id":bid})).await;
    until(|| ad.load(Ordering::SeqCst) == 1 && bd.load(Ordering::SeqCst) == 1).await;
    f.core.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn bare_eof_cannot_release_original_work_before_owned_process_and_task_drain() {
    let f = Fixture::new("valid").await;
    let origin = f.origin().await;
    let conn = origin.connection.upgrade().unwrap();
    let (actual, drops) = job();
    let caller = f.begin(origin, actual, deadline());
    until(|| f.count(METHOD) == 1).await;
    let host = f.core.host().clone();
    let eof = tokio::spawn(async move {
        host.call_raw(
            "fixture",
            "chats.get",
            Fixture::control_params("eof", json!({})),
            None,
        )
        .await
    });
    // Observe the actual child taking its EOF branch. Original work may be
    // released only once supervisor observed exit AND joined writer/reader.
    until(|| f.trace().iter().any(|v| v["params"]["action"] == "eof")).await;
    if !conn.profile_photos().is_empty() {
        assert_eq!(drops.load(Ordering::SeqCst), 0);
    }
    f.core.host().restart_plugin("fixture").await.unwrap();
    let _ = caller.await;
    let _ = eof.await;
    until(|| drops.load(Ordering::SeqCst) == 1).await;
    f.core.shutdown().await;
}
// Synthetic transport only; the original Record, writer_loop and framed raw
// response callback below are the production implementations.
struct OriginalWrite {
    record: Arc<Record>,
    reply: oneshot::Receiver<Result<Output, HostError>>,
    actual: ProfilePhotoWorkOwner,
    drops: Arc<AtomicUsize>,
    frame: Vec<u8>,
}
fn original_write(origin: &ProfilePhotoOrigin) -> OriginalWrite {
    let conn = origin.connection.upgrade().unwrap();
    let id = NEXT_REQUEST_ID.fetch_add(1, Ordering::Relaxed);
    let expires = deadline();
    let (actual, drops) = job();
    let actual = origin.storage().retain_original_work(actual).unwrap();
    let (reply, receive) = oneshot::channel();
    let record = Arc::new(Record {
        connection: conn.clone(), id, cancel: CancellationToken::new(), deadline: expires,
        finished: CancellationToken::new(), published: AtomicBool::new(false),
        publication: Mutex::new(()), retained: AtomicBool::new(false),
        work: Mutex::new(Work {input: Some(Input::read(origin, "2".into(), expires)),
            actual: Some(actual.clone()), reply: Some(reply)}),
    });
    let (pending_tx, _) = oneshot::channel();
    conn.profile_photos().insert(id, record.clone());
    conn.pending().insert(id, Pending {owner: PendingOwner::default(),
        kind: PendingKind::ProfilePhotos(record.clone()), method: METHOD,
        deadline: expires, timeout: Duration::from_secs(60), reply: pending_tx, _done: None});
    let frame = encode(&Request::new(id, METHOD,
        json!({"account_id":"owner","user_id":"2","limit":1}))).unwrap();
    OriginalWrite {record, reply:receive, actual, drops, frame}
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn actual_framed_reply_between_positive_bytes_and_publication_waits_for_original_writer() {
    use std::{pin::Pin, sync::Condvar, task::{Context, Poll}};
    use tokio::io::{AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader};
    // Dropping the test's release token also unblocks the synchronous writer on
    // assertion failure, so this intentionally forced schedule cannot leak it.
    struct Release(Arc<(Mutex<bool>, Condvar)>);
    impl Drop for Release {
        fn drop(&mut self) {
            let (lock, wake) = &*self.0;
            *lock.lock().unwrap() = true;
            wake.notify_all();
        }
    }
    struct AfterBytes<W> {
        inner: W,
        entered: Option<oneshot::Sender<()>>,
        release: Arc<(Mutex<bool>, Condvar)>,
    }
    impl<W: AsyncWrite + Unpin> AsyncWrite for AfterBytes<W> {
        fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, bytes: &[u8]) -> Poll<std::io::Result<usize>> {
            let result = Pin::new(&mut self.inner).poll_write(cx, bytes);
            if matches!(result, Poll::Ready(Ok(n)) if n > 0) && let Some(entered) = self.entered.take() {
                let _ = entered.send(());
                let (lock, wake) = &*self.release;
                let mut released = lock.lock().unwrap();
                while !*released {released = wake.wait(released).unwrap();}
            }
            result
        }
        fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            Pin::new(&mut self.inner).poll_flush(cx)
        }
        fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            Pin::new(&mut self.inner).poll_shutdown(cx)
        }
    }
    let f = Fixture::new("valid").await;
    let origin = f.origin().await;
    let OriginalWrite {record, reply, actual, drops, frame} = original_write(&origin);
    let (host, peer) = tokio::io::duplex(8192);
    let (host_read, host_write) = tokio::io::split(host);
    let (peer_read, mut peer_write) = tokio::io::split(peer);
    let id = record.id;
    let peer = tokio::spawn(async move {
        let mut line = String::new();
        assert!(BufReader::new(peer_read).read_line(&mut line).await.unwrap() > 0);
        let request: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(request["id"], id);
        assert_eq!(request["method"], METHOD);
        let response = format!("{}\n", json!({"jsonrpc":"2.0","id":id,"result":{"paths":[]}}));
        peer_write.write_all(response.as_bytes()).await.unwrap();
    });
    let conn = record.connection.clone();
    let (reader_entered, reader_arrived) = oneshot::channel();
    let reader = tokio::spawn(async move {
        let entered = Mutex::new(Some(reader_entered));
        let mut frames = super::super::FrameReader::new(host_read);
        frames.next_checked(|raw| {
            if let Some(entered) = entered.lock().unwrap().take() {let _ = entered.send(());}
            assert!(observe_response(&conn, raw));
            Some(super::super::Frame::Invalid {id:None,reason:"original profile response handled".into()})
        }).await.unwrap()
    });
    let (entered, reached) = oneshot::channel();
    let release = Release(Arc::new((Mutex::new(false), Condvar::new())));
    let (send, receive) = mpsc::channel(1);
    assert!(send.try_send(Out::OwnedFrame(frame, actual, record.clone())).is_ok());
    drop(send);
    let writer_runtime = tokio::runtime::Handle::current();
    let writer_release = release.0.clone();
    // This wrapper deliberately blocks inside poll_write after waking the real
    // duplex peer. Do not trap that peer in a blocked runtime worker's local
    // scheduling slot: keep the actual writer on a blocking thread instead.
    let writer = tokio::task::spawn_blocking(move || {
        writer_runtime.block_on(super::super::writer_loop(AfterBytes {
            inner:host_write, entered:Some(entered), release:writer_release,
        }, receive))
    });
    tokio::time::timeout(Duration::from_secs(4), reached).await.unwrap().unwrap();
    assert!(!record.published.load(Ordering::Acquire));
    // This fails deterministically if writer_loop loses the gate: actual bytes
    // have been accepted but published() cannot have run before release.
    assert!(matches!(record.publication.try_lock(), Err(std::sync::TryLockError::WouldBlock)));
    tokio::time::timeout(Duration::from_secs(4), reader_arrived).await.unwrap().unwrap();
    assert_eq!(drops.load(Ordering::SeqCst), 0);
    drop(release);
    assert!(writer.await.unwrap().is_none());
    peer.await.unwrap();
    assert!(matches!(reader.await.unwrap(), Some(super::super::Frame::Invalid {..})));
    let Output::Read(read) = reply.await.unwrap().unwrap() else {panic!("original read result")};
    assert!(read.is_current());
    assert!(read.path().is_none());
    assert_eq!(drops.load(Ordering::SeqCst), 0);
    drop(read);
    until(|| drops.load(Ordering::SeqCst) == 1).await;
    f.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pending_zero_byte_poll_releases_publication_gate_and_cannot_accept_early_reply() {
    use std::{future::Future, pin::Pin, task::{Context, Poll}};
    struct PendingWrite {
        entered: Option<oneshot::Sender<()>>,
        release: oneshot::Receiver<()>,
        bytes: Arc<AtomicUsize>,
    }
    impl tokio::io::AsyncWrite for PendingWrite {
        fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, bytes: &[u8]) -> Poll<std::io::Result<usize>> {
            match Pin::new(&mut self.release).poll(cx) {
                Poll::Pending => {
                    if let Some(entered) = self.entered.take() {let _ = entered.send(());}
                    Poll::Pending
                },
                Poll::Ready(_) => {self.bytes.fetch_add(bytes.len(), Ordering::SeqCst); Poll::Ready(Ok(bytes.len()))},
            }
        }
        fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {Poll::Ready(Ok(()))}
        fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {Poll::Ready(Ok(()))}
    }
    for (malformed, caller_lost) in [(false,false),(true,false),(false,true)] {
        let f = Fixture::new("valid").await;
        let origin = f.origin().await;
        let OriginalWrite {record, reply, actual, drops, frame} = original_write(&origin);
        let mut reply = Some(reply);
        let (entered, reached) = oneshot::channel();
        let (release, release_rx) = oneshot::channel();
        let bytes = Arc::new(AtomicUsize::new(0));
        let (send, receive) = mpsc::channel(1);
        assert!(send.try_send(Out::OwnedFrame(frame, actual, record.clone())).is_ok());
        drop(send);
        let writer = tokio::spawn(super::super::writer_loop(PendingWrite {
            entered:Some(entered), release:release_rx, bytes:bytes.clone(),
        }, receive));
        tokio::time::timeout(Duration::from_secs(4), reached).await.unwrap().unwrap();
        // Observe after the poll_fn has returned Pending and dropped its guard.
        until(|| record.publication.try_lock().is_ok()).await;
        assert!(!record.published.load(Ordering::Acquire));
        assert_eq!(bytes.load(Ordering::SeqCst), 0);
        if caller_lost {drop(reply.take());record.cancel.cancel();}
        let raw = if malformed {
            json!({"jsonrpc":"2.0","id":record.id,"result":{"paths":[],"extra":true}})
        } else {json!({"jsonrpc":"2.0","id":record.id,"result":{"paths":[]}})};
        assert!(observe_response(&record.connection, raw.to_string().as_bytes()));
        if let Some(reply) = reply.take() {assert!(reply.await.unwrap().is_err());}
        assert!(record.retained.load(Ordering::Acquire));
        assert_eq!(drops.load(Ordering::SeqCst), 0);
        release.send(()).unwrap();
        assert!(writer.await.unwrap().is_none());
        assert_eq!(bytes.load(Ordering::SeqCst), 0, "canceled zero-byte poll must not write on wake");
        until(|| drops.load(Ordering::SeqCst) == 1).await;
        f.core.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn same_actual_writer_owner_survives_response_settlement_until_real_flush_finishes() {
    use std::{
        future::Future,
        pin::Pin,
        task::{Context, Poll},
    };
    struct HeldFlush {
        entered: Option<oneshot::Sender<()>>,
        release: oneshot::Receiver<()>,
        writes: Arc<AtomicUsize>,
    }
    impl tokio::io::AsyncWrite for HeldFlush {
        fn poll_write(
            self: Pin<&mut Self>,
            _: &mut Context<'_>,
            bytes: &[u8],
        ) -> Poll<std::io::Result<usize>> {
            self.writes.fetch_add(1, Ordering::SeqCst);
            Poll::Ready(Ok(bytes.len().min(7)))
        }
        fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            if let Some(entered) = self.entered.take() {
                let _ = entered.send(());
            }
            match Pin::new(&mut self.release).poll(cx) {
                Poll::Pending => Poll::Pending,
                Poll::Ready(_) => Poll::Ready(Ok(())),
            }
        }
        fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            Poll::Ready(Ok(()))
        }
    }
    let f = Fixture::new("valid").await;
    let origin = f.origin().await;
    let conn = origin.connection.upgrade().unwrap();
    let id = NEXT_REQUEST_ID.fetch_add(1, Ordering::Relaxed);
    let expires = deadline();
    let (actual, drops) = job();
    let actual = origin.storage().retain_original_work(actual).unwrap();
    let (reply, receive_reply) = oneshot::channel();
    let record = Arc::new(Record {
        connection: conn.clone(),
        id,
        cancel: CancellationToken::new(),
        deadline: expires,
        finished: CancellationToken::new(),
        published: AtomicBool::new(false),
        publication: Mutex::new(()),
        retained: AtomicBool::new(false),
        work: Mutex::new(Work {
            input: Some(Input::read(&origin, "2".into(), expires)),
            actual: Some(actual.clone()),
            reply: Some(reply),
        }),
    });
    let (pending_tx, _) = oneshot::channel();
    conn.profile_photos().insert(id, record.clone());
    conn.pending().insert(
        id,
        Pending {
            owner: PendingOwner::default(),
            kind: PendingKind::ProfilePhotos(record.clone()),
            method: METHOD,
            deadline: expires,
            timeout: Duration::from_secs(60),
            reply: pending_tx,
            _done: None,
        },
    );
    let (send, receive) = mpsc::channel(1);
    let (entered_tx, entered_rx) = oneshot::channel();
    let (release, release_rx) = oneshot::channel();
    let writes = Arc::new(AtomicUsize::new(0));
    let frame = encode(&Request::new(
        id,
        METHOD,
        json!({"account_id":"owner","user_id":"2","limit":1}),
    ))
    .unwrap();
    assert!(
        send.try_send(Out::OwnedFrame(frame, actual, record.clone()))
            .is_ok()
    );
    drop(send);
    let writer = tokio::spawn(super::super::writer_loop(
        HeldFlush {
            entered: Some(entered_tx),
            release: release_rx,
            writes: writes.clone(),
        },
        receive,
    ));
    entered_rx.await.unwrap();
    assert!(writes.load(Ordering::SeqCst) > 1, "actual writer must complete partial writes before flush");
    assert!(record.published.load(Ordering::Acquire));
    let raw = json!({"jsonrpc":"2.0","id":id,"result":{"paths":[]}}).to_string();
    assert!(observe_response(&conn, raw.as_bytes()));
    let Output::Read(read) = receive_reply.await.unwrap().unwrap() else {
        panic!("original photo read result")
    };
    let authority = read.authority();
    assert!(read.is_current());
    assert!(authority.is_current());
    // Force the stale deadline branch after genuine response extraction. It
    // cannot revoke either the active read or installed metadata authority.
    // The real partial writer still holds the original owner through flush.
    record.retain();
    assert!(!record.cancel.is_cancelled());
    assert!(read.is_current());
    assert!(authority.is_current());
    drop(read);
    assert!(conn.profile_photos().is_empty());
    assert_eq!(drops.load(Ordering::SeqCst), 0);
    assert!(authority.is_current());
    // The response record is gone, but the ACTUAL original writer still owns
    // the same allocation through flush. Logical stop cannot authorize deletion.
    assert!(matches!(
        f.core.accounts().remove("owner").await,
        Err(crate::runtime::RuntimeError::SourceInUse)
    ));
    assert!(f.core.accounts().get("owner").await.unwrap().is_some());
    release.send(()).unwrap();
    assert!(writer.await.unwrap().is_none());
    until(|| drops.load(Ordering::SeqCst) == 1).await;
    f.core.accounts().remove("owner").await.unwrap();
    assert!(f.core.accounts().get("owner").await.unwrap().is_none());
    f.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn malformed_original_read_veto_survives_rearm_and_lost_removal_waiter_until_exact_settlement()
 {
    use std::sync::Condvar;
    let f = Fixture::new("valid").await;
    let origin = f.origin().await;
    let original = origin.storage().clone();
    let root = f
        .core
        .host()
        .config()
        .cache_dir("owner")
        .parent()
        .unwrap()
        .to_owned();
    let marker = root.join("preserve-profile-work");
    fs::write(&marker, b"original bytes").unwrap();
    let (actual, drops) = job();
    let caller = f.begin(origin, actual, deadline());
    until(|| f.count(METHOD) == 1).await;
    f.control("unknown", json!({})).await;
    assert!(caller.await.unwrap().is_err());
    assert_eq!(drops.load(Ordering::SeqCst), 0);
    // A genuine logical stop ACK is intentionally not a read/process closure.
    f.core
        .host()
        .stop_account("fixture", "owner")
        .await
        .unwrap();
    assert_eq!(f.count("account.stop"), 1);

    let arrived = Arc::new(tokio::sync::Notify::new());
    let latch = Arc::new((Mutex::new(false), Condvar::new()));
    let signal = arrived.clone();
    let held = latch.clone();
    f.core
        .accounts()
        .owner_close_checkpoint(Arc::new(move |phase| {
            if phase == "before-rearm" {
                signal.notify_one();
                let mut released = held.0.lock().unwrap();
                while !*released {
                    released = held.1.wait(released).unwrap();
                }
            }
        }));
    let core = f.core.clone();
    let removing = tokio::spawn(async move { core.accounts().remove("owner").await });
    tokio::time::timeout(Duration::from_secs(4), arrived.notified())
        .await
        .unwrap();
    assert!(original.is_revoked());
    removing.abort();
    let _ = removing.await;
    assert_eq!(fs::read(&marker).unwrap(), b"original bytes");
    assert_eq!(drops.load(Ordering::SeqCst), 0);
    *latch.0.lock().unwrap() = true;
    latch.1.notify_all();
    until(|| f.core.managed_sources().owner_barriers().closing_count() == 0).await;
    f.core.accounts().owner_close_checkpoint(Arc::new(|_| {}));
    let rearmed = f
        .core
        .accounts()
        .storage_observation_for("owner")
        .await
        .unwrap();
    assert_ne!(original, rearmed);
    // The new Gate must share the old root's actual-work veto; a new generation
    // is not a completion certificate for the retained original request.
    assert!(matches!(
        f.core.accounts().remove("owner").await,
        Err(crate::runtime::RuntimeError::SourceInUse)
    ));
    assert!(f.core.accounts().get("owner").await.unwrap().is_some());
    assert_eq!(fs::read(&marker).unwrap(), b"original bytes");
    assert_eq!(f.count("account.stop"), 1);
    assert_eq!(drops.load(Ordering::SeqCst), 0);
    f.control("empty", json!({})).await;
    until(|| !original.original_work_in_use()).await;
    assert_eq!(drops.load(Ordering::SeqCst), 1);
    f.core.accounts().remove("owner").await.unwrap();
    assert!(f.core.accounts().get("owner").await.unwrap().is_none());
    assert!(!root.exists());
    f.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn queued_original_read_owns_root_veto_before_supervisor_dispatch_and_after_caller_loss() {
    let f = Fixture::new("valid").await;
    let origin = f.origin().await;
    let conn = origin.connection.upgrade().unwrap();
    let stale = origin.detached();
    let registry = conn.registry.upgrade().unwrap();
    let (commands, mut receive) = mpsc::channel(1);
    let original = registry
        .lock()
        .get_mut("fixture")
        .unwrap()
        .cmd
        .replace(commands);
    let (actual, drops) = job();
    let caller = f.begin(origin, actual, deadline());
    let command = tokio::time::timeout(Duration::from_secs(4), receive.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(&command, Command::ProfilePhotos(_)));
    caller.abort();
    let _ = caller.await;
    assert!(matches!(
        f.core.accounts().remove("owner").await,
        Err(crate::runtime::RuntimeError::SourceInUse)
    ));
    assert_eq!(drops.load(Ordering::SeqCst), 0);
    assert_eq!(f.count(METHOD), 0);
    let (rejected, rejected_drops) = job();
    assert!(
        f.core
            .host()
            .read_original_profile_photo(
                &stale,
                "2".into(),
                CancellationToken::new(),
                rejected,
                deadline()
            )
            .await
            .is_err()
    );
    assert_eq!(rejected_drops.load(Ordering::SeqCst), 1);
    assert!(matches!(
        receive.try_recv(),
        Err(mpsc::error::TryRecvError::Empty)
    ));
    drop(command); // It never reached Native; dropping the actual command settles it.
    until(|| !stale.storage().original_work_in_use()).await;
    assert_eq!(drops.load(Ordering::SeqCst), 1);
    registry.lock().get_mut("fixture").unwrap().cmd = original;
    f.core.accounts().remove("owner").await.unwrap();
    assert!(f.core.accounts().get("owner").await.unwrap().is_none());
    f.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn retained_original_root_veto_releases_only_after_owned_process_shutdown_and_actual_drain() {
    let f = Fixture::new("valid").await;
    let origin = f.origin().await;
    let registry = origin
        .connection
        .upgrade()
        .unwrap()
        .registry
        .upgrade()
        .unwrap();
    let original = origin.storage().clone();
    let (actual, drops) = job();
    let caller = f.begin(origin, actual, deadline());
    until(|| f.count(METHOD) == 1).await;
    f.control("unknown", json!({})).await;
    assert!(caller.await.unwrap().is_err());
    assert!(matches!(
        f.core.accounts().remove("owner").await,
        Err(crate::runtime::RuntimeError::SourceInUse)
    ));
    assert_eq!(drops.load(Ordering::SeqCst), 0);
    let host = f.core.host().clone();
    let shutdown = tokio::spawn(async move { host.shutdown().await });
    until(|| f.count("shutdown") == 1).await;
    shutdown.abort();
    let _ = shutdown.await;
    // The queued shutdown owns its actual process/writer/reader drain even
    // after its external waiter disappears. No original late read frame exists.
    until(|| !original.original_work_in_use()).await;
    assert_eq!(drops.load(Ordering::SeqCst), 1);
    until(|| {
        registry
            .lock()
            .get("fixture")
            .is_some_and(|entry| entry.cmd.is_none())
    })
    .await;
    f.core.accounts().remove("owner").await.unwrap();
    assert!(f.core.accounts().get("owner").await.unwrap().is_none());
    f.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn admission_deadline_cannot_renew_and_metadata_authority_does_not_hold_a_job_or_expire_a_view()
 {
    let f = Fixture::new("valid").await;
    let origin = f.origin().await;
    let (actual, drops) = job();
    let expires = Instant::now() + Duration::from_secs(1);
    let caller = f.begin(origin, actual, expires);
    until(|| f.count(METHOD) == 1).await;
    f.control("valid", json!({})).await;
    let result = caller.await.unwrap().unwrap();
    assert!(result.expires_at() <= expires);
    let authority = result.authority();
    tokio::time::sleep_until(tokio::time::Instant::from_std(expires)).await;
    assert!(!result.is_current());
    assert!(authority.is_current());
    drop(result);
    until(|| drops.load(Ordering::SeqCst) == 1).await;
    assert!(authority.is_current());
    f.core.shutdown().await;
    assert!(!authority.is_current());
}
