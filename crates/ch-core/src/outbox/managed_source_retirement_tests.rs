//! Real native reads, exclusive kernel ownership, actual FS closure and FULLs.
use super::*;
use crate::{runtime::DataDirectoryLock,managed_stage::Error};
use std::os::unix::fs::MetadataExt;
async fn bound(f:&Fixture)->Arc<DataDirectoryLock> {
 f.core.drain_initial_references_for_test().await;
 let directory=Arc::new(DataDirectoryLock::acquire(f.temp.path()).unwrap());f.core.bind_data_directory_lock(&directory).unwrap();directory
}
async fn cleaned(f:&Fixture,stage:&str) {
 tokio::time::timeout(Duration::from_secs(10),async {
  loop {
   let db=f.core.open_db().unwrap();let exists:bool=db.conn().query_row("SELECT EXISTS(SELECT 1 FROM managed_source WHERE stage_id=?1)",[stage],|r|r.get(0)).unwrap();
   if !exists && f.core.managed_sources().census().1==0 {
    let owner=f.core.accounts().storage_binding_for("owner").await.unwrap();
    if f.core.stage_publisher().check_capacity(&owner,1).await.is_ok() {break;}
   }
   assert!(!f.core.storage_failed(),"actual Source cleanup entered negative control state");tokio::time::sleep(Duration::from_millis(5)).await;
  }
 }).await.unwrap();
}
fn handles(path:&std::path::Path,dev:u64,ino:u64)->usize {
 let deleted=std::path::PathBuf::from(format!("{} (deleted)",path.display()));
 std::fs::read_dir("/proc/self/fd").unwrap().filter_map(|entry| {
  let fd=entry.ok()?.path();let name=std::fs::read_link(&fd).ok()?;if name!=path && name!=deleted {return None;}
  std::fs::metadata(fd).ok()
 }).filter(|m|m.dev()==dev && m.ino()==ino).count()
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_automatic_source_cleanup_detaches_only_owned_slots_closes_fds_and_preserves_native_sent_history() {
 let f=Fixture::with_mode(true,Some("cycles")).await;let directory=bound(&f).await;
 let inode=std::fs::metadata(f.stage().join("bytes")).unwrap();let metadata=std::fs::metadata(f.stage().join("manifest.json")).unwrap();
 let held_metadata=Arc::new(Mutex::new(None));let observed=held_metadata.clone();let stage=f.stage();
 let original_byte=(inode.dev(),inode.ino());let db_path=f.core.db_path().to_owned();let source_path=f.stage().join("bytes");
 f.core.stage_publisher().source_checkpoint_for_test(Arc::new(move|phase| {
  if phase=="before_intent" {
   let db=ch_db::Db::open(&db_path).unwrap();
   assert_eq!(db.conn().query_row("SELECT count(*) FROM managed_ref WHERE path=?1",[source_path.to_str()],|r|r.get::<_,i64>(0)).unwrap(),3,
    "the actual native graph must exercise all three owned reference slots");
  }
  if phase=="before_mark" {
   let m=std::fs::metadata(stage.join("manifest.json")).unwrap();
   assert!(handles(&stage.join("manifest.json"),m.dev(),m.ino())>=2);
   *observed.lock().unwrap()=Some((m.dev(),m.ino()));
  }
  if phase=="closed" {
   let (dev,ino)=observed.lock().unwrap().unwrap();assert_eq!(handles(&stage.join("manifest.json"),dev,ino),0);
   assert_eq!(handles(&stage.join("bytes"),original_byte.0,original_byte.1),0);
  }
  Ok(())
 }));
 let item=f.outbox.enqueue_managed_file_checked(f.claim().await).await.unwrap();f.outbox.start().unwrap();
 wait_native_state(&f,item.id,OutboxState::Sent).await;cleaned(&f,STAGE).await;
 assert!(held_metadata.lock().unwrap().is_some());
 assert!(!f.stage().exists());assert_eq!(handles(&f.stage().join("bytes"),inode.dev(),inode.ino()),0);
 assert_eq!(handles(&f.stage().join("manifest.json"),metadata.dev(),metadata.ino()),0);
 for table in ["managed_source","managed_dispatch","managed_producer","managed_stage_publication","managed_source_retirement","managed_source_retained","outbox","media_file"] {assert_eq!(f.count(table),0,"{table}");}
 assert_eq!(f.count("managed_sent_receipt"),1);assert_eq!(f.count("message"),1);
 assert_eq!(f.outbox.get_by_client_id(&f.client).unwrap().unwrap().state,OutboxState::Sent);
 let db=f.core.open_db().unwrap();let media:serde_json::Value=serde_json::from_str(&db.conn().query_row("SELECT media_json FROM message",[],|r|r.get::<_,String>(0)).unwrap()).unwrap();
 assert!(media.get("path").is_none());assert_eq!(media["kind"],"document");assert_eq!(media["bytes"],15);
 assert_eq!(f.core.managed_sources().census(),(0,0,0));assert_eq!(f.core.managed_sources().catalog().view().inode_count(),0);
 assert_eq!(std::fs::read_to_string(f.temp.path().join("wire.closed")).unwrap(),"True");
 drop(db);f.close().await;drop(directory);
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn three_hundred_actual_native_send_and_gc_cycles_bound_active_resources_without_reusing_logical_ids() {
 let f=Fixture::with_mode(true,Some("cycles")).await;let directory=bound(&f).await;
 let legacy:Manifest=serde_json::from_slice(&std::fs::read(f.stage().join("manifest.json")).unwrap()).unwrap();
 let old_bytes=std::fs::read(f.stage().join("bytes")).unwrap();let mut last=0i64;
 for n in 0..300u32 {
  let stage=format!("{n:032x}");let binding=f.core.accounts().storage_binding_for("owner").await.unwrap();
  let manifest=f.core.stage_publisher().copy(binding,crate::managed_stage::CopyDescription {
   stage_id:stage.clone(),scope:legacy.scope.clone(),created:1,name:"cycle.bin".into(),size:15,limit:1024,mp4_video:false,
  },memory_copy(b"synthetic bytes"),|_|Ok(())).await.unwrap();
  let binding=f.core.accounts().storage_binding_for("owner").await.unwrap();
  let claim=VerifiedStageBinding::verify_ready(&binding,&stage,1024,|_|Ok(())).unwrap()
   .claim(Intent {caption:" literal cycle caption ".into(),as_file:true,spoiler:false, silent: false, schedule_at: None, recording_reply: None }).unwrap();drop(binding);
  let path=f.core.host().config().upload_dir("owner").join(&stage).join("bytes");let inode=std::fs::metadata(&path).unwrap();
  let item=f.outbox.enqueue_managed_file_checked(claim).await.unwrap();assert!(item.id>last);last=item.id;
  wait_native_state(&f,item.id,OutboxState::Sent).await;cleaned(&f,&stage).await;
  assert!(!path.parent().unwrap().exists());assert_eq!(handles(&path,inode.dev(),inode.ino()),0);
  assert_eq!(f.outbox.get_by_client_id(&manifest.client_id).unwrap().unwrap().id,item.id);
  for table in ["managed_source","managed_dispatch","managed_producer","managed_source_retirement","managed_source_retained","outbox","media_file"] {assert_eq!(f.count(table),0,"{table} at {n}");}
  assert_eq!(f.count("managed_stage_publication"),1);assert_eq!(f.count("managed_sent_receipt"),i64::from(n)+1);
  assert_eq!(f.core.managed_sources().catalog().view().inode_count(),2);assert_eq!(f.core.managed_sources().census(),(0,0,0));
 }
 let wire=std::fs::read_to_string(f.temp.path().join("wire.events")).unwrap();assert_eq!(wire.lines().count(),300);
 assert!(wire.lines().all(|line|serde_json::from_str::<serde_json::Value>(line).unwrap()["closed"]==true));
 assert_eq!(std::fs::read(f.stage().join("bytes")).unwrap(),old_bytes);assert_eq!(f.count("message"),300);
 f.close().await;drop(directory);
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_source_physical_failures_keep_original_negative_lineage_and_all_real_payload_handles_close() {
 for phase in ["intent","before_manifest_write","marked_commit","bytes_commit","before_stage_unlink","closed","stage_commit","before_settle"] {
  let f=Fixture::with_mode(true,Some("cycles")).await;let directory=bound(&f).await;
  let byte=std::fs::metadata(f.stage().join("bytes")).unwrap();
  f.core.stage_publisher().source_checkpoint_for_test(Arc::new(move|at|if at==phase {Err(Error::Storage)} else {Ok(())}));
  let item=f.outbox.enqueue_managed_file_checked(f.claim().await).await.unwrap();f.outbox.start().unwrap();wait_native_state(&f,item.id,OutboxState::Sent).await;
  tokio::time::timeout(Duration::from_secs(10),async {while !f.core.storage_failed() {tokio::task::yield_now().await;}}).await.unwrap();
  // The failure signal follows the actual negative handoff, after physical
  // owners have dropped, independently of the async scheduler's waiter.
  assert_eq!(handles(&f.stage().join("bytes"),byte.dev(),byte.ino()),0,"{phase}");
  assert_eq!(f.count("managed_source"),1);assert_eq!(f.count("managed_source_retained"),1);assert_eq!(f.count("managed_source_retirement"),0);
  assert_eq!(f.count("managed_sent_receipt"),1);assert_eq!(f.count("managed_stage_publication"),1);
  assert_eq!(f.outbox.get_by_client_id(&f.client).unwrap().unwrap().state,OutboxState::Sent);
  assert!(matches!(f.outbox.retry(item.id),Err(OutboxError::ManagedUnavailable)|Err(OutboxError::NotFound(_))));
  f.close().await;drop(directory);
 }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn parallel_native_batch_waits_for_actual_reader_quiescence_and_reclaims_each_original_once() {
 let f=Fixture::with_mode(true,Some("cycles")).await;let directory=bound(&f).await;
 let legacy:Manifest=serde_json::from_slice(&std::fs::read(f.stage().join("manifest.json")).unwrap()).unwrap();
 let mut stages=Vec::new();
 for n in 1..=4u32 {
  let stage=format!("{n:032x}");let binding=f.core.accounts().storage_binding_for("owner").await.unwrap();
  f.core.stage_publisher().copy(binding,crate::managed_stage::CopyDescription {stage_id:stage.clone(),scope:legacy.scope.clone(),
   created:1,name:"batch.bin".into(),size:15,limit:1024,mp4_video:false},memory_copy(b"synthetic bytes"),|_|Ok(())).await.unwrap();stages.push(stage);
 }
 let readers=f.core.stage_mutations().read_scope().unwrap();let held=std::fs::File::open(f.stage().join("bytes")).unwrap();
 let mut items=Vec::new();
 for stage in &stages {
  let binding=f.core.accounts().storage_binding_for("owner").await.unwrap();
  let claim=VerifiedStageBinding::verify_ready(&binding,stage,1024,|_|Ok(())).unwrap()
   .claim(Intent {caption:"batch".into(),as_file:true,spoiler:false, silent: false, schedule_at: None, recording_reply: None }).unwrap();
  items.push(f.outbox.enqueue_managed_file_checked(claim).await.unwrap());
 }
 for item in &items {wait_native_state(&f,item.id,OutboxState::Sent).await;}
 assert_eq!(f.count("managed_source"),4);assert_eq!(f.count("managed_sent_receipt"),4);
 for stage in &stages {assert!(f.core.host().config().upload_dir("owner").join(stage).join("bytes").exists());}
 drop(held);drop(readers);
 for stage in &stages {cleaned(&f,stage).await;}
 assert_eq!(f.count("managed_source"),0);assert_eq!(f.count("managed_sent_receipt"),4);assert_eq!(f.count("message"),4);
 assert_eq!(f.count("managed_stage_publication"),1);assert_eq!(f.core.managed_sources().catalog().view().inode_count(),2);
 assert_eq!(std::fs::read_to_string(f.temp.path().join("wire.events")).unwrap().lines().count(),4);
 f.close().await;drop(directory);
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn another_actual_consumer_slot_vetoes_cleanup_until_it_is_really_removed() {
 let f=Fixture::with_mode(true,Some("cycles")).await;let directory=bound(&f).await;
 let readers=f.core.stage_mutations().read_scope().unwrap();let held=std::fs::File::open(f.stage().join("bytes")).unwrap();
 let item=f.outbox.enqueue_managed_file_checked(f.claim().await).await.unwrap();wait_native_state(&f,item.id,OutboxState::Sent).await;
 let db=f.core.open_db().unwrap();
 let row=f.outbox.get(item.id).unwrap().echo_message_id.unwrap();
 let message=ch_db::get_message_by_id(db.conn(),row).unwrap().unwrap();
 assert_eq!(message.media.as_ref().and_then(|media|media.path.as_deref()),f.stage().join("bytes").to_str());
 let version=ch_db::insert_message_version(db.conn(),&message,ch_db::now_millis()).unwrap();
 let (send,seen)=oneshot::channel();let send=Mutex::new(Some(send));
 let hashing=Arc::new(std::sync::atomic::AtomicUsize::new(0));let actual_hashing=hashing.clone();
 f.core.stage_publisher().source_checkpoint_for_test(Arc::new(move|phase| {
  if phase=="verify" {actual_hashing.fetch_add(1,std::sync::atomic::Ordering::Release);}
  if phase=="alias_probe" && let Some(send)=send.lock().unwrap().take() {let _=send.send(());}Ok(())
 }));
 drop(held);drop(readers);tokio::time::timeout(Duration::from_secs(10),seen).await.unwrap().unwrap();
 // Wait until the actual attempted selection has been returned as the same
 // live observation; this is a veto, never a fabricated close outcome.
 native_observation_tests::observed(&f).await;
 assert_eq!(f.count("managed_source"),1);assert_eq!(f.count("managed_source_retirement"),0);
 assert_eq!(std::fs::read(f.stage().join("bytes")).unwrap(),b"synthetic bytes");
 let scans=hashing.load(std::sync::atomic::Ordering::Acquire);assert!(scans>0);
 let revision:i64=db.conn().query_row("SELECT revision FROM managed_ref_clock WHERE singleton=1",[],|r|r.get(0)).unwrap();
 tokio::time::sleep(Duration::from_millis(600)).await;
 assert_eq!(db.conn().query_row("SELECT revision FROM managed_ref_clock WHERE singleton=1",[],|r|r.get::<_,i64>(0)).unwrap(),revision,"this interval must actually have unchanged reference metadata");
 assert_eq!(hashing.load(std::sync::atomic::Ordering::Acquire),scans,"unchanged veto metadata must not rehash the file on scheduler ticks");
 db.conn().execute("DELETE FROM message_version WHERE id=?1",[version]).unwrap();drop(db);cleaned(&f,STAGE).await;
 assert_eq!(f.count("managed_sent_receipt"),1);f.close().await;drop(directory);
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn lost_cleanup_waiter_and_cancelled_shutdown_keep_real_kernel_and_fds_until_actual_work_finishes() {
 let f=Fixture::with_mode(true,Some("cycles")).await;let directory=bound(&f).await;
 let readers=f.core.stage_mutations().read_scope().unwrap();let held=std::fs::File::open(f.stage().join("bytes")).unwrap();
 let item=f.outbox.enqueue_managed_file_checked(f.claim().await).await.unwrap();wait_native_state(&f,item.id,OutboxState::Sent).await;
 let original=tokio::time::timeout(Duration::from_secs(10),async {
  loop {if let Ok(Some(original))=f.core.managed_sources().owner_barriers().take_retirement(0,None) {break original;}tokio::task::yield_now().await;}
 }).await.unwrap();
 drop(held);drop(readers);
 let (release,hook,reached)=pause("before_bytes_unlink");
 f.core.stage_publisher().source_checkpoint_for_test(Arc::new(move|phase|{hook(phase);Ok(())}));
 let publisher=f.core.stage_publisher().clone();let bus=f.core.bus().clone();
 let caller=tokio::spawn(async move {publisher.retire_source(original,bus).await;});
 tokio::time::timeout(Duration::from_secs(10),reached).await.unwrap().unwrap();
 caller.abort();assert!(caller.await.unwrap_err().is_cancelled());drop(directory);
 assert!(DataDirectoryLock::acquire(f.temp.path()).is_err());
 let mut shutdown=Box::pin(f.core.shutdown());assert!(tokio::time::timeout(Duration::from_millis(40),&mut shutdown).await.is_err());drop(shutdown);
 assert!(DataDirectoryLock::acquire(f.temp.path()).is_err());assert!(f.stage().join("bytes").exists());
 release.release();
 tokio::time::timeout(Duration::from_secs(10),f.core.shutdown()).await.unwrap();
 assert_eq!(f.count("managed_source_retained"),1);assert_eq!(f.count("managed_source"),1);assert_eq!(f.count("managed_sent_receipt"),1);
 assert!(f.stage().join("bytes").exists(),"a stop during the actual paused edge is rechecked before unlink");
 let next=DataDirectoryLock::acquire(f.temp.path()).unwrap();drop(next);f.close().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_source_full_commit_failures_never_release_charges_or_replay_and_payload_fds_drain() {
 for phase in ["intent","marked","bytes_absent","stage_absent","compact"] {
  let f=Fixture::with_mode(true,Some("cycles")).await;let directory=bound(&f).await;
  let byte=std::fs::metadata(f.stage().join("bytes")).unwrap();let db=f.core.open_db().unwrap();
  db.conn().execute_batch("CREATE TABLE source_deferred_fault(owner TEXT REFERENCES account(account_id) DEFERRABLE INITIALLY DEFERRED)").unwrap();
  let trigger=match phase {
   "intent"=>"CREATE TRIGGER fail_source_full AFTER INSERT ON managed_source_retirement BEGIN INSERT INTO source_deferred_fault VALUES('missing-owner');END;".to_owned(),
   "compact"=>"CREATE TRIGGER fail_source_full AFTER DELETE ON managed_source BEGIN INSERT INTO source_deferred_fault VALUES('missing-owner');END;".to_owned(),
   other=>format!("CREATE TRIGGER fail_source_full AFTER UPDATE OF phase ON managed_source_retirement WHEN NEW.phase='{other}' BEGIN INSERT INTO source_deferred_fault VALUES('missing-owner');END;"),
  };
  db.conn().execute_batch(&trigger).unwrap();drop(db);
  let item=f.outbox.enqueue_managed_file_checked(f.claim().await).await.unwrap();wait_native_state(&f,item.id,OutboxState::Sent).await;
  tokio::time::timeout(Duration::from_secs(10),async {while !f.core.storage_failed() {tokio::task::yield_now().await;}}).await.unwrap();
  // A failure flag is not FD closure. Await the actual owned jobs and their
  // original bindings/kernel before checking physical handles separately.
  tokio::time::timeout(Duration::from_secs(10),f.core.shutdown()).await.unwrap();
  assert_eq!(handles(&f.stage().join("bytes"),byte.dev(),byte.ino()),0,"{phase}");
  assert_eq!(f.count("managed_source"),1,"{phase}");assert_eq!(f.count("managed_sent_receipt"),1);assert_eq!(f.count("managed_stage_publication"),1);
  if phase=="intent" {assert_eq!(f.count("managed_source_retained"),0);assert!(f.stage().join("bytes").exists());}
  else {assert_eq!(f.count("managed_source_retained"),1,"{phase}");}
  assert_eq!(std::fs::read_to_string(f.temp.path().join("wire.events")).unwrap().lines().count(),1);
  assert_eq!(f.outbox.get_by_client_id(&f.client).unwrap().unwrap().state,OutboxState::Sent);
  f.close().await;drop(directory);
 }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn old_sent_history_never_opens_a_same_name_replacement_or_restores_cleanup_after_restart() {
 let f=Fixture::with_mode(true,Some("cycles")).await;let directory=bound(&f).await;
 let claim=f.claim().await;let owner=claim.owner_binding().owner().clone();let request=claim.canonical_request().unwrap();
 let item=f.outbox.enqueue_managed_file_checked(claim).await.unwrap();wait_native_state(&f,item.id,OutboxState::Sent).await;cleaned(&f,STAGE).await;
 std::fs::create_dir(f.stage()).unwrap();std::fs::write(f.stage().join("bytes"),b"same-name replacement must remain").unwrap();
 std::fs::write(f.stage().join("manifest.json"),b"replacement metadata is deliberately invalid").unwrap();
 let wire=std::fs::read(f.temp.path().join("wire.events")).unwrap();
 assert_eq!(f.outbox.get_matching_admission(&owner,&f.client,&request).unwrap().unwrap().id,item.id);
 assert_eq!(f.outbox.enqueue_with_id(&owner,&f.client,request,None).unwrap().state,OutboxState::Sent);
 assert_eq!(f.count("managed_source"),0);assert_eq!(f.count("managed_stage_publication"),0);
 assert_eq!(std::fs::read(f.stage().join("bytes")).unwrap(),b"same-name replacement must remain");
 f.outbox.shutdown().await;f.core.shutdown().await;drop(directory);
 let next=Arc::new(DataDirectoryLock::acquire(f.temp.path()).unwrap());
 let mut c=CoreConfig::new(f.temp.path(),f.secrets.clone());c.host=f.core.host().config().clone();c.autostart=false;c.directory_lock=Some(next);
 let cold=Core::open(c).await.unwrap();let outbox=Outbox::for_core(&cold,OutboxPolicy::default());
 assert_eq!(outbox.get_by_client_id(&f.client).unwrap().unwrap().state,OutboxState::Sent);
 assert_eq!(cold.managed_sources().owner_barriers().native_observations_for_test(),0);
 assert_eq!(std::fs::read(f.stage().join("bytes")).unwrap(),b"same-name replacement must remain");
 assert_eq!(std::fs::read(f.stage().join("manifest.json")).unwrap(),b"replacement metadata is deliberately invalid");
 assert_eq!(std::fs::read(f.temp.path().join("wire.events")).unwrap(),wire);
 outbox.shutdown().await;cold.shutdown().await;drop(cold);f.close().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn published_source_waits_for_actual_admission_claim_drop_before_existing_worker_selects_it() {
 use std::sync::atomic::{AtomicUsize,Ordering};
 use tokio::sync::Notify;
 let f=Fixture::with_mode(true,Some("cycles")).await;let directory=bound(&f).await;
 let legacy:Manifest=serde_json::from_slice(&std::fs::read(f.stage().join("manifest.json")).unwrap()).unwrap();
 let stage="22222222222222222222222222222222";
 let binding=f.core.accounts().storage_binding_for("owner").await.unwrap();
 f.core.stage_publisher().copy(binding,crate::managed_stage::CopyDescription {stage_id:stage.into(),scope:legacy.scope,
  created:1,name:"second.bin".into(),size:15,limit:1024,mp4_video:false},memory_copy(b"synthetic bytes"),|_|Ok(())).await.unwrap();
 // This genuine reader vetoes GC without pretending any source descriptor shut.
 let readers=f.core.stage_mutations().read_scope().unwrap();let held=std::fs::File::open(f.stage().join("bytes")).unwrap();
 let first=f.outbox.enqueue_managed_file_checked(f.claim().await).await.unwrap();wait_native_state(&f,first.id,OutboxState::Sent).await;
 tokio::time::timeout(Duration::from_secs(5),async {
  loop {
   let active={let inflight=f.outbox.inner.inflight.lock().unwrap();inflight.contains_key(&first.client_id)};
   if !active {break;}tokio::task::yield_now().await;
  }
 }).await.unwrap();
 let binding=f.core.accounts().storage_binding_for("owner").await.unwrap();
 let claim=VerifiedStageBinding::verify_ready(&binding,stage,1024,|_|Ok(())).unwrap()
  .claim(Intent {caption:"second exact native send".into(),as_file:true,spoiler:false, silent: false, schedule_at: None, recording_reply: None }).unwrap();drop(binding);
 let client=claim.manifest().client_id.clone();
 let (release,paused,entered)=pause("committed");
 let idle=Arc::new(AtomicUsize::new(0));let idle_work=idle.clone();let wake=Arc::new(Notify::new());let wake_work=wake.clone();
 *f.outbox.inner.managed_checkpoint.lock().unwrap()=Some(Arc::new(move|phase| {
  if phase=="worker-idle" {idle_work.fetch_add(1,Ordering::Release);wake_work.notify_one();}
  paused(phase);
 }));
 let outbox=f.outbox.clone();let caller=tokio::spawn(async move{outbox.enqueue_managed_file_checked(claim).await});
 tokio::time::timeout(Duration::from_secs(5),entered).await.unwrap().unwrap();
 // FULL admission and registry publication exist, but the SAME real claim is
 // still paused before consume. A fresh actual verifier must contend on flock.
 let expected={let db=f.core.open_db().unwrap();let raw:String=db.conn().query_row(
  "SELECT fingerprint_json FROM managed_source WHERE client_id=?1",[&client],|row|row.get(0)).unwrap();
  crate::managed_stage::StageIdentity::from_persisted_json(&raw).unwrap()};
 let binding=f.core.accounts().storage_binding_for("owner").await.unwrap();
 assert!(matches!(VerifiedStageBinding::check_retained(&binding,&expected,|_|Ok(())),Err(Error::Busy)));
 assert!(matches!(VerifiedStageBinding::verify_ready(&binding,stage,1024,|_|Ok(())),Err(Error::Busy)));drop(binding);
 let second=f.outbox.get_by_client_id(&client).unwrap().unwrap();assert_eq!(f.core.managed_sources().census().0,1);
 // Force TWO real scheduler passes. Even if the first idle callback belonged to
 // a pass begun before publication, every pass following it sees the new row.
 for _ in 0..2 {
  let target=idle.load(Ordering::Acquire)+1;f.outbox.start_account("owner").unwrap();
  tokio::time::timeout(Duration::from_secs(5),async {
   loop {let notified=wake.notified();if idle.load(Ordering::Acquire)>=target {break;}notified.await;}
  }).await.unwrap();
 }
 // This is a test-only observation of actual selection metadata, not a reader
 // closure certificate. It catches premature take_dispatch synchronously,
 // without racing the later local-failure transaction or native task polling.
 let (dispatched,checks)=f.core.managed_sources().owner_barriers().dispatch_state_for_test(&client).unwrap();
 assert!(!dispatched);assert!(checks>0,"the actual worker must inspect this published source");
 let parked=f.outbox.get(second.id).unwrap();assert_eq!(parked.state,OutboxState::Queued);assert_eq!(parked.attempts,0);assert!(parked.last_error.is_none());
 assert_eq!(f.count("managed_dispatch"),1);assert_eq!(std::fs::read_to_string(f.temp.path().join("wire.events")).unwrap().lines().count(),1);
 release.release();let admitted=tokio::time::timeout(Duration::from_secs(5),caller).await.unwrap().unwrap().unwrap();
 *f.outbox.inner.managed_checkpoint.lock().unwrap()=None;
 assert_eq!(admitted.id,second.id);wait_native_state(&f,second.id,OutboxState::Sent).await;
 assert_eq!(f.count("managed_dispatch"),2);assert_eq!(f.count("managed_source"),2);assert_eq!(f.count("managed_sent_receipt"),2);
 assert_eq!(std::fs::read_to_string(f.temp.path().join("wire.events")).unwrap().lines().count(),2);
 drop(held);drop(readers);cleaned(&f,STAGE).await;cleaned(&f,stage).await;
 assert_eq!(f.count("managed_source"),0);assert_eq!(f.count("managed_dispatch"),0);assert_eq!(f.count("managed_sent_receipt"),2);assert_eq!(f.count("message"),2);
 f.close().await;drop(directory);
}
