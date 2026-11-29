//! Real failed FULL commit, actual queued events/FDs and real shutdown; no closure factory.
use super::*;
use crate::{host::OwnedEventSink,runtime::{CoreChange,DataDirectoryLock,ManagedProofError}};
use ch_protocol::events::{ConversationsUpsertEvent,Event};
use std::{os::unix::fs::MetadataExt,sync::{atomic::{AtomicBool,Ordering},mpsc}};

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_critical_commit_failure_rejects_queued_events_and_keeps_real_fd_work_until_drain() {
    let f=Fixture::new(false).await;f.core.drain_initial_references_for_test().await;
    let directory=Arc::new(DataDirectoryLock::acquire(f.temp.path()).unwrap());f.core.bind_data_directory_lock(&directory).unwrap();
    f.core.accounts().start("owner").await.unwrap();f.core.stop_host_forwarding_for_test().await;
    let view=f.core.accounts().host_storage_view().unwrap();
    let (_,origin)=f.core.managed_sources().directory_jobs().run(move||view.capture("fixture","owner")).await.unwrap().unwrap();
    let binding=f.core.accounts().storage_binding_for("owner").await.unwrap();
    let observed=std::fs::metadata(f.stage().join("bytes")).unwrap();
    let handles=||std::fs::read_dir("/proc/self/fd").unwrap().filter_map(|entry|
        std::fs::metadata(entry.ok()?.path()).ok()).filter(|m|m.dev()==observed.dev()&&m.ino()==observed.ino()).count();
    assert_eq!(handles(),0);
    f.core.open_db().unwrap().conn().execute_batch("CREATE TABLE deferred_storage_fault(
        owner TEXT REFERENCES account(account_id) DEFERRABLE INITIALLY DEFERRED)").unwrap();
    let mut events=f.core.subscribe();let queue=f.core.ingest().reference_queue();
    let jobs=f.core.managed_sources().copy_jobs();let worker_jobs=jobs.clone();let proofs=f.core.managed_proofs().clone();
    let (started,ready)=oneshot::channel();let (fail,fail_now)=mpsc::channel();
    let (failed,faulted)=oneshot::channel();let (release,paused)=mpsc::channel();
    let request=tokio::spawn(async move {jobs.run_scoped(move|work| {
        let writer=proofs.reserve_exclusive(&worker_jobs,&work).unwrap();
        let proof=VerifiedStageBinding::verify_ready(&binding,STAGE,1024,|_|Ok(())).unwrap();
        // Descriptive pending metadata is NOT a physical operation/close result.
        writer.with_transaction(|scope|->rusqlite::Result<()> {
            scope.transaction().execute("INSERT INTO managed_ready_retirement(stage_id,nonce,birth_nonce,client_id,
                account_id,plugin_id,account_created_at,path,identity_json,created_at,updated_at)
                SELECT stage_id,'dddddddddddddddddddddddddddddddd',nonce,client_id,account_id,plugin_id,
                account_created_at,path,identity_json,0,0 FROM managed_stage_publication WHERE stage_id=?1",[STAGE])?;Ok(())
        }).unwrap().unwrap();
        started.send(()).unwrap();fail_now.recv_timeout(Duration::from_secs(10)).unwrap();
        let result=writer.with_transaction(|scope|->rusqlite::Result<()> {
            scope.transaction().execute("INSERT INTO deferred_storage_fault VALUES('missing-owner')",[])?;Ok(())
        });
        assert!(matches!(result,Err(ManagedProofError::CommitUnknown(_))));
        failed.send(()).unwrap();paused.recv_timeout(Duration::from_secs(10)).unwrap();
        // Every real byte/stage/flock descriptor closes before releasing writer.
        drop(proof);drop(writer);
    }).await});
    tokio::time::timeout(Duration::from_secs(5),ready).await.unwrap().unwrap();assert_eq!(handles(),1);
    let called=Arc::new(AtomicBool::new(false));let actual=called.clone();let core=f.core.clone();
    let normal=tokio::spawn(async move {core.ingest().with_metadata(move||actual.store(true,Ordering::Release)).await});
    let core=f.core.clone();let delivery=tokio::spawn(async move {
        core.ingest().deliver_owned("fixture",origin,Event::ConversationsUpsert(ConversationsUpsertEvent {
            account_id:"owner".into(),conversations:vec![],
        })).await
    });
    tokio::time::timeout(Duration::from_secs(5),async {
        while queue.waiting_for_test()<2 {tokio::task::yield_now().await;}
    }).await.unwrap();assert!(!called.load(Ordering::Acquire));assert!(!delivery.is_finished());
    fail.send(()).unwrap();tokio::time::timeout(Duration::from_secs(5),faulted).await.unwrap().unwrap();
    assert!(f.core.storage_failed());
    tokio::time::timeout(Duration::from_secs(5),async {
        loop {if matches!(events.recv().await.unwrap(),CoreChange::StorageUnavailable) {break;}}
    }).await.unwrap();
    request.abort();assert!(request.await.unwrap_err().is_cancelled());
    assert_eq!(handles(),1);assert!(DataDirectoryLock::acquire(f.temp.path()).is_err());
    assert!(f.core.managed_sources().catalog().exclude_readers_for_test().is_err());
    let core=f.core.clone();let closing=tokio::spawn(async move {core.shutdown().await;});
    tokio::task::yield_now().await;closing.abort();assert!(closing.await.unwrap_err().is_cancelled());
    let mut second=Box::pin(f.core.shutdown());
    assert!(tokio::time::timeout(Duration::from_millis(20),&mut second).await.is_err());assert_eq!(handles(),1);
    release.send(()).unwrap();
    assert!(tokio::time::timeout(Duration::from_secs(5),normal).await.unwrap().unwrap().is_err());
    assert!(tokio::time::timeout(Duration::from_secs(5),delivery).await.unwrap().unwrap().is_err(),"storage rejection must not become success ACK");
    tokio::time::timeout(Duration::from_secs(5),second).await.unwrap();assert_eq!(handles(),0);
    assert!(!called.load(Ordering::Acquire));
    let late=called.clone();
    assert!(f.core.ingest().with_metadata(move||late.store(true,Ordering::Release)).await.is_err());
    assert!(!called.load(Ordering::Acquire));
    assert_eq!(f.count("managed_ready_retirement"),1);assert_eq!(f.count("managed_ready_retained"),0);
    assert_eq!(f.count("managed_ready_receipt"),0);f.assert_no_admission();f.assert_no_wire();
    f.close().await;drop(directory);
}
