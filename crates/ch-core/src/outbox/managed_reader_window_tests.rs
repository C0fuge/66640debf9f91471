//! Genuine locks, protected copies and real descriptors; no cleanup result provider.
use super::*;
use crate::{managed_stage::Error,runtime::DataDirectoryLock};

fn unchanged(f:&Fixture,metadata:&[u8]) {
    assert_eq!(std::fs::read(f.stage().join("bytes")).unwrap(),b"synthetic bytes");
    assert_eq!(std::fs::read(f.stage().join("manifest.json")).unwrap(),metadata);
    for table in ["managed_source","managed_ready_retirement","managed_ready_receipt","outbox"] {assert_eq!(f.count(table),0);}
    assert_eq!(f.count("managed_stage_publication"),1);f.assert_no_wire();
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn unbound_foreign_and_actual_live_reader_windows_refuse_without_any_retirement_effect() {
    let f=Fixture::new(false).await;let foreign=Fixture::new(false).await;
    f.core.drain_initial_references_for_test().await;
    let metadata=std::fs::read(f.stage().join("manifest.json")).unwrap();
    let binding=f.core.accounts().storage_binding_for("owner").await.unwrap();
    assert!(matches!(f.core.stage_publisher().check_retirement_window(&binding,STAGE.into()).await,Err(Error::TargetChanged)));
    let directory=Arc::new(DataDirectoryLock::acquire(f.temp.path()).unwrap());
    f.core.bind_data_directory_lock(&directory).unwrap();
    let wrong=foreign.core.accounts().storage_binding_for("owner").await.unwrap();
    assert!(matches!(f.core.stage_publisher().check_retirement_window(&wrong,STAGE.into()).await,Err(Error::TargetChanged)));
    let reader=VerifiedStageBinding::verify_ready(&binding,STAGE,1024,|_|Ok(())).unwrap();
    assert!(matches!(f.core.stage_publisher().check_retirement_window(&binding,STAGE.into()).await,Err(Error::Busy)));
    unchanged(&f,&metadata);drop(reader);
    f.core.stage_publisher().check_retirement_window(&binding,STAGE.into()).await.unwrap();
    unchanged(&f,&metadata);drop(binding);drop(wrong);foreign.close().await;f.close().await;drop(directory);
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn lost_inspection_caller_keeps_actual_exclusion_kernel_owner_and_descriptors_until_worker_drains() {
    let f=Fixture::new(false).await;f.core.drain_initial_references_for_test().await;
    let metadata=std::fs::read(f.stage().join("manifest.json")).unwrap();
    let directory=Arc::new(DataDirectoryLock::acquire(f.temp.path()).unwrap());
    f.core.bind_data_directory_lock(&directory).unwrap();
    let queue=f.core.ingest().reference_queue();
    let (release,hold,reached)=pause("pinned");f.core.stage_publisher().alias_checkpoint_for_test(hold);
    let core=f.core.clone();let request=tokio::spawn(async move {
        let binding=core.accounts().storage_binding_for("owner").await.unwrap();
        core.stage_publisher().check_retirement_window(&binding,STAGE.into()).await
    });
    tokio::time::timeout(Duration::from_secs(5),reached).await.unwrap().unwrap();
    assert!(matches!(f.core.stage_mutations().read_scope(),Err(Error::Busy)));
    // An ordinary constructor still cannot silently bypass the genuine writer.
    let core=f.core.clone();let ordinary=tokio::spawn(async move {core.accounts().list().await});
    tokio::time::timeout(Duration::from_secs(5),async {
        while queue.waiting_for_test()==0 {tokio::task::yield_now().await;}
    }).await.unwrap();
    assert!(!ordinary.is_finished());request.abort();assert!(request.await.unwrap_err().is_cancelled());
    ordinary.abort();assert!(ordinary.await.unwrap_err().is_cancelled());
    drop(directory);assert!(DataDirectoryLock::acquire(f.temp.path()).is_err());
    let core=f.core.clone();let closing=tokio::spawn(async move {core.shutdown().await;});
    tokio::time::timeout(Duration::from_secs(5),async {
        while !matches!(f.core.stage_mutations().read_scope(),Err(Error::Cancelled)) {tokio::task::yield_now().await;}
    }).await.unwrap();
    assert!(!closing.is_finished());assert!(DataDirectoryLock::acquire(f.temp.path()).is_err());
    release.release();tokio::time::timeout(Duration::from_secs(5),closing).await.unwrap().unwrap();
    let replacement=DataDirectoryLock::acquire(f.temp.path()).unwrap();
    unchanged(&f,&metadata);drop(replacement);f.close().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn real_kernel_name_and_ready_namespace_replacements_refuse_the_inspected_window() {
    for kernel in [false,true] {
        let f=Fixture::new(false).await;f.core.drain_initial_references_for_test().await;
        let metadata=std::fs::read(f.stage().join("manifest.json")).unwrap();
        let directory=Arc::new(DataDirectoryLock::acquire(f.temp.path()).unwrap());
        f.core.bind_data_directory_lock(&directory).unwrap();
        let binding=f.core.accounts().storage_binding_for("owner").await.unwrap();
        let moved=f.stage().with_file_name("moved-stage");
        let replacement=if kernel {
            std::fs::rename(f.temp.path().join("app.lock"),f.temp.path().join("previous.lock")).unwrap();
            Some(DataDirectoryLock::acquire(f.temp.path()).unwrap())
        } else {
            std::fs::rename(f.stage(),&moved).unwrap();
            std::fs::create_dir(f.stage()).unwrap();None
        };
        assert!(f.core.stage_publisher().check_retirement_window(&binding,STAGE.into()).await.is_err());
        if !kernel {std::fs::remove_dir(f.stage()).unwrap();std::fs::rename(moved,f.stage()).unwrap();}
        unchanged(&f,&metadata);drop(binding);f.close().await;drop(replacement);drop(directory);
    }
}
