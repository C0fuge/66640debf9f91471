//! Synthetic real Core/Host/writer/reader regressions. Run only in isolated CI.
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
            include_bytes!("own_profile_peer.py"),
        )
        .unwrap();
        fs::write(plugin.join("plugin.json"),json!({"id":"fixture","name":"Synthetic","version":"0.0.1","api_version":"1.12.0","entry":["python3","-I","./peer.py"],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
        let mut config = CoreConfig::new(dir.path(), Arc::new(MemorySecretStore::new()));
        config.autostart = false;
        config.host.plugin_log_dir = None;
        config.host.shutdown_grace = Duration::from_millis(100);
        config.host.exit_grace = Duration::from_millis(100);
        config
            .host
            .env
            .insert("CH_TEST_OWN_PROFILE_MODE".into(), mode.into());
        config.host.env.insert(
            "CH_TEST_OWN_PROFILE_LOG".into(),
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
        tokio::time::timeout(Duration::from_secs(4), async {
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
    async fn origin(&self) -> OwnProfileOrigin {
        self.core
            .host()
            .capture_own_profile_origin(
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
            .map(|l| serde_json::from_str(l).unwrap())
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
            .iter()
            .rev()
            .find(|v| v["method"] == method)
            .unwrap()["id"]
            .as_i64()
            .unwrap()
    }
    async fn control(&self, action: &str, extra: Value) {
        let mut params = json!({"account_id":"fixture-control","chat_id":"-42","fixture_own_profile_control":true,"action":action});
        params
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        self.core
            .host()
            .call_raw("fixture", "chats.get", params, None)
            .await
            .unwrap();
    }
    async fn read(&self, origin: &OwnProfileOrigin, actual: OwnProfileWorkOwner) -> OwnProfileRead {
        self.core
            .host()
            .read_original_own_profile(origin, CancellationToken::new(), actual, deadline())
            .await
            .unwrap()
    }
    fn begin_read(
        &self,
        origin: OwnProfileOrigin,
        actual: OwnProfileWorkOwner,
    ) -> tokio::task::JoinHandle<Result<OwnProfileRead, HostError>> {
        let core = self.core.clone();
        tokio::spawn(async move {
            core.host()
                .read_original_own_profile(&origin, CancellationToken::new(), actual, deadline())
                .await
        })
    }
    async fn update(&self) -> OwnProfileUpdate {
        let origin = self.origin().await;
        let read = self.read(&origin, Arc::new(())).await;
        let (_, review) = read.into_parts();
        self.core
            .host()
            .review_original_own_profile_update(review, patch())
            .unwrap()
    }
    fn begin_final(
        &self,
        update: OwnProfileUpdate,
        actual: OwnProfileWorkOwner,
    ) -> tokio::task::JoinHandle<Result<OwnProfileOutcome, HostError>> {
        let core = self.core.clone();
        tokio::spawn(async move {
            core.host()
                .update_original_own_profile(update, CancellationToken::new(), actual)
                .await
        })
    }
}
fn patch() -> OwnProfilePatch {
    OwnProfilePatch {
        first_name: Some("Changed".into()),
        last_name: Some(String::new()),
        bio: Some(String::new()),
    }
}
fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(60)
}
async fn until(mut check: impl FnMut() -> bool) {
    tokio::time::timeout(Duration::from_secs(8), async {
        while !check() {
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
fn job() -> (OwnProfileWorkOwner, Arc<AtomicUsize>) {
    let drops = Arc::new(AtomicUsize::new(0));
    (Arc::new(Actual(drops.clone())), drops)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn original_read_local_review_and_final_ack_keep_actual_work_and_known_fields_separate() {
    let f = Fixture::new("valid").await;
    let origin = f.origin().await;
    let (actual, drops) = job();
    let read = f.read(&origin, actual).await;
    assert!(read.can_edit());
    assert_eq!(read.fields().unwrap().bio, "Bio");
    assert!(
        read.profile().ext.as_ref().unwrap()["telegram"]
            .get("profile_update")
            .is_none()
    );
    assert_eq!(drops.load(Ordering::SeqCst), 0);
    let expires = read.expires_at();
    let (_, review) = read.into_parts();
    until(|| drops.load(Ordering::SeqCst) == 1).await;
    assert!(!origin.storage().original_work_in_use());
    let update = f
        .core
        .host()
        .review_original_own_profile_update(review, patch())
        .unwrap();
    assert_eq!(update.expires_at(), expires);
    assert_eq!(update.before().first_name, "Original");
    assert_eq!(update.after().bio, "");
    assert_eq!(
        f.count("profile.update"),
        0,
        "Review performs no network work"
    );
    let (actual, drops) = job();
    let caller = f.begin_final(update, actual);
    until(|| f.count("profile.update") == 1).await;
    let id = f.last_id("profile.update");
    let request = f.trace().into_iter().find(|v| v["id"] == id).unwrap();
    assert_eq!(request["params"]["first_name"], "Changed");
    assert_eq!(request["params"]["last_name"], "");
    assert_eq!(request["params"]["bio"], "");
    f.control("valid", json!({"request_id":id})).await;
    let outcome = caller.await.unwrap().unwrap();
    let OwnProfileOutcome::Acknowledged(ack) = &outcome else {
        panic!("genuine ACK")
    };
    assert!(ack.is_current());
    assert_eq!(ack.profile().user_id, "1");
    assert_eq!(ack.profile().bio, None);
    assert_eq!(drops.load(Ordering::SeqCst), 0);
    drop(outcome);
    until(|| drops.load(Ordering::SeqCst) == 1).await;
    assert_eq!(f.count("profile.update"), 1);
    f.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn false_metadata_is_safe_readonly_and_ordinary_getter_cannot_export_authority() {
    for mode in ["valid", "readonly"] {
        let f = Fixture::new(mode).await;
        let origin = f.origin().await;
        let generic = f
            .core
            .host()
            .call_raw(
                "fixture",
                "profile.get",
                json!({"account_id":"owner"}),
                None,
            )
            .await
            .unwrap();
        assert!(
            generic["profile"]["ext"]["telegram"]
                .get("profile_update")
                .is_none()
        );
        let read = f.read(&origin, Arc::new(())).await;
        assert_eq!(read.can_edit(), mode == "valid");
        let (_, review) = read.into_parts();
        if mode == "readonly" {
            assert!(review.fields().is_none());
            assert!(
                f.core
                    .host()
                    .review_original_own_profile_update(review, patch())
                    .is_err()
            );
        }
        f.core.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn exact_declarations_raw_bypass_and_noop_cannot_dispatch_mutation() {
    for mode in ["bool_cap", "extra_cap", "old_api"] {
        let f = Fixture::new(mode).await;
        assert!(
            f.core
                .host()
                .capture_own_profile_origin(
                    f.core
                        .accounts()
                        .storage_observation_for("owner")
                        .await
                        .unwrap()
                )
                .await
                .is_err()
        );
        assert_eq!(f.count("profile.get"), 0);
        f.core.shutdown().await;
    }
    let f = Fixture::new("valid").await;
    let origin = f.origin().await;
    let read = f.read(&origin, Arc::new(())).await;
    let (_, review) = read.into_parts();
    assert!(
        f.core
            .host()
            .review_original_own_profile_update(review, OwnProfilePatch::default())
            .is_err()
    );
    for params in [
        json!({"account_id":"owner","first_name":"Changed"}),
        json!({"account_id":"owner","review":{"proof_id":"a".repeat(64),"read_id":7},"bio":""}),
    ] {
        assert_eq!(
            f.core
                .host()
                .call_raw("fixture", "profile.update", params, None)
                .await
                .unwrap_err()
                .error_code(),
            Some(ErrorCode::NotSupported)
        );
    }
    assert_eq!(f.count("profile.update"), 0);
    f.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn exact_refusal_is_sealed_but_unmarked_and_malformed_results_retain_original_work() {
    for action in ["refused", "server_refused"] {
        let f = Fixture::new("valid").await;
        let update = f.update().await;
        let (actual, drops) = job();
        let caller = f.begin_final(update, actual);
        until(|| f.count("profile.update") == 1).await;
        f.control(action, json!({"request_id":f.last_id("profile.update")}))
            .await;
        let outcome = caller.await.unwrap().unwrap();
        let OwnProfileOutcome::Refused(refused) = &outcome else {
            panic!("sealed refusal")
        };
        assert_eq!(
            refused.phase(),
            if action == "refused" {
                "before_remote"
            } else {
                "server_refused"
            }
        );
        assert_eq!(drops.load(Ordering::SeqCst), 0);
        drop(outcome);
        until(|| drops.load(Ordering::SeqCst) == 1).await;
        f.core.shutdown().await;
    }
    for action in [
        "unmarked",
        "wrong_pair",
        "unknown_code",
        "wrong_tuple",
        "wrong_self",
        "wrong_fields",
        "duplicate",
        "alias",
        "nested_duplicate",
        "mixed",
    ] {
        let f = Fixture::new("valid").await;
        let update = f.update().await;
        let (actual, drops) = job();
        let caller = f.begin_final(update, actual);
        until(|| f.count("profile.update") == 1).await;
        let id = f.last_id("profile.update");
        f.control(action, json!({"request_id":id})).await;
        assert!(caller.await.unwrap().is_err(), "{action}");
        assert_eq!(drops.load(Ordering::SeqCst), 0, "{action}");
        assert_eq!(f.count("profile.update"), 1);
        f.control("valid", json!({"request_id":id})).await;
        until(|| drops.load(Ordering::SeqCst) == 1).await;
        f.core.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn original_read_id_and_nonce_reuse_revoke_metadata_before_any_final_publication() {
    let f = Fixture::new("valid").await;
    let origin = f.origin().await;
    let read = f.read(&origin, Arc::new(())).await;
    let id = f.last_id("profile.get");
    let (_, review) = read.into_parts();
    assert!(review.can_edit());
    f.control("old_alias", json!({"request_id":id})).await;
    assert!(!review.can_edit());
    assert!(
        f.core
            .host()
            .review_original_own_profile_update(review, patch())
            .is_err()
    );
    assert_eq!(f.count("profile.update"), 0);
    f.core.shutdown().await;
    let f = Fixture::new("proof_reuse").await;
    let origin = f.origin().await;
    let first = f.read(&origin, Arc::new(())).await;
    let (_, first) = first.into_parts();
    assert!(
        f.core
            .host()
            .read_original_own_profile(&origin, CancellationToken::new(), Arc::new(()), deadline())
            .await
            .is_err()
    );
    assert!(first.lineage.collision.is_cancelled());
    assert_eq!(f.count("profile.update"), 0);
    f.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn user_admission_self_and_capability_aba_permanently_veto_original_review() {
    for mode in ["external_action", "self", "capability"] {
        let f = Fixture::new("valid").await;
        let origin = f.origin().await;
        let read = f.read(&origin, Arc::new(())).await;
        let (_, review) = read.into_parts();
        let conn = origin.connection.upgrade().unwrap();
        let registry = conn.registry.upgrade().unwrap();
        match mode {
            "external_action" => {
                let _ = f
                    .core
                    .host()
                    .call_raw(
                        "fixture",
                        "blocked.set",
                        json!({"account_id":"owner","user_id":"2","blocked":true}),
                        None,
                    )
                    .await;
            }
            "self" => {
                let old = f
                    .core
                    .host()
                    .account("fixture", "owner")
                    .unwrap()
                    .me
                    .unwrap();
                let mut other = old.clone();
                other.id = "2".into();
                registry.update_account("fixture", "owner", |row| row.info.me = Some(other));
                registry.update_account("fixture", "owner", |row| row.info.me = Some(old));
            }
            _ => {
                let old = registry.plugin_state("fixture").unwrap();
                let mut other = old.clone();
                if let PluginState::Running { capabilities, .. } = &mut other {
                    let mut caps = (**capabilities).clone();
                    caps.0.remove("profile.edit");
                    *capabilities = Arc::new(caps);
                }
                registry.set_plugin_state("fixture", other);
                registry.set_plugin_state("fixture", old);
            }
        }
        assert!(!review.can_edit(), "{mode}");
        assert!(
            f.core
                .host()
                .review_original_own_profile_update(review, patch())
                .is_err()
        );
        assert_eq!(f.count("profile.update"), 0);
        f.core.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn four_unknown_final_jobs_hold_same_slots_until_original_process_drain() {
    let f = Fixture::new("valid").await;
    let mut held = Vec::new();
    for n in 1..=4 {
        let update = f.update().await;
        let (actual, drops) = job();
        let caller = f.begin_final(update, actual);
        until(|| f.count("profile.update") == n).await;
        f.control(
            "unmarked",
            json!({"request_id":f.last_id("profile.update")}),
        )
        .await;
        assert!(caller.await.unwrap().is_err());
        assert_eq!(drops.load(Ordering::SeqCst), 0);
        held.push(drops);
    }
    let origin = f.origin().await;
    let before = f.count("profile.get");
    let (actual, rejected) = job();
    assert!(
        f.core
            .host()
            .read_original_own_profile(&origin, CancellationToken::new(), actual, deadline())
            .await
            .is_err()
    );
    assert_eq!(f.count("profile.get"), before);
    until(|| rejected.load(Ordering::SeqCst) == 1).await;
    f.core.host().restart_plugin("fixture").await.unwrap();
    until(|| held.iter().all(|d| d.load(Ordering::SeqCst) == 1)).await;
    f.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn lost_caller_and_eof_never_release_original_work_before_owned_process_drain() {
    for eof in [false, true] {
        let f = Fixture::new("valid").await;
        let update = f.update().await;
        let conn = update.origin().connection.upgrade().unwrap();
        let (actual, drops) = job();
        let caller = f.begin_final(update, actual);
        until(|| f.count("profile.update") == 1).await;
        if eof {
            let core = f.core.clone();
            let closing = tokio::spawn(async move {
                let _=core.host().call_raw("fixture","chats.get",json!({"account_id":"fixture-control","chat_id":"-42","fixture_own_profile_control":true,"action":"eof"}),None).await;
            });
            until(|| f.trace().iter().any(|v| v["params"]["action"] == "eof")).await;
            assert!(caller.await.unwrap().is_err());
            closing.abort();
            let _ = closing.await;
        } else {
            caller.abort();
            let _ = caller.await;
        }
        // A genuine process exit plus owned drain may already have completed;
        // EOF itself cannot release an original record which is still retained.
        if !conn.own_profiles().is_empty() {
            assert_eq!(drops.load(Ordering::SeqCst), 0);
        }
        let host = f.core.host().clone();
        let shutdown = tokio::spawn(async move { host.shutdown().await });
        if eof {
            shutdown.await.unwrap();
        } else {
            until(|| f.count("shutdown") == 1).await;
            shutdown.abort();
            let _ = shutdown.await;
        }
        until(|| drops.load(Ordering::SeqCst) == 1).await;
        f.core.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn original_root_veto_survives_remove_rearm_and_late_frame_settlement() {
    let f = Fixture::new("valid").await;
    let update = f.update().await;
    let observed = update.origin().storage().clone();
    let root = f
        .core
        .host()
        .config()
        .cache_dir("owner")
        .parent()
        .unwrap()
        .to_owned();
    let marker = root.join("keep-own-work");
    fs::write(&marker, b"original bytes").unwrap();
    let (actual, drops) = job();
    let caller = f.begin_final(update, actual);
    until(|| f.count("profile.update") == 1).await;
    let id = f.last_id("profile.update");
    f.control("unmarked", json!({"request_id":id})).await;
    assert!(caller.await.unwrap().is_err());
    use std::sync::Condvar;
    // Logical stop is not original reader/writer closure.
    f.core
        .host()
        .stop_account("fixture", "owner")
        .await
        .unwrap();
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
    assert_ne!(observed, rearmed);
    assert!(matches!(
        f.core.accounts().remove("owner").await,
        Err(crate::runtime::RuntimeError::SourceInUse)
    ));
    assert!(f.core.accounts().get("owner").await.unwrap().is_some());
    assert_eq!(fs::read(&marker).unwrap(), b"original bytes");
    assert_eq!(drops.load(Ordering::SeqCst), 0);
    assert!(observed.is_revoked());
    assert!(observed.original_work_in_use());
    f.control("valid", json!({"request_id":id})).await;
    until(|| drops.load(Ordering::SeqCst) == 1).await;
    f.core.accounts().remove("owner").await.unwrap();
    assert!(f.core.accounts().get("owner").await.unwrap().is_none());
    assert!(!root.exists());
    f.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn original_deadline_never_renews_and_expired_read_cannot_reach_native() {
    let f = Fixture::new("valid").await;
    let origin = f.origin().await;
    let (actual, drops) = job();
    assert!(
        f.core
            .host()
            .read_original_own_profile(
                &origin,
                CancellationToken::new(),
                actual,
                Instant::now() - Duration::from_secs(1)
            )
            .await
            .is_err()
    );
    until(|| drops.load(Ordering::SeqCst) == 1).await;
    assert_eq!(f.count("profile.get"), 0);
    let read = f.read(&origin, Arc::new(())).await;
    let deadline = read.expires_at();
    let (_, review) = read.into_parts();
    let mut update = f
        .core
        .host()
        .review_original_own_profile_update(review, patch())
        .unwrap();
    assert_eq!(update.expires_at(), deadline);
    update.review.deadline = Instant::now() - Duration::from_secs(1);
    assert!(
        f.core
            .host()
            .update_original_own_profile(update, CancellationToken::new(), Arc::new(()))
            .await
            .is_err()
    );
    assert_eq!(f.count("profile.update"), 0);
    f.core.shutdown().await;
}

fn read_frame(id: i64) -> Value {
    json!({"jsonrpc":"2.0","id":id,"result":{"profile":{"user_id":"1","display_name":"Original","first_name":"Original","last_name":"Last","bio":"Bio","ext":{"telegram":{"profile_update":{"version":1,"can_edit":true,"proof_id":format!("{id:064x}"),"read_id":id,"fields":{"first_name":"Original","last_name":"Last","bio":"Bio"}}}}}}})
}
struct OriginalWrite {
    record: Arc<Record>,
    reply: oneshot::Receiver<Result<Output, HostError>>,
    actual: OwnProfileWorkOwner,
    drops: Arc<AtomicUsize>,
    frame: Vec<u8>,
}
fn original_write(origin: &OwnProfileOrigin) -> OriginalWrite {
    let conn = origin.connection.upgrade().unwrap();
    let id = NEXT_REQUEST_ID.fetch_add(1, Ordering::Relaxed);
    let expires = deadline();
    let (actual, drops) = job();
    let actual = origin.storage().retain_original_work(actual).unwrap();
    let (reply, receive) = oneshot::channel();
    let record = Arc::new(Record {
        connection: conn.clone(),
        id,
        method: METHODS[0],
        cancel: CancellationToken::new(),
        deadline: expires,
        finished: CancellationToken::new(),
        published: AtomicBool::new(false),
        publication: Mutex::new(()),
        retained: AtomicBool::new(false),
        work: Mutex::new(Work {
            input: Some(Input::read(
                origin,
                expires,
                conn.registry
                    .upgrade()
                    .unwrap()
                    .own_profile_admissions
                    .revoke(origin.plugin(), Some(origin.account_id())),
            )),
            actual: Some(actual.clone()),
            reply: Some(reply),
        }),
    });
    let (pending_tx, _) = oneshot::channel();
    conn.own_profiles().insert(id, record.clone());
    conn.pending().insert(
        id,
        Pending {
            owner: PendingOwner::default(),
            kind: PendingKind::OwnProfile(record.clone()),
            method: METHODS[0],
            deadline: expires,
            timeout: Duration::from_secs(60),
            reply: pending_tx,
            _done: None,
        },
    );
    let frame = encode(&Request::new(id, METHODS[0], json!({"account_id":"owner"}))).unwrap();
    OriginalWrite {
        record,
        reply: receive,
        actual,
        drops,
        frame,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn actual_framed_reply_between_positive_bytes_and_publication_waits_for_original_writer() {
    use std::{
        pin::Pin,
        sync::Condvar,
        task::{Context, Poll},
    };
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
        fn poll_write(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            bytes: &[u8],
        ) -> Poll<std::io::Result<usize>> {
            let result = Pin::new(&mut self.inner).poll_write(cx, bytes);
            if matches!(result, Poll::Ready(Ok(n)) if n > 0)
                && let Some(entered) = self.entered.take()
            {
                let _ = entered.send(());
                let (lock, wake) = &*self.release;
                let mut released = lock.lock().unwrap();
                while !*released {
                    released = wake.wait(released).unwrap();
                }
            }
            result
        }
        fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            Pin::new(&mut self.inner).poll_flush(cx)
        }
        fn poll_shutdown(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
        ) -> Poll<std::io::Result<()>> {
            Pin::new(&mut self.inner).poll_shutdown(cx)
        }
    }
    let f = Fixture::new("valid").await;
    let origin = f.origin().await;
    let OriginalWrite {
        record,
        reply,
        actual,
        drops,
        frame,
    } = original_write(&origin);
    let (host, peer) = tokio::io::duplex(8192);
    let (host_read, host_write) = tokio::io::split(host);
    let (peer_read, mut peer_write) = tokio::io::split(peer);
    let id = record.id;
    let peer = tokio::spawn(async move {
        let mut line = String::new();
        assert!(
            BufReader::new(peer_read)
                .read_line(&mut line)
                .await
                .unwrap()
                > 0
        );
        let request: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(request["id"], id);
        assert_eq!(request["method"], METHODS[0]);
        let response = format!("{}\n", read_frame(id));
        peer_write.write_all(response.as_bytes()).await.unwrap();
    });
    let conn = record.connection.clone();
    let (reader_entered, reader_arrived) = oneshot::channel();
    let reader = tokio::spawn(async move {
        let entered = Mutex::new(Some(reader_entered));
        let mut frames = super::super::FrameReader::new(host_read);
        frames
            .next_checked(|raw| {
                if let Some(entered) = entered.lock().unwrap().take() {
                    let _ = entered.send(());
                }
                assert!(observe_response(&conn, raw));
                Some(super::super::Frame::Invalid {
                    id: None,
                    reason: "original profile response handled".into(),
                })
            })
            .await
            .unwrap()
    });
    let (entered, reached) = oneshot::channel();
    let release = Release(Arc::new((Mutex::new(false), Condvar::new())));
    let (send, receive) = mpsc::channel(1);
    assert!(
        send.try_send(Out::OwnedFrame(frame, actual, record.clone()))
            .is_ok()
    );
    drop(send);
    let writer_runtime = tokio::runtime::Handle::current();
    let writer_release = release.0.clone();
    // This wrapper deliberately blocks inside poll_write after waking the real
    // duplex peer. Do not trap that peer in a blocked runtime worker's local
    // scheduling slot: keep the actual writer on a blocking thread instead.
    let writer = tokio::task::spawn_blocking(move || {
        writer_runtime.block_on(super::super::writer_loop(
            AfterBytes {
                inner: host_write,
                entered: Some(entered),
                release: writer_release,
            },
            receive,
        ))
    });
    tokio::time::timeout(Duration::from_secs(4), reached)
        .await
        .unwrap()
        .unwrap();
    assert!(!record.published.load(Ordering::Acquire));
    // This fails deterministically if writer_loop loses the gate: actual bytes
    // have been accepted but published() cannot have run before release.
    assert!(matches!(
        record.publication.try_lock(),
        Err(std::sync::TryLockError::WouldBlock)
    ));
    tokio::time::timeout(Duration::from_secs(4), reader_arrived)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(drops.load(Ordering::SeqCst), 0);
    drop(release);
    assert!(writer.await.unwrap().is_none());
    peer.await.unwrap();
    assert!(matches!(
        reader.await.unwrap(),
        Some(super::super::Frame::Invalid { .. })
    ));
    let Output::Read(read) = reply.await.unwrap().unwrap() else {
        panic!("original read result")
    };
    assert!(read.is_current());
    assert!(read.can_edit());
    assert_eq!(drops.load(Ordering::SeqCst), 0);
    drop(read);
    until(|| drops.load(Ordering::SeqCst) == 1).await;
    f.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pending_zero_byte_poll_releases_publication_gate_and_cannot_accept_early_reply() {
    use std::{
        future::Future,
        pin::Pin,
        task::{Context, Poll},
    };
    struct PendingWrite {
        entered: Option<oneshot::Sender<()>>,
        release: oneshot::Receiver<()>,
        bytes: Arc<AtomicUsize>,
    }
    impl tokio::io::AsyncWrite for PendingWrite {
        fn poll_write(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            bytes: &[u8],
        ) -> Poll<std::io::Result<usize>> {
            match Pin::new(&mut self.release).poll(cx) {
                Poll::Pending => {
                    if let Some(entered) = self.entered.take() {
                        let _ = entered.send(());
                    }
                    Poll::Pending
                }
                Poll::Ready(_) => {
                    self.bytes.fetch_add(bytes.len(), Ordering::SeqCst);
                    Poll::Ready(Ok(bytes.len()))
                }
            }
        }
        fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            Poll::Ready(Ok(()))
        }
        fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            Poll::Ready(Ok(()))
        }
    }
    for (malformed, caller_lost) in [(false, false), (true, false), (false, true)] {
        let f = Fixture::new("valid").await;
        let origin = f.origin().await;
        let OriginalWrite {
            record,
            reply,
            actual,
            drops,
            frame,
        } = original_write(&origin);
        let mut reply = Some(reply);
        let (entered, reached) = oneshot::channel();
        let (release, release_rx) = oneshot::channel();
        let bytes = Arc::new(AtomicUsize::new(0));
        let (send, receive) = mpsc::channel(1);
        assert!(
            send.try_send(Out::OwnedFrame(frame, actual, record.clone()))
                .is_ok()
        );
        drop(send);
        let writer = tokio::spawn(super::super::writer_loop(
            PendingWrite {
                entered: Some(entered),
                release: release_rx,
                bytes: bytes.clone(),
            },
            receive,
        ));
        tokio::time::timeout(Duration::from_secs(4), reached)
            .await
            .unwrap()
            .unwrap();
        // Observe after the poll_fn has returned Pending and dropped its guard.
        until(|| record.publication.try_lock().is_ok()).await;
        assert!(!record.published.load(Ordering::Acquire));
        assert_eq!(bytes.load(Ordering::SeqCst), 0);
        if caller_lost {
            drop(reply.take());
            record.cancel.cancel();
        }
        let raw = if malformed {
            json!({"jsonrpc":"2.0","id":record.id,"result":{"profile":{},"extra":true}})
        } else {
            read_frame(record.id)
        };
        assert!(observe_response(
            &record.connection,
            raw.to_string().as_bytes()
        ));
        if let Some(reply) = reply.take() {
            assert!(reply.await.unwrap().is_err());
        }
        assert!(record.retained.load(Ordering::Acquire));
        assert_eq!(drops.load(Ordering::SeqCst), 0);
        release.send(()).unwrap();
        assert!(writer.await.unwrap().is_none());
        assert_eq!(
            bytes.load(Ordering::SeqCst),
            0,
            "canceled zero-byte poll must not write on wake"
        );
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
        method: METHODS[0],
        cancel: CancellationToken::new(),
        deadline: expires,
        finished: CancellationToken::new(),
        published: AtomicBool::new(false),
        publication: Mutex::new(()),
        retained: AtomicBool::new(false),
        work: Mutex::new(Work {
            input: Some(Input::read(
                &origin,
                expires,
                conn.registry
                    .upgrade()
                    .unwrap()
                    .own_profile_admissions
                    .revoke(origin.plugin(), Some(origin.account_id())),
            )),
            actual: Some(actual.clone()),
            reply: Some(reply),
        }),
    });
    let (pending_tx, _) = oneshot::channel();
    conn.own_profiles().insert(id, record.clone());
    conn.pending().insert(
        id,
        Pending {
            owner: PendingOwner::default(),
            kind: PendingKind::OwnProfile(record.clone()),
            method: METHODS[0],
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
    let frame = encode(&Request::new(id, METHODS[0], json!({"account_id":"owner"}))).unwrap();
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
    assert!(
        writes.load(Ordering::SeqCst) > 1,
        "actual writer must complete partial writes before flush"
    );
    assert!(record.published.load(Ordering::Acquire));
    let raw = read_frame(id).to_string();
    assert!(observe_response(&conn, raw.as_bytes()));
    let Output::Read(read) = receive_reply.await.unwrap().unwrap() else {
        panic!("original read result")
    };
    assert!(read.can_edit());
    // Force the stale watchdog branch after settlement has claimed input. A
    // selected tick must not revoke the read's original cancellation token.
    // The real partial writer still holds exactly the original owner at flush.
    record.retain();
    assert!(!record.cancel.is_cancelled());
    assert!(read.is_current());
    assert!(read.can_edit());
    drop(read);
    assert!(conn.own_profiles().is_empty());
    assert_eq!(drops.load(Ordering::SeqCst), 0);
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn queued_own_profile_read_owns_root_veto_before_dispatch_and_after_caller_loss() {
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
    let caller = f.begin_read(origin, actual);
    let command = tokio::time::timeout(Duration::from_secs(4), receive.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(&command, Command::OwnProfile(_)));
    caller.abort();
    let _ = caller.await;
    assert!(matches!(
        f.core.accounts().remove("owner").await,
        Err(crate::runtime::RuntimeError::SourceInUse)
    ));
    assert_eq!(drops.load(Ordering::SeqCst), 0);
    assert_eq!(f.count("profile.get"), 0);
    let (rejected, rejected_drops) = job();
    assert!(
        f.core
            .host()
            .read_original_own_profile(&stale, CancellationToken::new(), rejected, deadline())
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

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn duplicate_alias_candidates_revoke_both_actual_own_and_photo_records_before_serde() {
    let f = Fixture::new("hold_reads").await;
    let origin = f.origin().await;
    let (own, own_drops) = job();
    let own_call = f.begin_read(origin, own);
    until(|| f.count("profile.get") == 1).await;
    let own_id = f.last_id("profile.get");
    let photo_origin = f
        .core
        .host()
        .capture_profile_photo_origin(
            f.core
                .accounts()
                .storage_observation_for("owner")
                .await
                .unwrap(),
        )
        .await
        .unwrap();
    let (photo, photo_drops) = job();
    let core = f.core.clone();
    let photo_call = tokio::spawn(async move {
        core.host()
            .read_original_profile_photo(
                &photo_origin,
                "2".into(),
                CancellationToken::new(),
                photo,
                deadline(),
            )
            .await
    });
    until(|| f.count("profile.photos") == 1).await;
    let photo_id = f.last_id("profile.photos");
    f.control("cross", json!({"first":own_id,"second":photo_id}))
        .await;
    assert!(own_call.await.unwrap().is_err());
    assert!(photo_call.await.unwrap().is_err());
    assert_eq!(own_drops.load(Ordering::SeqCst), 0);
    assert_eq!(photo_drops.load(Ordering::SeqCst), 0);
    f.control("valid", json!({"request_id":own_id})).await;
    f.control("valid", json!({"request_id":photo_id})).await;
    until(|| own_drops.load(Ordering::SeqCst) == 1 && photo_drops.load(Ordering::SeqCst) == 1)
        .await;
    f.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn malformed_original_read_never_projects_a_read_or_releases_actual_work() {
    for action in [
        "read_wrong_self",
        "read_wrong_id",
        "read_contradiction",
        "read_missing",
        "read_false_bad",
        "duplicate",
        "alias",
        "nested_duplicate",
        "mixed",
    ] {
        let f = Fixture::new("hold_reads").await;
        let origin = f.origin().await;
        let (actual, drops) = job();
        let caller = f.begin_read(origin, actual);
        until(|| f.count("profile.get") == 1).await;
        let id = f.last_id("profile.get");
        f.control(action, json!({"request_id":id})).await;
        assert!(caller.await.unwrap().is_err(), "{action}");
        assert_eq!(drops.load(Ordering::SeqCst), 0, "{action}");
        f.control("valid", json!({"request_id":id})).await;
        until(|| drops.load(Ordering::SeqCst) == 1).await;
        assert_eq!(f.count("profile.update"), 0);
        f.core.shutdown().await;
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn foreign_final_id_cannot_adopt_an_equal_native_tuple_or_settle_original_work() {
    let f = Fixture::new("valid").await;
    let update = f.update().await;
    let (actual, drops) = job();
    let caller = f.begin_final(update, actual);
    until(|| f.count("profile.update") == 1).await;
    let id = f.last_id("profile.update");
    f.control("foreign_id", json!({"request_id":id})).await;
    assert!(!caller.is_finished());
    assert_eq!(drops.load(Ordering::SeqCst), 0);
    f.control("valid", json!({"request_id":id})).await;
    let result = caller.await.unwrap().unwrap();
    assert!(matches!(result, OwnProfileOutcome::Acknowledged(_)));
    drop(result);
    until(|| drops.load(Ordering::SeqCst) == 1).await;
    f.core.shutdown().await;
}
