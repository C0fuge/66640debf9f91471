//! Actual synthetic resource copies and namespace changes, never outcome providers.
use super::*;
fn description(f:&Fixture,stage:String)->crate::managed_stage::CopyDescription {
 let m:Manifest=serde_json::from_slice(&std::fs::read(f.stage().join("manifest.json")).unwrap()).unwrap();
 crate::managed_stage::CopyDescription {stage_id:stage,scope:m.scope,created:1,name:"capacity.bin".into(),size:1,limit:1024,mp4_video:false}
}
fn legacy(f:&Fixture,n:u64) {
 let mut m:Manifest=serde_json::from_slice(&std::fs::read(f.stage().join("manifest.json")).unwrap()).unwrap();
 m.stage_id=format!("{n:032x}");m.client_id=format!("{:032x}",n+1000);
 let stage=f.core.host().config().upload_dir("owner").join(&m.stage_id);std::fs::create_dir(&stage).unwrap();
 std::fs::set_permissions(&stage,std::fs::Permissions::from_mode(0o700)).unwrap();
 std::fs::write(stage.join("bytes"),b"synthetic bytes").unwrap();
 std::fs::set_permissions(stage.join("bytes"),std::fs::Permissions::from_mode(0o400)).unwrap();
 m.fingerprint=Fingerprint::from(std::fs::metadata(stage.join("bytes")).unwrap());
 std::fs::write(stage.join("manifest.json"),serde_json::to_vec(&m).unwrap()).unwrap();
 std::fs::set_permissions(stage.join("manifest.json"),std::fs::Permissions::from_mode(0o600)).unwrap();
}
#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn mixed_legacy_and_protected_copies_share_the_actual_sixteen_slot_boundary() {
 let f=Fixture::new(false).await;let owner=f.core.accounts().storage_binding_for("owner").await.unwrap();
 for n in 1..=14 {legacy(&f,n);}
 f.core.stage_publisher().check_capacity(&owner,1).await.unwrap();
 f.core.stage_publisher().copy(owner.retain_binding(),description(&f,"a".repeat(32)),memory_copy(b"x"),|_|Ok(())).await.unwrap();
 assert_eq!(f.count("managed_stage_publication"),2,"fourteen legacy resources are still counted");
 assert!(matches!(f.core.stage_publisher().check_capacity(&owner,1).await,Err(crate::managed_stage::Error::Busy)));
 assert!(matches!(f.core.stage_publisher().copy(owner,description(&f,"b".repeat(32)),memory_copy(b"x"),
     |_|panic!("capacity must refuse before reading or allocating")).await,Err(crate::managed_stage::Error::Busy)));
 assert!(!f.core.host().config().upload_dir("owner").join("b".repeat(32)).exists());f.close().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn missing_original_named_ready_or_source_remains_charged_across_cold_start() {
 for admitted in [false,true] {
 let f=Fixture::new(admitted).await;let owner=f.core.accounts().storage_binding_for("owner").await.unwrap();
 if admitted {let item=f.outbox.enqueue_managed_file_checked(f.claim().await).await.unwrap();
     assert_eq!(f.outbox.get(item.id).unwrap().state,OutboxState::Queued);}
 f.core.stage_publisher().check_capacity(&owner,1).await.unwrap();
 std::fs::rename(f.stage(),f.temp.path().join("moved-original-stage")).unwrap();
 assert!(matches!(f.core.stage_publisher().check_capacity(&owner,1).await,Err(crate::managed_stage::Error::Busy)));
 assert_eq!(f.count("managed_stage_publication"),1);drop(owner);f.core.shutdown().await;
 let mut config=CoreConfig::new(f.temp.path(),f.secrets.clone());config.host=f.core.host().config().clone();config.autostart=false;
 let cold=Core::open(config).await.unwrap();let owner=cold.accounts().storage_binding_for("owner").await.unwrap();
 assert!(matches!(cold.stage_publisher().check_capacity(&owner,1).await,Err(crate::managed_stage::Error::Busy)));
 assert_eq!(std::fs::read(f.temp.path().join("moved-original-stage/bytes")).unwrap(),b"synthetic bytes");
 drop(owner);cold.shutdown().await;f.close().await;
 }
}
#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn named_claimed_source_is_counted_without_forgetting_replaced_manifest_inodes() {
 let f=Fixture::new(true).await;
 let directory=Arc::new(crate::runtime::DataDirectoryLock::acquire(f.temp.path()).unwrap());
 f.core.bind_data_directory_lock(&directory).unwrap();
 let owner=f.core.accounts().storage_binding_for("owner").await.unwrap();
 f.core.stage_publisher().check_capacity(&owner,1).await.unwrap();
 let claim=f.claim().await;
 assert!(matches!(f.core.stage_publisher().check_capacity(&owner,1).await,Err(crate::managed_stage::Error::Busy)),
     "the actual live claim still owns the reader cohort");
 let item=f.outbox.enqueue_managed_file_checked(claim).await.unwrap();
 f.core.stage_publisher().check_capacity(&owner,1).await.unwrap();
 assert_eq!(f.outbox.get(item.id).unwrap().state,OutboxState::Queued);assert_eq!(f.count("managed_source"),1);
 std::fs::rename(f.stage(),f.temp.path().join("moved-stage")).unwrap();
 assert!(matches!(f.core.stage_publisher().check_capacity(&owner,1).await,Err(crate::managed_stage::Error::Busy)));
 assert_eq!(f.count("managed_source"),1);drop(owner);f.close().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn lost_copy_waiter_keeps_the_real_allocation_guard_until_actual_worker_settlement() {
 let f=Fixture::new(false).await;let owner=f.core.accounts().storage_binding_for("owner").await.unwrap();
 let publisher=f.core.stage_publisher().clone();let binding=owner.retain_binding();let description=description(&f,"c".repeat(32));
 let (release,hook,entered)=pause("capacity-copy");
 let caller=tokio::spawn(async move {publisher.copy(binding,description,memory_copy(b"x"),move|n| {
     if n==1 {hook("capacity-copy");}Ok(())
 }).await});
 entered.await.unwrap();caller.abort();assert!(matches!(caller.await,Err(error) if error.is_cancelled()));
 assert!(matches!(f.core.stage_publisher().check_capacity(&owner,1).await,Err(crate::managed_stage::Error::Busy)));
 release.release();
 tokio::time::timeout(Duration::from_secs(5),async {
     loop {if f.core.stage_publisher().check_capacity(&owner,1).await.is_ok() {break;}
         tokio::time::sleep(Duration::from_millis(10)).await;}
 }).await.unwrap();
 assert_eq!(f.count("managed_stage_publication"),2);
 assert_eq!(std::fs::read(f.core.host().config().upload_dir("owner").join("c".repeat(32)).join("bytes")).unwrap(),b"x");
 drop(owner);f.close().await;
}
