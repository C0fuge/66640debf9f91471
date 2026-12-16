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
            include_bytes!("folder_rules_peer.py"),
        )
        .unwrap();
        fs::write(plugin.join("plugin.json"),json!({"id":"fixture","name":"Synthetic","version":"0.0.1","api_version":"1.15.0","entry":["python3","-I","./peer.py"],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
        let mut config = CoreConfig::new(dir.path(), Arc::new(MemorySecretStore::new()));
        config.autostart = false;
        config.host.plugin_log_dir = None;
        config.host.shutdown_grace = Duration::from_millis(100);
        config.host.exit_grace = Duration::from_millis(100);
        config
            .host
            .env
            .insert("CH_TEST_FOLDER_RULES_MODE".into(), mode.into());
        config.host.env.insert(
            "CH_TEST_FOLDER_RULES_LOG".into(),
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
    async fn origin(&self) -> FolderRulesOrigin {
        self.core
            .host()
            .capture_folder_rules_origin(
                self.core
                    .accounts()
                    .storage_observation_for("owner")
                    .await
                    .unwrap(),
                "2".into(),
            )
            .await
            .unwrap()
    }
    fn trace(&self) -> Vec<Value> {
        let contents = fs::read_to_string(self.dir.path().join("events.jsonl")).unwrap_or_default();
        // The peer can still be appending the last record during this read.
        let complete = contents.rsplit_once('\n').map_or("", |(lines, _)| lines);
        complete.lines().map(|line| serde_json::from_str(line).unwrap()).collect()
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
        let mut params = json!({"account_id":"fixture-control","chat_id":"-42","fixture_folder_rules_control":true,"action":action});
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
        origin: &FolderRulesOrigin,
        actual: FolderRulesWorkOwner,
    ) -> FolderRulesRead {
        self.core
            .host()
            .read_original_folder_rules(origin, CancellationToken::new(), actual, deadline())
            .await
            .unwrap()
    }
    fn begin_read(
        &self,
        origin: FolderRulesOrigin,
        actual: FolderRulesWorkOwner,
    ) -> tokio::task::JoinHandle<Result<FolderRulesRead, HostError>> {
        let core = self.core.clone();
        tokio::spawn(async move {
            core.host()
                .read_original_folder_rules(&origin, CancellationToken::new(), actual, deadline())
                .await
        })
    }
    async fn update(&self) -> FolderRulesUpdate {
        let origin = self.origin().await;
        let read = self.read(&origin, Arc::new(())).await;
        let review = read.into_review();
        self.core
            .host()
            .review_original_folder_rules(review, changes())
            .unwrap()
    }
    fn begin_final(
        &self,
        update: FolderRulesUpdate,
        actual: FolderRulesWorkOwner,
    ) -> tokio::task::JoinHandle<Result<FolderRulesAck, HostError>> {
        let core = self.core.clone();
        tokio::spawn(async move {
            core.host()
                .set_original_folder_rules(update, CancellationToken::new(), actual)
                .await
        })
    }
}
fn changes() -> profile::RuleChanges {
    serde_json::from_value(json!({"exclude_muted":true})).unwrap()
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
fn job() -> (FolderRulesWorkOwner, Arc<AtomicUsize>) {
    let drops = Arc::new(AtomicUsize::new(0));
    (Arc::new(Actual(drops.clone())), drops)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn original_counts_partial_changes_and_matching_ack_are_the_baseline() {
    let f = Fixture::new("valid").await;
    let origin = f.origin().await;
    let (actual, drops) = job();
    let read = f.read(&origin, actual).await;
    assert!(read.can_edit());
    let folder = read.folder().unwrap();
    assert_eq!(folder.folder_id, "2");
    assert_eq!(folder.title, "Original folder");
    assert_eq!(
        folder.reference_counts,
        profile::ReferenceCounts {
            included: 1,
            pinned: 0,
            excluded: 0
        }
    );
    let expires = read.expires_at();
    let review = read.into_review();
    until(|| drops.load(Ordering::SeqCst) == 1 && !origin.storage().original_work_in_use()).await;
    let update = f
        .core
        .host()
        .review_original_folder_rules(review, changes())
        .unwrap();
    assert_eq!(update.expires_at(), expires);
    assert!(!update.before().rules.exclude_muted);
    assert!(update.proposed().exclude_muted);
    assert_eq!(update.proposed().include_kinds, ["contacts"]);
    assert_eq!(f.count(METHODS[1]), 0);
    let (actual, drops) = job();
    let caller = f.begin_final(update, actual);
    until(|| f.count(METHODS[1]) == 1).await;
    let id = f.last_id(METHODS[1]);
    let request = f.trace().into_iter().find(|r| r["id"] == id).unwrap();
    assert_eq!(request["params"]["rules"], json!({"exclude_muted":true}));
    assert_eq!(request["params"]["folder_id"], "2");
    assert_eq!(request["params"].as_object().unwrap().len(), 4);
    assert_eq!(
        request["params"]["review"]["read_id"],
        f.last_id(METHODS[0])
    );
    f.control("valid", json!({"request_id":id})).await;
    let ack = caller.await.unwrap().unwrap();
    assert!(ack.is_current());
    assert_eq!(ack.origin().account_id(), "owner");
    assert_eq!(ack.origin().folder_id(), "2");
    assert_eq!(drops.load(Ordering::SeqCst), 0);
    drop(ack);
    until(|| drops.load(Ordering::SeqCst) == 1).await;
    assert_eq!(f.count(METHODS[1]), 1);
    assert_eq!(f.count("chats.set_flags"), 0);
    assert_eq!(f.count("folders.list"), 0);
    f.core.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn declarations_generic_bypass_and_invalid_or_mixed_noop_changes_never_dispatch() {
    for mode in [
        "bool_cap",
        "extra_cap",
        "old_api",
        "preview_false",
        "wrong_fields",
        "missing_matching",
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
                .capture_folder_rules_origin(storage, "2".into())
                .await
                .is_err(),
            "{mode}"
        );
        assert_eq!(f.count(METHODS[0]), 0);
        f.core.shutdown().await;
    }
    let f = Fixture::new("valid").await;
    for (method, params) in [
        (METHODS[0], json!({"account_id":"owner","folder_id":"2"})),
        (
            METHODS[1],
            json!({"account_id":"owner","folder_id":"2","rules":{"exclude_muted":true},"review":{"proof_id":"a".repeat(64),"read_id":1}}),
        ),
        (
            METHODS[1],
            json!({"account_id":"owner","folder_id":"2","rules":{}}),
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
    for invalid in [
        json!({}),
        json!({"exclude_muted":false}),
        json!({"include_kinds":["contacts"]}),
        json!({"exclude_muted":true,"exclude_read":false}),
    ] {
        let origin = f.origin().await;
        let review = f.read(&origin, Arc::new(())).await.into_review();
        if let Ok(changes) = serde_json::from_value::<profile::RuleChanges>(invalid) {
            assert!(
                f.core
                    .host()
                    .review_original_folder_rules(review, changes)
                    .is_err()
            );
        }
    }
    for selector in ["0", "1", "02", "-2", "2147483648", "local:2", ""] {
        let storage = f
            .core
            .accounts()
            .storage_observation_for("owner")
            .await
            .unwrap();
        assert!(
            f.core
                .host()
                .capture_folder_rules_origin(storage, selector.into())
                .await
                .is_err()
        );
    }
    assert_eq!(f.count(METHODS[1]), 0);
    f.core.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unsupported_folder_has_no_authority_and_legacy_empty_remains_legacy() {
    let f = Fixture::new("readonly").await;
    let origin = f.origin().await;
    let read = f.read(&origin, Arc::new(())).await;
    assert!(!read.can_edit());
    assert!(read.folder().is_none());
    assert!(
        f.core
            .host()
            .review_original_folder_rules(read.into_review(), changes())
            .is_err()
    );
    f.core.shutdown().await;
    let f = Fixture::new("legacy").await;
    let result = f
        .core
        .host()
        .call_raw(
            "fixture",
            "folders.set_rules",
            json!({"account_id":"owner","rules":{},"folder_id":"custom","old_extra":true}),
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
        until(|| f.count("folders.set_rules") == 1).await;
        let id = f.last_id("folders.set_rules");
        f.control(action, json!({"request_id":id})).await;
        assert!(caller.await.unwrap().is_err(), "{action}");
        assert_eq!(drops.load(Ordering::SeqCst), 0, "{action}");
        f.control("valid", json!({"request_id":id})).await;
        until(|| drops.load(Ordering::SeqCst) == 1).await;
        assert_eq!(f.count("folders.set_rules"), 1);
        f.core.shutdown().await;
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn original_read_id_and_nonce_reuse_revoke_metadata_before_any_final_publication() {
    let f = Fixture::new("valid").await;
    let origin = f.origin().await;
    let read = f.read(&origin, Arc::new(())).await;
    let id = f.last_id("folders.preview_rules");
    let review = read.into_review();
    assert!(review.can_edit());
    f.control("old_alias", json!({"request_id":id})).await;
    assert!(!review.can_edit());
    assert!(
        f.core
            .host()
            .review_original_folder_rules(review, changes())
            .is_err()
    );
    assert_eq!(f.count("folders.set_rules"), 0);
    f.core.shutdown().await;
    let f = Fixture::new("proof_reuse").await;
    let origin = f.origin().await;
    let first = f.read(&origin, Arc::new(())).await;
    let first = first.into_review();
    assert!(
        f.core
            .host()
            .read_original_folder_rules(&origin, CancellationToken::new(), Arc::new(()), deadline())
            .await
            .is_err()
    );
    assert!(first.lineage.collision.is_cancelled());
    assert_eq!(f.count("folders.set_rules"), 0);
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
                    caps.0.remove("folders.rules");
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
                .review_original_folder_rules(review, changes())
                .is_err()
        );
        assert_eq!(f.count("folders.set_rules"), 0);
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
        until(|| f.count("folders.set_rules") == n).await;
        f.control(
            "unmarked",
            json!({"request_id":f.last_id("folders.set_rules")}),
        )
        .await;
        assert!(caller.await.unwrap().is_err());
        assert_eq!(drops.load(Ordering::SeqCst), 0);
        held.push(drops);
    }
    let origin = f.origin().await;
    let before = f.count("folders.preview_rules");
    let (actual, rejected) = job();
    assert!(
        f.core
            .host()
            .read_original_folder_rules(&origin, CancellationToken::new(), actual, deadline())
            .await
            .is_err()
    );
    assert_eq!(f.count("folders.preview_rules"), before);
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
        until(|| f.count("folders.set_rules") == 1).await;
        if eof {
            let core = f.core.clone();
            let closing = tokio::spawn(async move {
                let _=core.host().call_raw("fixture","chats.get",json!({"account_id":"fixture-control","chat_id":"-42","fixture_folder_rules_control":true,"action":"eof"}),None).await;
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
        if !conn.folder_rule_jobs().is_empty() {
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
    until(|| f.count("folders.set_rules") == 1).await;
    let id = f.last_id("folders.set_rules");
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
            .read_original_folder_rules(
                &origin,
                CancellationToken::new(),
                actual,
                Instant::now() - Duration::from_secs(1)
            )
            .await
            .is_err()
    );
    until(|| drops.load(Ordering::SeqCst) == 1).await;
    assert_eq!(f.count("folders.preview_rules"), 0);
    let read = f.read(&origin, Arc::new(())).await;
    let deadline = read.expires_at();
    let review = read.into_review();
    let mut update = f
        .core
        .host()
        .review_original_folder_rules(review, changes())
        .unwrap();
    assert_eq!(update.expires_at(), deadline);
    update.review.deadline = Instant::now() - Duration::from_secs(1);
    assert!(
        f.core
            .host()
            .set_original_folder_rules(update, CancellationToken::new(), Arc::new(()))
            .await
            .is_err()
    );
    assert_eq!(f.count("folders.set_rules"), 0);
    f.core.shutdown().await;
}

fn read_frame(id: i64) -> Value {
    json!({"jsonrpc":"2.0","id":id,"result":{"version":1,"can_edit":true,
 "folder":{"folder_id":"2","title":"Original folder","rules":{"include_kinds":["contacts"],"exclude_muted":false,"exclude_read":false,"exclude_archived":false},
 "reference_counts":{"included":1,"pinned":0,"excluded":0}},"proof_id":format!("{id:064x}"),"read_id":id}})
}
struct OriginalWrite {
    record: Arc<Record>,
    reply: oneshot::Receiver<Result<Output, HostError>>,
    actual: FolderRulesWorkOwner,
    drops: Arc<AtomicUsize>,
    frame: Vec<u8>,
}
fn original_write(origin: &FolderRulesOrigin) -> OriginalWrite {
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
                    .folder_rules_admissions
                    .revoke(origin.plugin(), Some(origin.account_id())),
            )),
            actual: Some(actual.clone()),
            reply: Some(reply),
        }),
    });
    let (pending_tx, _) = oneshot::channel();
    conn.folder_rule_jobs().insert(id, record.clone());
    conn.pending().insert(
        id,
        Pending {
            owner: PendingOwner::default(),
            kind: PendingKind::FolderRules(record.clone()),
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
        json!({"account_id":"owner","folder_id":"2"}),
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
                    .folder_rules_admissions
                    .revoke(origin.plugin(), Some(origin.account_id())),
            )),
            actual: Some(actual.clone()),
            reply: Some(reply),
        }),
    });
    let (pending_tx, _) = oneshot::channel();
    conn.folder_rule_jobs().insert(id, record.clone());
    conn.pending().insert(
        id,
        Pending {
            owner: PendingOwner::default(),
            kind: PendingKind::FolderRules(record.clone()),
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
        json!({"account_id":"owner","folder_id":"2"}),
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
    assert!(read.can_edit());
    // Force the stale watchdog branch after settlement has claimed input. A
    // selected tick must not revoke the read's original cancellation token.
    // The real partial writer still holds exactly the original owner at flush.
    record.retain();
    assert!(!record.cancel.is_cancelled());
    assert!(read.is_current());
    assert!(read.can_edit());
    drop(read);
    assert!(conn.folder_rule_jobs().is_empty());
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
async fn queued_folder_rules_read_owns_root_veto_before_dispatch_and_after_caller_loss() {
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
    assert!(matches!(&command, Command::FolderRules(_)));
    caller.abort();
    let _ = caller.await;
    assert!(matches!(
        f.core.accounts().remove("owner").await,
        Err(crate::runtime::RuntimeError::SourceInUse)
    ));
    assert_eq!(drops.load(Ordering::SeqCst), 0);
    assert_eq!(f.count("folders.preview_rules"), 0);
    let (rejected, rejected_drops) = job();
    assert!(
        f.core
            .host()
            .read_original_folder_rules(&stale, CancellationToken::new(), rejected, deadline())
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
        "read_wrong_folder",
        "read_bad_counts",
        "read_missing_counts",
        "read_null_counts",
        "read_fraction_counts",
        "read_empty_expression",
        "read_main_equivalent",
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
        until(|| f.count("folders.preview_rules") == 1).await;
        let id = f.last_id("folders.preview_rules");
        f.control(action, json!({"request_id":id})).await;
        assert!(caller.await.unwrap().is_err(), "{action}");
        assert_eq!(drops.load(Ordering::SeqCst), 0, "{action}");
        f.control("valid", json!({"request_id":id})).await;
        until(|| drops.load(Ordering::SeqCst) == 1).await;
        assert_eq!(f.count("folders.set_rules"), 0);
        f.core.shutdown().await;
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn foreign_final_id_cannot_adopt_an_equal_native_tuple_or_settle_original_work() {
    let f = Fixture::new("valid").await;
    let update = f.update().await;
    let (actual, drops) = job();
    let caller = f.begin_final(update, actual);
    until(|| f.count("folders.set_rules") == 1).await;
    let id = f.last_id("folders.set_rules");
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
async fn folder_rules_and_profile_photo_retained_jobs_share_the_same_four_slot_inventory() {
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
            .read_original_folder_rules(&origin, CancellationToken::new(), actual, deadline())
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
        "folders.list",
        "folders.set_chats",
        "folders.set_title",
        "folders.delete",
        "folders.set_order",
        "chats.preview_pinned_order",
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
async fn successful_rules_do_not_require_local_folder_rows_or_mutate_cache() {
    let f = Fixture::new("valid").await;
    let db = f.core.open_db().unwrap();
    let before: i64 = db
        .conn()
        .query_row("SELECT count(*) FROM conversation", [], |r| r.get(0))
        .unwrap();
    let update = f.update().await;
    assert_eq!(update.before().reference_counts.included, 1);
    let caller = f.begin_final(update, Arc::new(()));
    until(|| f.count(METHODS[1]) == 1).await;
    f.control("valid", json!({"request_id":f.last_id(METHODS[1])}))
        .await;
    let ack = caller.await.unwrap().unwrap();
    assert!(ack.is_current());
    drop(ack);
    let after: i64 = db
        .conn()
        .query_row("SELECT count(*) FROM conversation", [], |r| r.get(0))
        .unwrap();
    assert_eq!(before, after);
    drop(db);
    assert_eq!(f.count("folders.list"), 0);
    f.core.shutdown().await;
}
#[tokio::test]
async fn unused_original_review_expires_autonomously_without_any_new_admission() {
    let f = Fixture::new("valid").await;
    let origin = f.origin().await;
    let review = f.read(&origin, Arc::new(())).await.into_review();
    assert!(review.can_edit());
    // Explicit virtual time drives the metadata-only deadline task. No wall
    // sleep or second request is used to cause revocation.
    tokio::task::yield_now().await;
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(61)).await;
    tokio::task::yield_now().await;
    assert!(review.original_cancel.is_cancelled());
    tokio::time::resume();
    assert!(!review.can_edit());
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
                json!({"account_id":"owner","rules":{},"fixture_ack":action}),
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
            .read_original_folder_rules(&origin, CancellationToken::new(), Arc::new(()), deadline())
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
    until(|| f.count("folders.preview_rules") == 1).await;
    let own_id = f.last_id("folders.preview_rules");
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
async fn all_eight_bits_toggle_both_directions_with_only_changed_keys_on_actual_final() {
    for (mode, on) in [("all_off", true), ("all_on", false)] {
        let f = Fixture::new(mode).await;
        for bit in 0..8 {
            let origin = f.origin().await;
            let read = f.read(&origin, Arc::new(())).await;
            let before = read.folder().unwrap().rules.clone();
            let delta = if bit < 5 {
                let selected = profile::KINDS[bit];
                // Toggle one category against a fully off/on original draft;
                // the original explicit include reference keeps both valid.
                let kinds: Vec<String> = profile::KINDS
                    .iter()
                    .copied()
                    .filter(|kind| {
                        if *kind == selected {
                            !before.include_kinds.iter().any(|v| v == selected)
                        } else {
                            before.include_kinds.iter().any(|v| v == *kind)
                        }
                    })
                    .map(str::to_owned)
                    .collect();
                json!({"include_kinds":kinds})
            } else {
                let field = profile::FIELDS[bit - 4];
                json!({(field):on})
            };
            let changes = serde_json::from_value(delta.clone()).unwrap();
            let update = f
                .core
                .host()
                .review_original_folder_rules(read.into_review(), changes)
                .unwrap();
            let caller = f.begin_final(update, Arc::new(()));
            let finals = bit + 1;
            until(|| f.count(METHODS[1]) == finals).await;
            let id = f.last_id(METHODS[1]);
            assert_eq!(
                f.trace().iter().find(|r| r["id"] == id).unwrap()["params"]["rules"],
                delta
            );
            f.control("valid", json!({"request_id":id})).await;
            let ack = caller.await.unwrap().unwrap();
            assert!(ack.is_current());
            drop(ack);
        }
        assert_eq!(f.count(METHODS[0]), 8);
        assert_eq!(f.count(METHODS[1]), 8);
        assert_eq!(f.count("folders.list"), 0);
        f.core.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn original_count_facts_guard_empty_and_main_equivalent_without_any_cached_members() {
    for (mode, delta, allowed) in [
        ("valid", json!({"include_kinds":[]}), true),
        ("pin_refs", json!({"include_kinds":[]}), true),
        ("no_refs", json!({"include_kinds":[]}), false),
        ("exclude_refs", json!({"include_kinds":[]}), false),
        (
            "no_refs",
            json!({"include_kinds":profile::KINDS,"exclude_archived":true}),
            false,
        ),
        (
            "exclude_refs",
            json!({"include_kinds":profile::KINDS,"exclude_archived":true}),
            true,
        ),
        ("max_refs", json!({"include_kinds":[]}), true),
    ] {
        let f = Fixture::new(mode).await;
        let origin = f.origin().await;
        let read = f.read(&origin, Arc::new(())).await;
        let counts = read.folder().unwrap().reference_counts.clone();
        let changes = serde_json::from_value(delta).unwrap();
        let update = f
            .core
            .host()
            .review_original_folder_rules(read.into_review(), changes);
        assert_eq!(update.is_ok(), allowed, "{mode}: {counts:?}");
        if let Ok(update) = update {
            assert_eq!(update.before().reference_counts, counts);
        }
        assert_eq!(f.count(METHODS[0]), 1);
        assert_eq!(f.count(METHODS[1]), 0);
        assert_eq!(f.count("folders.list"), 0);
        f.core.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn legacy_folder_read_and_manual_write_admission_revokes_issued_rules_before_failed_caps() {
    for method in [
        "folders.list",
        "folders.set_chats",
        "folders.set_title",
        "folders.set_order",
        "folders.delete",
        "folders.set_rules",
    ] {
        let f = Fixture::new("valid").await;
        let origin = f.origin().await;
        let read = f.read(&origin, Arc::new(())).await;
        let review = read.into_review();
        assert!(review.can_edit());
        let _ = f
            .core
            .host()
            .call_raw(
                "fixture",
                method,
                json!({"account_id":"owner","folder_id":"2"}),
                None,
            )
            .await;
        assert!(!review.can_edit(), "{method}");
        assert!(
            f.core
                .host()
                .review_original_folder_rules(review, changes())
                .is_err()
        );
        assert_eq!(f.count(METHODS[1]), 0);
        f.core.shutdown().await;
    }
}
