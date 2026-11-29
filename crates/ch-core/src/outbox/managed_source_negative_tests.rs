//! Real native Sent lineage; SQL phase hints never authorize physical cleanup.
use super::*;
use crate::runtime::DataDirectoryLock;
fn config(f:&Fixture)->CoreConfig {
 let mut c=CoreConfig::new(f.temp.path(),f.secrets.clone());c.host=f.core.host().config().clone();c.autostart=false;c
}
fn journal(f:&Fixture,target:&str) {
 let db=f.core.open_db().unwrap();let tx=db.transaction().unwrap();
 tx.execute("INSERT INTO managed_source_retirement(source_id,stage_id,nonce,birth_nonce,client_id,dispatch_id,dispatch_nonce,
 producer_nonce,account_id,plugin_id,account_created_at,chat_id,topic_id,path,fingerprint_json,canonical_evidence_json,response_digest,created_at,updated_at)
 SELECT s.id,s.stage_id,?1,b.nonce,s.client_id,d.id,d.nonce,p.nonce,s.account_id,s.plugin_id,s.account_created_at,
 s.chat_id,s.topic_id,s.path,s.fingerprint_json,'{}',d.response_digest,2,2 FROM managed_source s
 JOIN managed_stage_publication b ON b.source_id=s.id JOIN managed_dispatch d ON d.id=s.settled_dispatch_id
 JOIN managed_producer p ON p.id=d.producer_id",["d".repeat(32)]).unwrap();
 for phase in ["intent","marked","bytes_absent","stage_absent"] {
  tx.execute("UPDATE managed_source_retirement SET phase=?1",[phase]).unwrap();if phase==target {break;}
 }
 tx.commit().unwrap();
}
async fn sent()->Fixture {
 let f=Fixture::with_mode(true,Some("success")).await;
 let item=f.outbox.enqueue_managed_file_checked(f.claim().await).await.unwrap();f.outbox.start().unwrap();
 wait_native_state(&f,item.id,OutboxState::Sent).await;native_observation_tests::observed(&f).await;
 f.outbox.shutdown().await;f.core.shutdown().await;f
}
#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn source_pending_phases_become_only_locked_negative_history_without_resuming_or_recreating_native_observation() {
 for phase in ["intent","marked","bytes_absent","stage_absent"] {
  let f=sent().await;let metadata=std::fs::read(f.stage().join("manifest.json")).unwrap();
  let wire=std::fs::read(f.temp.path().join("wire")).unwrap();journal(&f,phase);
  assert!(matches!(Core::open(config(&f)).await,Err(RuntimeError::ManagedLifetimeRecoveryUnavailable)));
  let directory=Arc::new(DataDirectoryLock::acquire(f.temp.path()).unwrap());
  let mut c=config(&f);c.directory_lock=Some(directory.clone());let cold=Core::open(c).await.unwrap();
  assert_eq!(f.count("managed_source_retirement"),0);assert_eq!(f.count("managed_source_retained"),1);
  assert_eq!(f.count("managed_source"),1);assert_eq!(f.count("managed_dispatch"),1);assert_eq!(f.count("managed_sent_receipt"),1);
  assert_eq!(cold.managed_sources().census(),(0,0,1));assert_eq!(cold.managed_sources().owner_barriers().native_observations_for_test(),0);
  assert_eq!(cold.open_db().unwrap().conn().query_row("SELECT last_phase FROM managed_source_retained",[],|r|r.get::<_,String>(0)).unwrap(),phase);
  let owner=cold.accounts().storage_binding_for("owner").await.unwrap();
  assert!(cold.stage_publisher().check_capacity(&owner,1).await.is_err());drop(owner);
  assert_eq!(std::fs::read(f.stage().join("bytes")).unwrap(),b"synthetic bytes");
  assert_eq!(std::fs::read(f.stage().join("manifest.json")).unwrap(),metadata);
  assert_eq!(std::fs::read(f.temp.path().join("wire")).unwrap(),wire);
  drop(directory);assert!(DataDirectoryLock::acquire(f.temp.path()).is_err());cold.shutdown().await;drop(cold);
  let mut c=config(&f);c.directory_lock=Some(Arc::new(DataDirectoryLock::acquire(f.temp.path()).unwrap()));
  let cold=Core::open(c).await.unwrap();assert_eq!(cold.managed_sources().census(),(0,0,1));
  assert_eq!(std::fs::read(f.temp.path().join("wire")).unwrap(),wire);cold.shutdown().await;drop(cold);f.close().await;
 }
}
#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn source_negative_handoff_refuses_normal_durability_foreign_owner_and_oversized_metadata_without_touching_files() {
 for mode in ["normal","foreign","owner","budget"] {
  let f=sent().await;let before=std::fs::read(f.stage().join("manifest.json")).unwrap();journal(&f,"intent");
  let foreign=tempfile::tempdir().unwrap();
  let directory=Arc::new(DataDirectoryLock::acquire(if mode=="foreign" {foreign.path()} else {f.temp.path()}).unwrap());
  if mode=="normal" {
   let normal=f.core.open_db().unwrap();assert!(crate::managed_sources::retain_pending_source(&normal,f.core.host().config(),&directory).is_err());
  } else {
   if mode!="foreign" {
    let db=f.core.open_db().unwrap();db.conn().execute_batch("DROP TRIGGER managed_source_retirement_immutable;PRAGMA ignore_check_constraints=ON;").unwrap();
    let sql=if mode=="owner" {"UPDATE managed_source_retirement SET plugin_id='foreign'"} else {
     "UPDATE managed_source_retirement SET canonical_evidence_json=printf('%.*c',1048577,'x')"};
    db.conn().execute(sql,[]).unwrap();db.conn().execute_batch("PRAGMA ignore_check_constraints=OFF").unwrap();
   }
   let mut c=config(&f);c.directory_lock=Some(directory.clone());assert!(Core::open(c).await.is_err(),"{mode}");
  }
  assert_eq!(f.count("managed_source_retirement"),1);assert_eq!(f.count("managed_source_retained"),0);
  assert_eq!(std::fs::read(f.stage().join("manifest.json")).unwrap(),before);
  assert_eq!(std::fs::read(f.stage().join("bytes")).unwrap(),b"synthetic bytes");drop(directory);f.close().await;
 }
}
