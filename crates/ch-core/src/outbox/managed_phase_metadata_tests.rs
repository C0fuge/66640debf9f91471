//! Real metadata descriptors, kernel scopes and actual atomic phase writers.
use super::*;
use crate::{runtime::DataDirectoryLock,managed_stage::Error};
use std::os::unix::fs::MetadataExt;
async fn bound(f:&Fixture)->(Arc<DataDirectoryLock>,crate::runtime::AccountStorageBinding) {
 let directory=Arc::new(DataDirectoryLock::acquire(f.temp.path()).unwrap());f.core.bind_data_directory_lock(&directory).unwrap();
 let owner=f.core.accounts().storage_binding_for("owner").await.unwrap();(directory,owner)
}
#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn an_actual_old_metadata_reader_keeps_its_close_cohort_unsettled_until_fd_and_scope_drop() {
 let f=Fixture::new(false).await;let (_directory,owner)=bound(&f).await;
 f.core.stage_publisher().check_capacity(&owner,1).await.unwrap();
 let readers=f.core.stage_mutations().read_scope().unwrap();
 let file=std::fs::File::open(f.stage().join("manifest.json")).unwrap();let original=file.metadata().unwrap();
 let claim=f.claim().await;drop(claim);
 assert_eq!(file.metadata().unwrap().nlink(),0,"the actual reader still pins the old unlinked metadata");
 assert_ne!(std::fs::metadata(f.stage().join("manifest.json")).unwrap().ino(),original.ino());
 assert!(matches!(f.core.stage_publisher().check_capacity(&owner,1).await,Err(Error::Busy)));
 drop(file);
 assert!(matches!(f.core.stage_publisher().check_capacity(&owner,1).await,Err(Error::Busy)),
     "a live tracked scope cannot be declared closed by a caller hint");
 drop(readers);
 f.core.stage_publisher().check_capacity(&owner,1).await.unwrap();
 assert_eq!(f.count("managed_stage_publication"),1);assert_eq!(f.count("managed_source"),0);
 assert_eq!(std::fs::read(f.stage().join("bytes")).unwrap(),b"synthetic bytes");
 drop(owner);f.close().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn unbound_reader_quiescence_cannot_settle_a_phase_metadata_origin() {
 let f=Fixture::new(false).await;let owner=f.core.accounts().storage_binding_for("owner").await.unwrap();
 f.core.stage_publisher().check_capacity(&owner,1).await.unwrap();drop(f.claim().await);
 assert!(matches!(f.core.stage_publisher().check_capacity(&owner,1).await,Err(Error::Busy)));
 assert_eq!(f.count("managed_stage_publication"),1);assert!(f.stage().join("bytes").exists());
 drop(owner);f.close().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn overlapping_actual_phase_scopes_preserve_negative_origins_until_real_quiescence() {
 let f=Fixture::new(false).await;let (_directory,owner)=bound(&f).await;
 let original:Manifest=serde_json::from_slice(&std::fs::read(f.stage().join("manifest.json")).unwrap()).unwrap();
 let other="b".repeat(32);
 f.core.stage_publisher().copy(owner.retain_binding(),crate::managed_stage::CopyDescription {
     stage_id:other.clone(),scope:original.scope,created:1,name:"other.bin".into(),size:1,limit:1024,mp4_video:false,
 },memory_copy(b"x"),|_|Ok(())).await.unwrap();
 f.core.stage_publisher().check_capacity(&owner,1).await.unwrap();
 let first=f.claim().await;
 let second=VerifiedStageBinding::verify_ready(&owner,&other,1024,|_|Ok(())).unwrap()
     .claim(Intent {caption:String::new(),as_file:true,spoiler:false, silent: false, schedule_at: None, recording_reply: None }).unwrap();
 // The filesystem may reuse an old metadata inode while both real phase scopes
 // overlap. A scan must retain its negative and wait, never permanently poison
 // the newly named stage from that temporary identity transition.
 assert!(matches!(f.core.stage_publisher().check_capacity(&owner,1).await,Err(Error::Busy)));
 drop(first);drop(second);
 f.core.stage_publisher().check_capacity(&owner,1).await.unwrap();
 assert_eq!(f.count("managed_stage_publication"),2);assert_eq!(f.count("managed_source"),0);
 drop(owner);f.close().await;
}
