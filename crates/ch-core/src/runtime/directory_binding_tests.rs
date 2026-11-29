use super::*;
use crate::{host::MemorySecretStore,runtime::DataDirectoryLock,managed_stage::Error};
use std::os::unix::fs::symlink;

async fn open(root:&Path)->Core {
    let mut config=CoreConfig::new(root,Arc::new(MemorySecretStore::new()));config.autostart=false;
    Core::open(config).await.unwrap()
}

#[tokio::test]
async fn genuine_lock_is_bound_to_one_actual_core_and_foreign_directory_is_refused() {
    let root=tempfile::tempdir().unwrap();let other=tempfile::tempdir().unwrap();
    let actual=Arc::new(DataDirectoryLock::acquire(root.path()).unwrap());
    let foreign=Arc::new(DataDirectoryLock::acquire(other.path()).unwrap());
    let first=open(root.path()).await;let second=open(root.path()).await;
    assert!(first.bind_data_directory_lock(&foreign).is_err());
    first.bind_data_directory_lock(&actual).unwrap();
    first.bind_data_directory_lock(&actual).unwrap();
    assert!(second.bind_data_directory_lock(&actual).is_err(),"same directory is not the same Core issuer");
    let reader=first.stage_mutations().read_scope().unwrap();drop(reader);
    assert!(DataDirectoryLock::acquire(root.path()).is_err());
    second.shutdown().await;first.shutdown().await;
    assert!(first.bind_data_directory_lock(&actual).is_err(),"closed composition cannot rebind");
    drop(first);drop(second);drop(actual);drop(foreign);
    DataDirectoryLock::acquire(root.path()).unwrap();
}

#[tokio::test]
async fn active_real_reader_blocks_binding_and_expired_binding_never_falls_back_or_rearms() {
    let root=tempfile::tempdir().unwrap();let core=open(root.path()).await;
    let actual=Arc::new(DataDirectoryLock::acquire(root.path()).unwrap());
    let path=root.path().join("isolated-reader");std::fs::write(&path,b"synthetic").unwrap();
    let scope=core.stage_mutations().read_scope().unwrap();
    let file=std::fs::File::open(&path).unwrap();
    assert!(core.bind_data_directory_lock(&actual).is_err());
    drop(file);drop(scope);core.bind_data_directory_lock(&actual).unwrap();
    // Weak association never manufactures ownership after the actual last lock
    // owner disappears. This is an intentionally invalid embedding lifetime.
    drop(actual);
    assert!(matches!(core.stage_mutations().read_scope(),Err(Error::TargetChanged)));
    let replacement=Arc::new(DataDirectoryLock::acquire(root.path()).unwrap());
    assert!(core.bind_data_directory_lock(&replacement).is_err());
    assert!(matches!(core.stage_mutations().read_scope(),Err(Error::TargetChanged)));
    core.shutdown().await;
}

#[tokio::test]
async fn every_bound_reader_rechecks_original_configured_alias_against_the_genuine_kernel_owner() {
    let outer=tempfile::tempdir().unwrap();let original=outer.path().join("original");let other=outer.path().join("other");
    std::fs::create_dir(&original).unwrap();std::fs::create_dir(&other).unwrap();
    let configured=outer.path().join("configured");symlink(&original,&configured).unwrap();
    let actual=Arc::new(DataDirectoryLock::acquire(&original).unwrap());
    let core=open(&configured).await;core.bind_data_directory_lock(&actual).unwrap();
    drop(core.stage_mutations().read_scope().unwrap());
    std::fs::remove_file(&configured).unwrap();symlink(&other,&configured).unwrap();
    actual.check_current().unwrap();
    assert!(matches!(core.stage_mutations().read_scope(),Err(Error::TargetChanged)));
    assert!(!other.join(DB_FILE).exists(),"a rejected metadata check never creates another Core DB");
    assert!(DataDirectoryLock::acquire(&original).is_err());
    std::fs::remove_file(&configured).unwrap();symlink(&original,&configured).unwrap();
    core.shutdown().await;
}
