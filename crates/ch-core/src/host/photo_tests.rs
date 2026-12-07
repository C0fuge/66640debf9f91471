//! Cloud-only real subprocess + real private stage/FD/Source regressions.
//! No user account, native library, network, SDK or legacy imports.
use super::*;
use crate::{
    host::MemorySecretStore,
    managed_stage::{
        CopyDescription, CopyInput,
        manifest::{Fingerprint, Scope},
    },
    runtime::{Core, CoreConfig, NewAccount},
};
use serde_json::json;
use std::{
    fs::{self, File},
    io::Read,
    os::{fd::AsRawFd, unix::fs::PermissionsExt},
    sync::atomic::AtomicUsize,
};
const STAGE: &str = "11111111111111111111111111111111";
const ATTEMPT: &str = "33333333333333333333333333333333";
struct RealInput {
    file: File,
    original: Fingerprint,
}
impl Read for RealInput {
    fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
        self.file.read(bytes)
    }
}
impl CopyInput for RealInput {
    fn check(&self) -> crate::managed_stage::Result<()> {
        if Fingerprint::from(self.file.metadata()?) != self.original {
            return Err(crate::managed_stage::Error::SourceChanged);
        }
        Ok(())
    }
    fn publication_check(&self) -> crate::managed_stage::Result<()> {
        self.check()
    }
}
struct Fixture {
    temp: tempfile::TempDir,
    core: Arc<Core>,
    bytes: Vec<u8>,
}
impl Fixture {
    async fn new(mode: &str) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let plugin = temp.path().join("plugins/fixture");
        fs::create_dir_all(&plugin).unwrap();
        fs::write(
            plugin.join("peer.py"),
            include_bytes!("../../tests/fixtures/group_photo_source.py"),
        )
        .unwrap();
        fs::write(plugin.join("plugin.json"),json!({"id":"fixture","name":"Synthetic","version":"0.0.1","api_version":"1.8.0",
            "entry":["python3","-I","./peer.py"],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
        let mut config = CoreConfig::new(temp.path(), Arc::new(MemorySecretStore::new()));
        config.autostart = false;
        config.host.plugin_log_dir = None;
        config.host.timeout_scale = 0.1;
        config.host.shutdown_grace = Duration::from_millis(100);
        config.host.exit_grace = Duration::from_millis(100);
        config
            .host
            .env
            .insert("CH_TEST_PHOTO_MODE".into(), mode.into());
        config.host.env.insert(
            "CH_TEST_PHOTO_LOG".into(),
            temp.path()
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
        let mut bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut bytes, 160, 160);
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            writer
                .write_image_data(
                    &(0..160 * 160)
                        .flat_map(|i| {
                            if i % 160 < 80 {
                                [255, 0, 0]
                            } else {
                                [0, 0, 255]
                            }
                        })
                        .collect::<Vec<_>>(),
                )
                .unwrap();
            writer.finish().unwrap();
        }
        let path = temp.path().join("selected.png");
        fs::write(&path, &bytes).unwrap();
        let file = File::open(&path).unwrap();
        let input = RealInput {
            original: Fingerprint::from(file.metadata().unwrap()),
            file,
        };
        let binding = core.accounts().storage_binding_for("owner").await.unwrap();
        let description = CopyDescription {
            stage_id: STAGE.into(),
            scope: Scope {
                account: "owner".into(),
                plugin: "fixture".into(),
                account_created: binding.owner().created_at,
                chat: "chat".into(),
                topic: None,
            },
            created: 1,
            name: "selected.png".into(),
            size: bytes.len() as u64,
            limit: 1048576,
            mp4_video: false,
        };
        core.stage_publisher()
            .copy_group_photo(binding, description, input, |_| Ok(()))
            .await
            .unwrap();
        Self { temp, core, bytes }
    }
    async fn ready(&self) -> VerifiedPhotoStage {
        self.core
            .stage_publisher()
            .verify_group_photo_ready(
                self.core
                    .accounts()
                    .storage_binding_for("owner")
                    .await
                    .unwrap(),
                STAGE.into(),
            )
            .await
            .unwrap()
    }
    fn stage(&self) -> std::path::PathBuf {
        self.core.host().config().upload_dir("owner").join(STAGE)
    }
    fn events(&self) -> Vec<Value> {
        fs::read_to_string(self.temp.path().join("events.jsonl"))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }
    fn count(&self, table: &str) -> i64 {
        self.core
            .open_db()
            .unwrap()
            .conn()
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    }
    fn no_message_artifacts(&self) {
        for table in [
            "managed_dispatch",
            "managed_outbox_dispatch",
            "managed_sent_receipt",
            "managed_source_retirement",
            "outbox",
            "message",
        ] {
            assert_eq!(self.count(table), 0);
        }
    }
    async fn review(&self) -> Result<PhotoReview, HostError> {
        let storage = self
            .core
            .accounts()
            .storage_observation_for("owner")
            .await
            .unwrap();
        let origin = self.core.host().capture_group_photo_origin(storage).await?;
        let (actual, settled) = settled_owner(Arc::new(()));
        let result = self.core
            .host()
            .preview_group_photo(
                origin,
                self.ready().await,
                CancellationToken::new(),
                actual,
            )
            .await;
        // A successful reply can wake us before the original permit's remaining
        // fields drop. Human review is metadata-only only after that exact owner
        // settles; failed/unknown calls retain their work until genuine drain.
        if result.is_ok() {
            await_settled(settled, self).await;
        }
        result
    }
    fn held(&self) -> bool {
        let directory = File::open(self.stage()).unwrap();
        // SAFETY: independent actual stage directory descriptor, nonblocking probe.
        unsafe { libc::flock(directory.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) != 0 }
    }
}
async fn until(mut predicate: impl FnMut() -> bool) {
    tokio::time::timeout(Duration::from_secs(8), async {
        while !predicate() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn original_preview_nulls_then_final_exact_immutable_snapshot_and_retained_source() {
    let f = Fixture::new("valid").await;
    let review = f.review().await.unwrap();
    let deadline = review.expires_at();
    assert!(!f.held(), "human review retains metadata only");
    assert_eq!(f.count("managed_source"), 0);
    assert_eq!(
        review.preview().source,
        review.manifest().photo_source().unwrap()
    );
    assert_eq!(review.expires_at(), deadline);
    let (actual, settled) = settled_owner(Arc::new(()));
    let result = f
        .core
        .upload_group_photo(
            review,
            ATTEMPT.into(),
            CancellationToken::new(),
            actual,
        )
        .await
        .unwrap();
    assert_eq!(result, json!({}));
    await_settled(settled, &f).await;
    // The consumer allocation's Drop notification can wake this task while
    // Record::finish is still dropping the final retained source. Observe the
    // actual kernel flock release too; neither the RPC nor accounting is an FD
    // closure certificate.
    until(|| !f.held()).await;
    assert!(!f.held());
    let bytes = f
        .events()
        .into_iter()
        .find(|event| event["kind"] == "bytes")
        .unwrap();
    assert_eq!(
        bytes["hex"],
        f.bytes
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    );
    assert_eq!(f.count("managed_source"), 1);
    assert!(f.stage().join("bytes").exists());
    f.no_message_artifacts();
    // Generic transport still cannot read the retained private source.
    assert!(
        f.core
            .host()
            .call_raw(
                "fixture",
                "group.edit_photo",
                json!({"account_id":"owner","chat_id":"chat","path":f.stage().join("bytes")}),
                None
            )
            .await
            .is_err()
    );
    f.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn generic_foreign_missing_reused_phase_descriptor_and_original_raw_admission_refuse() {
    for mode in [
        "foreign_parent",
        "missing_parent",
        "foreign_account",
        "float_parent",
        "duplicate",
        "raw_callback_cap",
        "raw_callback_leading_cap",
        "reused",
        "descriptor",
        "preview_duplicate",
        "raw_preview_cap",
        "raw_preview_leading_cap",
    ] {
        let f = Fixture::new(mode).await;
        assert!(f.review().await.is_err(), "{mode}");
        assert!(!f.events().iter().any(|event| event["kind"] == "bytes"));
        assert_eq!(f.count("managed_source"), 0);
        f.no_message_artifacts();
        f.core.shutdown().await;
    }
    let f = Fixture::new("valid").await;
    assert!(
        f.core
            .host()
            .call_raw(
                "fixture",
                "group.preview_photo",
                json!({"account_id":"owner","chat_id":"chat","path":f.stage().join("bytes")}),
                None
            )
            .await
            .is_err()
    );
    assert!(
        f.events()
            .iter()
            .any(|event| event["kind"] == "callback" && event["ok"] == false)
    );
    f.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn expiry_and_physical_drift_before_transfer_never_publish_final_bytes() {
    for expired in [true, false] {
        let f = Fixture::new("valid").await;
        let mut review = f.review().await.unwrap();
        if expired {
            review.deadline = Instant::now() - Duration::from_secs(1);
        } else {
            let path = f.stage().join("bytes");
            let mutation = f.core.stage_mutations().begin().unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
            fs::write(path, b"synthetic changed source").unwrap();
            drop(mutation);
        }
        assert!(
            f.core
                .upload_group_photo(
                    review,
                    ATTEMPT.into(),
                    CancellationToken::new(),
                    Arc::new(())
                )
                .await
                .is_err()
        );
        assert!(!f.events().iter().any(|event| event["kind"] == "bytes"));
        f.no_message_artifacts();
        f.core.shutdown().await;
    }
}

struct Actual(Arc<AtomicUsize>);
impl Drop for Actual {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}
struct Settled(CancellationToken);
impl Drop for Settled {
    fn drop(&mut self) {
        self.0.cancel();
    }
}
fn settled_owner(actual: PhotoWorkOwner) -> (PhotoWorkOwner, CancellationToken) {
    let settled = CancellationToken::new();
    // Record::finish can deliver its reply before the permit's remaining fields
    // drop. Its owner (including the original FD/flock) precedes _actual, and
    // this tuple drops the consumer's actual owner before signaling settlement.
    (Arc::new((actual, Settled(settled.clone()))), settled)
}
async fn await_settled(settled: CancellationToken, fixture: &Fixture) {
    // Consumer settlement and the original kernel flock release are independent
    // observations. Require both within the same existing eight-second bound.
    until(|| settled.is_cancelled() && !fixture.held()).await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn bounded_original_leading_value_whitespace_preserves_valid_photo_admission() {
    for mode in ["raw_callback_leading_valid", "raw_preview_leading_valid"] {
        let f = Fixture::new(mode).await;
        let review = f.review().await.unwrap();
        let (actual, settled) = settled_owner(Arc::new(()));
        assert_eq!(
            f.core
                .upload_group_photo(
                    review,
                    ATTEMPT.into(),
                    CancellationToken::new(),
                    actual,
                )
                .await
                .unwrap(),
            json!({})
        );
        await_settled(settled, &f).await;
        assert!(!f.held());
        assert_eq!(f.count("managed_source"), 1);
        f.no_message_artifacts();
        f.core.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn malformed_live_and_draining_final_frames_never_settle_original_resources() {
    for mode in [
        "final_duplicate",
        "final_duplicate_version",
        "final_version",
        "final_missing_version",
        "final_unknown",
        "final_body",
        "final_error_body",
        "final_error_duplicate",
    ] {
        for process_drain in [false, true] {
            let f = Fixture::new(mode).await;
            let review = f.review().await.unwrap();
            let drops = Arc::new(AtomicUsize::new(0));
            let core = f.core.clone();
            let actual = Arc::new(Actual(drops.clone()));
            let call = tokio::spawn(async move {
                core.upload_group_photo(review, ATTEMPT.into(), CancellationToken::new(), actual)
                    .await
            });
            // Peer has received the final source result: actual source IO has
            // returned. No paused callback can conceal a premature completion.
            until(|| f.events().iter().any(|event| event["kind"] == "bytes")).await;
            assert!(f.held(), "{mode}");
            assert_eq!(drops.load(Ordering::SeqCst), 0, "{mode}");
            for _ in 0..2 {
                // First original malformed frame targets live Pending. The
                // second targets the SAME retained drain record after authority
                // removal. The unrelated reply is a reader stream-order barrier.
                f.core.host().call_raw("fixture", "chats.get", json!({
                    "account_id":"owner", "chat_id":"chat", "fixture_photo_response":"invalid"
                }), None).await.unwrap();
                assert!(f.held(), "{mode}");
                assert_eq!(drops.load(Ordering::SeqCst), 0, "{mode}");
            }
            assert!(call.await.unwrap().is_err(), "{mode}");
            assert_eq!(
                f.events()
                    .iter()
                    .filter(|event| event["kind"] == "bytes")
                    .count(),
                1
            );
            if process_drain {
                f.core.host().restart_plugin("fixture").await.unwrap();
            } else {
                // Genuine valid late correlated completion releases resources,
                // but cannot change the prior failed result or recreate proof.
                f.core
                    .host()
                    .call_raw(
                        "fixture",
                        "chats.get",
                        json!({
                            "account_id":"owner", "chat_id":"chat", "fixture_photo_response":"valid"
                        }),
                        None,
                    )
                    .await
                    .unwrap();
            }
            // Owner destruction alone does not certify the final flock release.
            until(|| drops.load(Ordering::SeqCst) == 1 && !f.held()).await;
            assert!(!f.held(), "{mode}");
            assert_eq!(f.count("managed_source"), 1);
            assert!(f.stage().join("bytes").exists());
            f.no_message_artifacts();
            f.core.shutdown().await;
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn lost_waiter_keeps_same_flock_and_actual_owner_until_original_late_completion() {
    let f = Fixture::new("late").await;
    let review = f.review().await.unwrap();
    let drops = Arc::new(AtomicUsize::new(0));
    let core = f.core.clone();
    let actual = Arc::new(Actual(drops.clone()));
    let call = tokio::spawn(async move {
        core.upload_group_photo(review, ATTEMPT.into(), CancellationToken::new(), actual)
            .await
    });
    until(|| f.events().iter().any(|event| event["kind"] == "bytes")).await;
    call.abort();
    let _ = call.await;
    assert!(f.held());
    assert_eq!(drops.load(Ordering::SeqCst), 0);
    until(|| drops.load(Ordering::SeqCst) == 1 && !f.held()).await;
    assert!(!f.held());
    assert_eq!(f.count("managed_source"), 1);
    f.no_message_artifacts();
    f.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn missing_native_completion_drains_through_actual_process_exit_and_restart_grants_no_replay()
{
    let f = Fixture::new("stuck").await;
    let review = f.review().await.unwrap();
    let drops = Arc::new(AtomicUsize::new(0));
    let core = f.core.clone();
    let actual = Arc::new(Actual(drops.clone()));
    let call = tokio::spawn(async move {
        core.upload_group_photo(review, ATTEMPT.into(), CancellationToken::new(), actual)
            .await
    });
    until(|| f.events().iter().any(|event| event["kind"] == "bytes")).await;
    call.abort();
    let _ = call.await;
    assert!(f.held());
    assert_eq!(drops.load(Ordering::SeqCst), 0);
    f.core.host().restart_plugin("fixture").await.unwrap();
    until(|| drops.load(Ordering::SeqCst) == 1 && !f.held()).await;
    assert!(!f.held());
    assert!(f.stage().join("bytes").exists());
    assert!(
        f.core
            .stage_publisher()
            .verify_group_photo_ready(
                f.core
                    .accounts()
                    .storage_binding_for("owner")
                    .await
                    .unwrap(),
                STAGE.into()
            )
            .await
            .is_err()
    );
    assert_eq!(
        f.events()
            .iter()
            .filter(|event| event["kind"] == "bytes")
            .count(),
        1
    );
    f.no_message_artifacts();
    f.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn timeout_removes_authority_but_retains_original_resources_through_late_response() {
    let f = Fixture::new("late_long").await;
    let mut review = f.review().await.unwrap();
    // Test-only shortening of the ORIGINAL clock; production has no setter and
    // final admission/progress may never extend this stored deadline.
    review.deadline = Instant::now() + Duration::from_secs(2);
    let drops = Arc::new(AtomicUsize::new(0));
    let core = f.core.clone();
    let actual = Arc::new(Actual(drops.clone()));
    let call = tokio::spawn(async move {
        core.upload_group_photo(review, ATTEMPT.into(), CancellationToken::new(), actual)
            .await
    });
    until(|| f.events().iter().any(|event| event["kind"] == "bytes")).await;
    assert!(call.await.unwrap().is_err());
    assert!(f.held());
    assert_eq!(drops.load(Ordering::SeqCst), 0);
    until(|| drops.load(Ordering::SeqCst) == 1 && !f.held()).await;
    assert!(!f.held());
    assert_eq!(
        f.events()
            .iter()
            .filter(|event| event["kind"] == "bytes")
            .count(),
        1
    );
    assert_eq!(f.count("managed_source"), 1);
    f.no_message_artifacts();
    f.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancellation_before_source_callback_permanently_vetoes_exposure() {
    let f = Fixture::new("delay_callback").await;
    let origin = f
        .core
        .host()
        .capture_group_photo_origin(
            f.core
                .accounts()
                .storage_observation_for("owner")
                .await
                .unwrap(),
        )
        .await
        .unwrap();
    let ready = f.ready().await;
    let host = f.core.host().clone();
    let cancel = CancellationToken::new();
    let worker = cancel.clone();
    let drops = Arc::new(AtomicUsize::new(0));
    let actual = Arc::new(Actual(drops.clone()));
    let call = tokio::spawn(async move {
        host.preview_group_photo(origin, ready, worker, actual)
            .await
    });
    // Let actual parent publication happen, then cancel its ORIGINAL waiter.
    until(|| f.events().iter().any(|event| event["kind"] == "parent")).await;
    cancel.cancel();
    assert!(call.await.unwrap().is_err());
    assert!(f.held());
    assert_eq!(drops.load(Ordering::SeqCst), 0);
    until(|| drops.load(Ordering::SeqCst) == 1).await;
    assert!(
        f.events()
            .iter()
            .any(|event| event["kind"] == "callback" && event["ok"] == false)
    );
    assert!(!f.events().iter().any(|event| event["kind"] == "bytes"));
    f.no_message_artifacts();
    f.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn process_exit_cannot_release_original_fd_or_job_guard_while_actual_callback_io_is_paused() {
    let f = Fixture::new("valid").await;
    let review = f.review().await.unwrap();
    let pause = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
    let entered = Arc::new(AtomicBool::new(false));
    struct Release(Arc<(Mutex<bool>, std::sync::Condvar)>);
    impl Drop for Release {
        fn drop(&mut self) {
            *self.0.0.lock().unwrap() = true;
            self.0.1.notify_all();
        }
    }
    let release = Release(pause.clone());
    let worker = pause.clone();
    let seen = entered.clone();
    f.core
        .stage_publisher()
        .source_checkpoint_for_test(Arc::new(move |phase| {
            if phase == "photo_transfer" {
                seen.store(true, Ordering::SeqCst);
                let mut ready = worker.0.lock().unwrap();
                while !*ready {
                    ready = worker.1.wait(ready).unwrap();
                }
            }
            Ok(())
        }));
    let drops = Arc::new(AtomicUsize::new(0));
    let actual = Arc::new(Actual(drops.clone()));
    let core = f.core.clone();
    let call = tokio::spawn(async move {
        core.upload_group_photo(review, ATTEMPT.into(), CancellationToken::new(), actual)
            .await
    });
    until(|| entered.load(Ordering::SeqCst)).await;
    call.abort();
    let _ = call.await;
    assert!(f.held());
    assert_eq!(drops.load(Ordering::SeqCst), 0);
    f.core.host().restart_plugin("fixture").await.unwrap();
    assert!(f.held());
    assert_eq!(drops.load(Ordering::SeqCst), 0);
    // The SAME actual blocking worker still owns the original record through
    // process drain. Only its eventual return can release the held resources.
    drop(release);
    until(|| drops.load(Ordering::SeqCst) == 1 && !f.held()).await;
    assert!(!f.held());
    assert!(!f.events().iter().any(|event| event["kind"] == "bytes"));
    assert_eq!(f.count("managed_source"), 1);
    f.no_message_artifacts();
    f.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn changed_durable_source_after_final_admission_prevents_byte_exposure() {
    let f = Fixture::new("delay_final_callback").await;
    let review = f.review().await.unwrap();
    let core = f.core.clone();
    let call = tokio::spawn(async move {
        core.upload_group_photo(
            review,
            ATTEMPT.into(),
            CancellationToken::new(),
            Arc::new(()),
        )
        .await
    });
    until(|| {
        f.events()
            .iter()
            .any(|event| event["kind"] == "parent" && event["method"] == "group.edit_photo")
    })
    .await;
    assert_eq!(f.count("managed_source"), 1);
    assert!(
        f.held(),
        "the admitted parent still owns the original Source"
    );
    {
        let db = f.core.open_db().unwrap();
        let conn = db.conn();
        let original: String = conn
            .query_row(
                "SELECT intent_json FROM managed_source WHERE stage_id=?1",
                [STAGE],
                |r| r.get(0),
            )
            .unwrap();
        // Production must reject identity changes. The corruption below is
        // deliberately confined to this isolated test database, after proving
        // that the real immutable-identity trigger protects the admitted row.
        let blocked = conn
            .execute(
                "UPDATE managed_source SET intent_json='{}' WHERE stage_id=?1",
                [STAGE],
            )
            .unwrap_err();
        assert!(
            matches!(blocked, rusqlite::Error::SqliteFailure(ref error, Some(ref message))
            if error.extended_code == 1811 && message == "managed source identity is immutable")
        );
        assert_eq!(
            conn.query_row(
                "SELECT intent_json FROM managed_source WHERE stage_id=?1",
                [STAGE],
                |r| r.get::<_, String>(0)
            )
            .unwrap(),
            original
        );
        let trigger: String = conn.query_row(
            "SELECT sql FROM sqlite_schema WHERE type='trigger' AND name='managed_source_identity_immutable'", [], |r| r.get(0),
        ).unwrap();
        // TEST-ONLY fault injection: atomically corrupt the durable intent and
        // restore the exact original trigger before the actual source callback.
        // No production schema or writer/retirement authority is changed.
        let tx = conn.unchecked_transaction().unwrap();
        tx.execute_batch("DROP TRIGGER managed_source_identity_immutable")
            .unwrap();
        assert_eq!(
            tx.execute(
                "UPDATE managed_source SET intent_json='{}' WHERE stage_id=?1",
                [STAGE]
            )
            .unwrap(),
            1
        );
        tx.execute_batch(&trigger).unwrap();
        tx.commit().unwrap();
        assert_eq!(
            conn.query_row(
                "SELECT intent_json FROM managed_source WHERE stage_id=?1",
                [STAGE],
                |r| r.get::<_, String>(0)
            )
            .unwrap(),
            "{}"
        );
        assert_eq!(conn.query_row("SELECT sql FROM sqlite_schema WHERE type='trigger' AND name='managed_source_identity_immutable'", [], |r| r.get::<_, String>(0)).unwrap(), trigger);
    }
    assert!(call.await.unwrap().is_err());
    assert!(
        f.events()
            .iter()
            .any(|event| event["kind"] == "callback" && event["ok"] == false)
    );
    assert!(!f.events().iter().any(|event| event["kind"] == "bytes"));
    assert_eq!(f.count("managed_source"), 1);
    assert!(f.stage().join("bytes").exists());
    f.no_message_artifacts();
    f.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn forced_original_process_kill_drains_resources_without_replay_or_retirement() {
    let f = Fixture::new("stubborn").await;
    let review = f.review().await.unwrap();
    let drops = Arc::new(AtomicUsize::new(0));
    let core = f.core.clone();
    let actual = Arc::new(Actual(drops.clone()));
    let call = tokio::spawn(async move {
        core.upload_group_photo(review, ATTEMPT.into(), CancellationToken::new(), actual)
            .await
    });
    until(|| f.events().iter().any(|event| event["kind"] == "bytes")).await;
    call.abort();
    let _ = call.await;
    assert!(f.held());
    assert_eq!(drops.load(Ordering::SeqCst), 0);
    f.core.host().disable_plugin("fixture").await.unwrap();
    until(|| drops.load(Ordering::SeqCst) == 1 && !f.held()).await;
    assert!(!f.held());
    assert_eq!(f.count("managed_source"), 1);
    assert!(f.stage().join("bytes").exists());
    f.no_message_artifacts();
    f.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn original_native_interval_is_not_replaced_by_a_new_current_matching_account() {
    let f = Fixture::new("valid").await;
    let origin = f
        .core
        .host()
        .capture_group_photo_origin(
            f.core
                .accounts()
                .storage_observation_for("owner")
                .await
                .unwrap(),
        )
        .await
        .unwrap();
    let ready = f.ready().await;
    f.core.host().restart_plugin("fixture").await.unwrap();
    assert!(
        f.core
            .host()
            .preview_group_photo(origin, ready, CancellationToken::new(), Arc::new(()))
            .await
            .is_err()
    );
    assert!(!f.events().iter().any(|event| event["kind"] == "parent"));
    assert_eq!(f.count("managed_source"), 0);
    f.no_message_artifacts();
    f.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sealed_human_review_releases_real_ready_flock_and_actual_owner_without_renewing_admission() {
    let f=Fixture::new("valid").await;
    let original=f.core.accounts().storage_observation_for("owner").await.unwrap();
    let origin=f.core.host().capture_group_photo_origin(original).await.unwrap();
    let deadline=Instant::now()+Duration::from_secs(30);
    let drops=Arc::new(AtomicUsize::new(0));
    let (actual,settled)=settled_owner(Arc::new(Actual(drops.clone())));
    let review=f.core.host().preview_group_photo_until(&origin,f.ready().await,CancellationToken::new(),actual,deadline).await.unwrap();
    await_settled(settled, &f).await;
    assert_eq!(review.expires_at(),deadline);assert!(!f.held());assert_eq!(drops.load(Ordering::SeqCst),1);
    // A deliberate later preview borrows the SAME opaque original origin.
    let again=f.core.host().preview_group_photo_until(&origin,f.ready().await,CancellationToken::new(),Arc::new(()),deadline).await.unwrap();assert_eq!(again.expires_at(),deadline);drop((review,again));
    f.core.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn expired_original_admission_never_publishes_preview_and_final_stage_drift_cannot_be_repaired() {
    let f=Fixture::new("valid").await;
    let storage=f.core.accounts().storage_observation_for("owner").await.unwrap();let origin=f.core.host().capture_group_photo_origin(storage).await.unwrap();
    let result=f.core.host().preview_group_photo_until(&origin,f.ready().await,CancellationToken::new(),Arc::new(()),Instant::now()-Duration::from_millis(1)).await;
    assert!(result.is_err());assert!(f.events().is_empty());assert!(!f.held());
    let review=f.review().await.unwrap();let bytes=f.stage().join("bytes");fs::set_permissions(&bytes,fs::Permissions::from_mode(0o600)).unwrap();fs::write(&bytes,b"drift").unwrap();fs::set_permissions(&bytes,fs::Permissions::from_mode(0o400)).unwrap();
    assert!(f.core.upload_group_photo(review,ATTEMPT.into(),CancellationToken::new(),Arc::new(())).await.is_err());assert_eq!(f.count("managed_source"),0);assert!(!f.events().iter().any(|e|e["kind"]=="bytes"));f.no_message_artifacts();f.core.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sealed_review_cannot_adopt_a_new_matching_native_interval_after_human_review() {
    let f=Fixture::new("valid").await;let review=f.review().await.unwrap();assert!(!f.held());
    f.core.host().restart_plugin("fixture").await.unwrap();
    assert!(f.core.upload_group_photo(review,ATTEMPT.into(),CancellationToken::new(),Arc::new(())).await.is_err());
    assert_eq!(f.count("managed_source"),0);assert!(!f.events().iter().any(|e|e["kind"]=="bytes"));f.no_message_artifacts();f.core.shutdown().await;
}
