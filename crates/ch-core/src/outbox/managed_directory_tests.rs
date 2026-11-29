use super::*;
use crate::runtime::DataDirectoryLock;

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn actual_verified_byte_and_flock_descriptors_keep_bound_kernel_ownership_after_core_drop() {
    let f=Fixture::new(false).await;
    let bytes=f.stage().join("bytes");
    let lock=Arc::new(DataDirectoryLock::acquire(f.temp.path()).unwrap());
    f.core.bind_data_directory_lock(&lock).unwrap();
    let binding=f.core.accounts().storage_binding_for("owner").await.unwrap();
    let proof=VerifiedStageBinding::verify_ready(&binding,STAGE,1024,|_|Ok(())).unwrap();
    drop(binding);drop(lock);
    assert!(DataDirectoryLock::acquire(f.temp.path()).is_err());
    // The existing proof owns real bytes, stage directory and flock descriptors;
    // its genuine read scope extends kernel ownership, without creating a new
    // reader or declaring any remote/historical reader closed.
    let Fixture {temp,core,outbox,..}=f;
    outbox.shutdown().await;core.shutdown().await;drop(outbox);drop(core);
    assert!(DataDirectoryLock::acquire(temp.path()).is_err(),"actual proof FDs remain alive");
    drop(proof);
    let next=DataDirectoryLock::acquire(temp.path()).unwrap();
    assert_eq!(std::fs::read(bytes).unwrap(),b"synthetic bytes");
    drop(next);
}
