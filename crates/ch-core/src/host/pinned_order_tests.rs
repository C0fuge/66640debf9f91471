//! Synthetic real Core/Host/writer/reader regressions. Run only in isolated CI.
use super::*;
use crate::{
    host::{HostConfig, MemorySecretStore},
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
        Self::with_host_config(mode, |_| {}).await
    }
    async fn with_host_config(mode: &str, configure: impl FnOnce(&mut HostConfig)) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let plugin = dir.path().join("plugins/fixture");
        fs::create_dir_all(&plugin).unwrap();
        fs::write(
            plugin.join("peer.py"),
            include_bytes!("pinned_order_peer.py"),
        )
        .unwrap();
        fs::write(plugin.join("plugin.json"),json!({"id":"fixture","name":"Synthetic","version":"0.0.1","api_version":"1.14.0","entry":["python3","-I","./peer.py"],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
        let mut config = CoreConfig::new(dir.path(), Arc::new(MemorySecretStore::new()));
        config.autostart = false;
        config.host.plugin_log_dir = None;
        config.host.shutdown_grace = Duration::from_millis(100);
        config.host.exit_grace = Duration::from_millis(100);
        configure(&mut config.host);
        config
            .host
            .env
            .insert("CH_TEST_PINNED_ORDER_MODE".into(), mode.into());
        config.host.env.insert(
            "CH_TEST_PINNED_ORDER_LOG".into(),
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
    async fn origin(&self) -> PinnedOrderOrigin {
        self.core
            .host()
            .capture_pinned_order_origin(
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
        let mut params = json!({"account_id":"fixture-control","chat_id":"-42","fixture_pinned_order_control":true,"action":action});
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
    async fn read(
        &self,
        origin: &PinnedOrderOrigin,
        actual: PinnedOrderWorkOwner,
    ) -> PinnedOrderRead {
        self.core
            .host()
            .read_original_pinned_order(origin, CancellationToken::new(), actual, deadline())
            .await
            .unwrap()
    }
    fn begin_read(
        &self,
        origin: PinnedOrderOrigin,
        actual: PinnedOrderWorkOwner,
    ) -> tokio::task::JoinHandle<Result<PinnedOrderRead, HostError>> {
        let core = self.core.clone();
        tokio::spawn(async move {
            core.host()
                .read_original_pinned_order(&origin, CancellationToken::new(), actual, deadline())
                .await
        })
    }
    async fn update(&self) -> PinnedOrderUpdate {
        let origin = self.origin().await;
        let read = self.read(&origin, Arc::new(())).await;
        let review = read.into_review();
        self.core
            .host()
            .review_original_pinned_order(review, order())
            .unwrap()
    }
    fn begin_final(
        &self,
        update: PinnedOrderUpdate,
        actual: PinnedOrderWorkOwner,
    ) -> tokio::task::JoinHandle<Result<PinnedOrderAck, HostError>> {
        let core = self.core.clone();
        tokio::spawn(async move {
            core.host()
                .reorder_original_pinned_chats(update, CancellationToken::new(), actual)
                .await
        })
    }
}
fn order() -> Vec<String> {
    vec![
        "-1000000000042".into(),
        "1".into(),
        "-42".into(),
        "2".into(),
    ]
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
fn job() -> (PinnedOrderWorkOwner, Arc<AtomicUsize>) {
    let drops = Arc::new(AtomicUsize::new(0));
    (Arc::new(Actual(drops.clone())), drops)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn original_mixed_roster_changed_complete_order_and_matching_ack_are_the_baseline() {
    let f = Fixture::new("valid").await;
    let origin = f.origin().await;
    let (actual, drops) = job();
    let read = f.read(&origin, actual).await;
    assert!(read.can_reorder());
    assert_eq!(
        read.items()
            .iter()
            .map(|i| i.chat_id.as_str())
            .collect::<Vec<_>>(),
        ["1", "2", "-42", "-1000000000042"]
    );
    let expires = read.expires_at();
    let review = read.into_review();
    until(|| drops.load(Ordering::SeqCst) == 1).await;
    assert!(!origin.storage().original_work_in_use());
    let update = f
        .core
        .host()
        .review_original_pinned_order(review, order())
        .unwrap();
    assert_eq!(update.expires_at(), expires);
    assert_eq!(update.order(), order());
    assert_eq!(f.count("chats.reorder_pinned"), 0);
    let (actual, drops) = job();
    let caller = f.begin_final(update, actual);
    until(|| f.count("chats.reorder_pinned") == 1).await;
    let id = f.last_id("chats.reorder_pinned");
    let request = f.trace().into_iter().find(|r| r["id"] == id).unwrap();
    assert_eq!(request["params"]["chat_ids"], json!(order()));
    assert!(request["params"]["folder_id"].is_null());
    assert_eq!(request["params"].as_object().unwrap().len(), 4);
    assert_eq!(
        request["params"]["review"]["read_id"],
        f.last_id("chats.preview_pinned_order")
    );
    f.control("valid", json!({"request_id":id})).await;
    let ack = caller.await.unwrap().unwrap();
    assert!(ack.is_current());
    assert_eq!(ack.origin().account_id(), "owner");
    assert_eq!(drops.load(Ordering::SeqCst), 0);
    drop(ack);
    until(|| drops.load(Ordering::SeqCst) == 1).await;
    assert_eq!(f.count("chats.reorder_pinned"), 1);
    assert_eq!(f.count("chats.set_flags"), 0);
    f.core.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn declarations_generic_bypass_and_incomplete_noop_orders_never_dispatch() {
    for mode in [
        "bool_cap",
        "extra_cap",
        "old_api",
        "preview_false",
        "force_true",
        "folder_archive",
    ] {
        let f = Fixture::new(mode).await;
        let storage = f
            .core
            .accounts()
            .storage_observation_for("owner")
            .await
            .unwrap();
        assert!(
            f.core
                .host()
                .capture_pinned_order_origin(storage)
                .await
                .is_err(),
            "{mode}"
        );
        assert_eq!(f.count("chats.preview_pinned_order"), 0);
        f.core.shutdown().await;
    }
    let f = Fixture::new("valid").await;
    for (method, params) in [
        (
            "chats.preview_pinned_order",
            json!({"account_id":"owner","folder_id":null}),
        ),
        (
            "chats.reorder_pinned",
            json!({"account_id":"owner","chat_ids":order(),"folder_id":null,"review":{"proof_id":"a".repeat(64),"read_id":1}}),
        ),
        (
            "chats.reorder_pinned",
            json!({"account_id":"owner","chat_ids":[]}),
        ),
    ] {
        assert!(
            f.core
                .host()
                .call_raw("fixture", method, params, None)
                .await
                .is_err()
        );
    }
    for ids in [
        vec![
            "1".into(),
            "2".into(),
            "-42".into(),
            "-1000000000042".into(),
        ],
        vec!["1".into(), "2".into()],
        vec![
            "1".into(),
            "1".into(),
            "-42".into(),
            "-1000000000042".into(),
        ],
        vec!["1".into(), "2".into(), "-42".into(), "3".into()],
    ] {
        let origin = f.origin().await;
        let review = f.read(&origin, Arc::new(())).await.into_review();
        assert!(
            f.core
                .host()
                .review_original_pinned_order(review, ids)
                .is_err()
        );
    }
    assert_eq!(f.count("chats.reorder_pinned"), 0);
    f.core.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn readonly_roster_has_no_authority_and_legacy_empty_remains_legacy() {
    let f = Fixture::new("readonly").await;
    let origin = f.origin().await;
    let read = f.read(&origin, Arc::new(())).await;
    assert!(!read.can_reorder());
    assert!(read.items().is_empty());
    assert!(
        f.core
            .host()
            .review_original_pinned_order(read.into_review(), order())
            .is_err()
    );
    f.core.shutdown().await;
    let f = Fixture::new("legacy").await;
    let result = f
        .core
        .host()
        .call_raw(
            "fixture",
            "chats.reorder_pinned",
            json!({"account_id":"owner","chat_ids":[],"folder_id":"custom","old_extra":true}),
            None,
        )
        .await
        .unwrap();
    assert_eq!(result, json!({}));
    f.core.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn malformed_final_empty_foreign_tuple_and_later_state_never_manufacture_ack() {
    for action in [
        "empty",
        "unmarked",
        "wrong_tuple",
        "duplicate",
        "nested_duplicate",
        "mixed",
        "false",
        "later_state",
    ] {
        let f = Fixture::new("valid").await;
        let update = f.update().await;
        let (actual, drops) = job();
        let caller = f.begin_final(update, actual);
        until(|| f.count("chats.reorder_pinned") == 1).await;
        let id = f.last_id("chats.reorder_pinned");
        f.control(action, json!({"request_id":id})).await;
        assert!(caller.await.unwrap().is_err(), "{action}");
        assert_eq!(drops.load(Ordering::SeqCst), 0, "{action}");
        f.control("valid", json!({"request_id":id})).await;
        until(|| drops.load(Ordering::SeqCst) == 1).await;
        assert_eq!(f.count("chats.reorder_pinned"), 1);
        f.core.shutdown().await;
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn original_read_id_and_nonce_reuse_revoke_metadata_before_any_final_publication() {
    let f = Fixture::new("valid").await;
    let origin = f.origin().await;
    let read = f.read(&origin, Arc::new(())).await;
    let id = f.last_id("chats.preview_pinned_order");
    let review = read.into_review();
    assert!(review.can_reorder());
    f.control("old_alias", json!({"request_id":id})).await;
    assert!(!review.can_reorder());
    assert!(
        f.core
            .host()
            .review_original_pinned_order(review, order())
            .is_err()
    );
    assert_eq!(f.count("chats.reorder_pinned"), 0);
    f.core.shutdown().await;
    let f = Fixture::new("proof_reuse").await;
    let origin = f.origin().await;
    let first = f.read(&origin, Arc::new(())).await;
    let first = first.into_review();
    assert!(
        f.core
            .host()
            .read_original_pinned_order(&origin, CancellationToken::new(), Arc::new(()), deadline())
            .await
            .is_err()
    );
    assert!(first.lineage.collision.is_cancelled());
    assert_eq!(f.count("chats.reorder_pinned"), 0);
    f.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn user_admission_self_and_capability_aba_permanently_veto_original_review() {
    for mode in ["external_action", "self", "capability"] {
        let f = Fixture::new("valid").await;
        let origin = f.origin().await;
        let read = f.read(&origin, Arc::new(())).await;
        let review = read.into_review();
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
                    caps.0.remove("chat.reorder_pinned");
                    *capabilities = Arc::new(caps);
                }
                registry.set_plugin_state("fixture", other);
                registry.set_plugin_state("fixture", old);
            }
        }
        assert!(!review.can_reorder(), "{mode}");
        assert!(
            f.core
                .host()
                .review_original_pinned_order(review, order())
                .is_err()
        );
        assert_eq!(f.count("chats.reorder_pinned"), 0);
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
        until(|| f.count("chats.reorder_pinned") == n).await;
        f.control(
            "unmarked",
            json!({"request_id":f.last_id("chats.reorder_pinned")}),
        )
        .await;
        assert!(caller.await.unwrap().is_err());
        assert_eq!(drops.load(Ordering::SeqCst), 0);
        held.push(drops);
    }
    let origin = f.origin().await;
    let before = f.count("chats.preview_pinned_order");
    let (actual, rejected) = job();
    assert!(
        f.core
            .host()
            .read_original_pinned_order(&origin, CancellationToken::new(), actual, deadline())
            .await
            .is_err()
    );
    assert_eq!(f.count("chats.preview_pinned_order"), before);
    until(|| rejected.load(Ordering::SeqCst) == 1).await;
    f.core.host().restart_plugin("fixture").await.unwrap();
    until(|| held.iter().all(|d| d.load(Ordering::SeqCst) == 1)).await;
    f.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn lost_caller_and_eof_never_release_original_work_before_owned_process_drain() {
    for eof in [false, true] {
        let f = if eof {
            // Longer than the bounded fixture checkpoint, so the Host cannot
            // automatically reap the child while the test checks ownership.
            Fixture::with_host_config("valid", |host| {
                host.exit_grace = Duration::from_secs(30);
                host.ping_interval = Duration::from_secs(60);
            })
            .await
        } else {
            Fixture::new("valid").await
        };
        let update = f.update().await;
        let conn = update.origin().connection.upgrade().unwrap();
        let (actual, drops) = job();
        let caller = f.begin_final(update, actual);
        until(|| f.count("chats.reorder_pinned") == 1).await;
        let id = f.last_id("chats.reorder_pinned");
        if eof {
            let gate = fs::File::create_new(f.dir.path().join("events.jsonl.eof")).unwrap();
            gate.lock().unwrap();
            let core = f.core.clone();
            let closing = tokio::spawn(async move {
                let _ = core.host().call_raw(
                    "fixture", "chats.get",
                    json!({"account_id":"fixture-control","chat_id":"-42","fixture_pinned_order_control":true,"action":"eof","hold_exit":true}),
                    None,
                ).await;
            });
            until(|| f.count("fixture.eof_draining") == 1).await;
            assert!(conn.pinned_orders().contains_key(&id));
            assert_eq!(drops.load(Ordering::SeqCst), 0);
            drop(gate);
            assert!(caller.await.unwrap().is_err());
            closing.abort();
            let _ = closing.await;
        } else {
            caller.abort();
            let _ = caller.await;
            assert!(conn.pinned_orders().contains_key(&id));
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
        until(|| !conn.pinned_orders().contains_key(&id) && drops.load(Ordering::SeqCst) == 1).await;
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
    until(|| f.count("chats.reorder_pinned") == 1).await;
    let id = f.last_id("chats.reorder_pinned");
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
            .read_original_pinned_order(
                &origin,
                CancellationToken::new(),
                actual,
                Instant::now() - Duration::from_secs(1)
            )
            .await
            .is_err()
    );
    until(|| drops.load(Ordering::SeqCst) == 1).await;
    assert_eq!(f.count("chats.preview_pinned_order"), 0);
    let read = f.read(&origin, Arc::new(())).await;
    let deadline = read.expires_at();
    let review = read.into_review();
    let mut update = f
        .core
        .host()
        .review_original_pinned_order(review, order())
        .unwrap();
    assert_eq!(update.expires_at(), deadline);
    update.review.deadline = Instant::now() - Duration::from_secs(1);
    assert!(
        f.core
            .host()
            .reorder_original_pinned_chats(update, CancellationToken::new(), Arc::new(()))
            .await
            .is_err()
    );
    assert_eq!(f.count("chats.reorder_pinned"), 0);
    f.core.shutdown().await;
}

fn read_frame(id: i64) -> Value {
    json!({"jsonrpc":"2.0","id":id,"result":{"version":1,"can_reorder":true,"items":[
        {"chat_id":"1","label":"Saved","kind":"savedMessages"},
        {"chat_id":"2","label":"Bot","kind":"bot"},
        {"chat_id":"-42","label":"Group","kind":"basicGroup"},
        {"chat_id":"-1000000000042","label":"Channel","kind":"broadcast"}],
        "proof_id":format!("{id:064x}"),"read_id":id}})
}
struct OriginalWrite {
    record: Arc<Record>,
    reply: oneshot::Receiver<Result<Output, HostError>>,
    actual: PinnedOrderWorkOwner,
    drops: Arc<AtomicUsize>,
    frame: Vec<u8>,
}
fn original_write(origin: &PinnedOrderOrigin) -> OriginalWrite {
    let conn = origin.connection.upgrade().unwrap();
    let id = NEXT_REQUEST_ID.fetch_add(1, Ordering::Relaxed);
    let expires = deadline().min(origin.admitted_deadline());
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
                    .pinned_order_admissions
                    .revoke(origin.plugin(), Some(origin.account_id())),
            )),
            actual: Some(actual.clone()),
            reply: Some(reply),
        }),
    });
    let (pending_tx, _) = oneshot::channel();
    conn.pinned_orders().insert(id, record.clone());
    conn.pending().insert(
        id,
        Pending {
            owner: PendingOwner::default(),
            kind: PendingKind::PinnedOrder(record.clone()),
            method: METHODS[0],
            deadline: expires,
            timeout: Duration::from_secs(60),
            reply: pending_tx,
            _done: None,
        },
    );
    let frame = encode(&Request::new(
        id,
        METHODS[0],
        json!({"account_id":"owner","folder_id":null}),
    ))
    .unwrap();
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
    assert!(read.can_reorder());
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
    let expires = deadline().min(origin.admitted_deadline());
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
                    .pinned_order_admissions
                    .revoke(origin.plugin(), Some(origin.account_id())),
            )),
            actual: Some(actual.clone()),
            reply: Some(reply),
        }),
    });
    let (pending_tx, _) = oneshot::channel();
    conn.pinned_orders().insert(id, record.clone());
    conn.pending().insert(
        id,
        Pending {
            owner: PendingOwner::default(),
            kind: PendingKind::PinnedOrder(record.clone()),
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
    let frame = encode(&Request::new(
        id,
        METHODS[0],
        json!({"account_id":"owner","folder_id":null}),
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
    assert!(read.can_reorder());
    // Force the stale watchdog branch after settlement has claimed input. A
    // selected tick must not revoke the read's original cancellation token.
    // The real partial writer still holds exactly the original owner at flush.
    record.retain();
    assert!(!record.cancel.is_cancelled());
    assert!(read.is_current());
    assert!(read.can_reorder());
    drop(read);
    assert!(conn.pinned_orders().is_empty());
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
async fn queued_pinned_order_read_owns_root_veto_before_dispatch_and_after_caller_loss() {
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
    assert!(matches!(&command, Command::PinnedOrder(_)));
    caller.abort();
    let _ = caller.await;
    assert!(matches!(
        f.core.accounts().remove("owner").await,
        Err(crate::runtime::RuntimeError::SourceInUse)
    ));
    assert_eq!(drops.load(Ordering::SeqCst), 0);
    assert_eq!(f.count("chats.preview_pinned_order"), 0);
    let (rejected, rejected_drops) = job();
    assert!(
        f.core
            .host()
            .read_original_pinned_order(&stale, CancellationToken::new(), rejected, deadline())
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
async fn malformed_original_read_never_projects_a_read_or_releases_actual_work() {
    for action in [
        "read_wrong_self",
        "read_wrong_kind",
        "read_duplicate_peer",
        "read_wrong_id",
        "read_contradiction",
        "read_missing",
        "read_false_bad",
        "read_overbound",
        "read_labels_overbound",
        "read_frame_padding",
        "duplicate",
        "alias",
        "nested_duplicate",
        "mixed",
    ] {
        let f = Fixture::new("hold_reads").await;
        let origin = f.origin().await;
        let (actual, drops) = job();
        let caller = f.begin_read(origin, actual);
        until(|| f.count("chats.preview_pinned_order") == 1).await;
        let id = f.last_id("chats.preview_pinned_order");
        f.control(action, json!({"request_id":id})).await;
        assert!(caller.await.unwrap().is_err(), "{action}");
        assert_eq!(drops.load(Ordering::SeqCst), 0, "{action}");
        f.control("valid", json!({"request_id":id})).await;
        until(|| drops.load(Ordering::SeqCst) == 1).await;
        assert_eq!(f.count("chats.reorder_pinned"), 0);
        f.core.shutdown().await;
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn foreign_final_id_cannot_adopt_an_equal_native_tuple_or_settle_original_work() {
    let f = Fixture::new("valid").await;
    let update = f.update().await;
    let (actual, drops) = job();
    let caller = f.begin_final(update, actual);
    until(|| f.count("chats.reorder_pinned") == 1).await;
    let id = f.last_id("chats.reorder_pinned");
    f.control("foreign_id", json!({"request_id":id})).await;
    assert!(!caller.is_finished());
    assert_eq!(drops.load(Ordering::SeqCst), 0);
    f.control("valid", json!({"request_id":id})).await;
    let result = caller.await.unwrap().unwrap();
    assert!(result.is_current());
    drop(result);
    until(|| drops.load(Ordering::SeqCst) == 1).await;
    f.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn pinned_and_profile_photo_retained_jobs_share_the_same_four_slot_inventory() {
    let f = Fixture::new("valid").await;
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
    let mut held = Vec::new();
    for _ in 0..3 {
        let update = f.update().await;
        let (actual, drops) = job();
        let caller = f.begin_final(update, actual);
        until(|| {
            f.trace()
                .iter()
                .filter(|v| v["method"] == METHODS[1])
                .count()
                == held.len() + 1
        })
        .await;
        f.control("unmarked", json!({"request_id":f.last_id(METHODS[1])}))
            .await;
        assert!(caller.await.unwrap().is_err());
        held.push(drops);
    }
    let (actual, photo_drops) = job();
    let core = f.core.clone();
    let photo = tokio::spawn(async move {
        core.host()
            .read_original_profile_photo(
                &photo_origin,
                "2".into(),
                CancellationToken::new(),
                actual,
                deadline(),
            )
            .await
    });
    until(|| f.count("profile.photos") == 1).await;
    let origin = f.origin().await;
    let (actual, rejected) = job();
    assert!(
        f.core
            .host()
            .read_original_pinned_order(&origin, CancellationToken::new(), actual, deadline())
            .await
            .is_err()
    );
    assert_eq!(f.count(METHODS[0]), 3);
    // The rejection reply can wake the caller before the publisher drops the command's owner.
    until(|| rejected.load(Ordering::SeqCst) == 1).await;
    assert!(held.iter().all(|d| d.load(Ordering::SeqCst) == 0));
    assert_eq!(photo_drops.load(Ordering::SeqCst), 0);
    photo.abort();
    let _ = photo.await;
    f.core.host().restart_plugin("fixture").await.unwrap();
    until(|| {
        held.iter().all(|d| d.load(Ordering::SeqCst) == 1)
            && photo_drops.load(Ordering::SeqCst) == 1
    })
    .await;
    f.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn raw_and_failed_typed_sibling_admission_veto_a_held_original_read_before_projection() {
    // The failed serializer is purposefully reached before Value/account scope
    // exists; typed admission must conservatively revoke the plugin interval.
    struct BadParams;
    impl serde::Serialize for BadParams {
        fn serialize<S: serde::Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
            Err(serde::ser::Error::custom("synthetic params failure"))
        }
    }
    for method in [
        "chats.set_flags",
        "profile.get",
        "profile.update",
        "contacts.set",
        "group.join",
        "chats.clear_history",
        "chats.leave",
        "typed_failure",
    ] {
        let f = Fixture::new("hold_reads").await;
        let origin = f.origin().await;
        let (actual, drops) = job();
        let caller = f.begin_read(origin, actual);
        until(|| f.count(METHODS[0]) == 1).await;
        let id = f.last_id(METHODS[0]);
        if method == "typed_failure" {
            assert!(
                f.core
                    .host()
                    .call::<_, Value>("fixture", "contacts.set", &BadParams)
                    .await
                    .is_err()
            );
        } else {
            let _ = f
                .core
                .host()
                .call_raw("fixture", method, json!({"account_id":"owner"}), None)
                .await;
        }
        f.control("valid", json!({"request_id":id})).await;
        assert!(caller.await.unwrap().is_err(), "{method}");
        until(|| drops.load(Ordering::SeqCst) == 1).await;
        assert_eq!(f.count(METHODS[1]), 0);
        f.core.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn successful_order_does_not_ingest_missing_roster_chats_or_mutate_cached_pin_order() {
    let f = Fixture::new("valid").await;
    let db = f.core.open_db().unwrap();
    db.conn().execute("INSERT INTO conversation(account_id,chat_id,kind,title,pinned,pin_order,created_at,updated_at) VALUES('owner','-42','group','Cached group',1,27,1,1)",[]).unwrap();
    let before: (i64, String, i64, i64) = db
        .conn()
        .query_row(
            "SELECT count(*),title,pinned,pin_order FROM conversation",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap();
    let update = f.update().await;
    assert_eq!(
        update.before().len(),
        4,
        "missing local rows never prevent original account-list review"
    );
    let caller = f.begin_final(update, Arc::new(()));
    until(|| f.count(METHODS[1]) == 1).await;
    f.control("valid", json!({"request_id":f.last_id(METHODS[1])}))
        .await;
    let ack = caller.await.unwrap().unwrap();
    assert!(ack.is_current());
    drop(ack);
    let after: (i64, String, i64, i64) = db
        .conn()
        .query_row(
            "SELECT count(*),title,pinned,pin_order FROM conversation",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap();
    assert_eq!(before, after);
    drop(db);
    f.core.shutdown().await;
}

#[tokio::test]
async fn unused_original_review_expires_autonomously_without_any_new_admission() {
    let f = Fixture::new("valid").await;
    let origin = f.origin().await;
    let review = f.read(&origin, Arc::new(())).await.into_review();
    assert!(review.can_reorder());
    // Explicit virtual time drives the metadata-only deadline task. No wall
    // sleep or second request is used to cause revocation.
    tokio::task::yield_now().await;
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(61)).await;
    tokio::task::yield_now().await;
    assert!(review.original_cancel.is_cancelled());
    tokio::time::resume();
    assert!(!review.can_reorder());
    assert_eq!(f.count(METHODS[0]), 1);
    assert_eq!(f.count(METHODS[1]), 0);
    drop(review);
    f.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn legacy_optional_null_and_empty_ack_stay_compatible_but_original_duplicates_fail() {
    let f = Fixture::new("legacy").await;
    for action in ["absent", "null", "valid", "duplicate", "escaped"] {
        let result = f
            .core
            .host()
            .call_raw(
                "fixture",
                METHODS[1],
                json!({"account_id":"owner","chat_ids":[],"fixture_ack":action}),
                None,
            )
            .await;
        assert_eq!(
            result.is_ok(),
            matches!(action, "absent" | "null" | "valid"),
            "{action}"
        );
    }
    f.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn fresh_consumer_deadline_cannot_renew_the_original_host_capture_admission() {
    let f = Fixture::new("valid").await;
    let mut origin = f.origin().await;
    origin.admitted_deadline = Instant::now() - Duration::from_secs(1);
    assert!(
        f.core
            .host()
            .read_original_pinned_order(&origin, CancellationToken::new(), Arc::new(()), deadline())
            .await
            .is_err()
    );
    assert_eq!(f.count(METHODS[0]), 0);
    assert_eq!(f.count(METHODS[1]), 0);
    f.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn duplicate_alias_candidates_revoke_both_actual_own_and_photo_records_before_serde() {
    let f = Fixture::new("hold_reads").await;
    let origin = f.origin().await;
    let (own, own_drops) = job();
    let own_call = f.begin_read(origin, own);
    until(|| f.count("chats.preview_pinned_order") == 1).await;
    let own_id = f.last_id("chats.preview_pinned_order");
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
