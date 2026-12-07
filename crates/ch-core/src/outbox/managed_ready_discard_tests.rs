//! Actual protected files, kernel owner and consuming physical outcomes only.
use super::*;
use crate::{managed_stage::{ReadyDiscard,Error},runtime::DataDirectoryLock};
use std::{os::unix::fs::MetadataExt,sync::atomic::{AtomicBool,Ordering}};

async fn bound(f:&Fixture)->(Arc<DataDirectoryLock>,crate::runtime::AccountStorageBinding,Manifest) {
    f.core.drain_initial_references_for_test().await;
    let directory=Arc::new(DataDirectoryLock::acquire(f.temp.path()).unwrap());
    f.core.bind_data_directory_lock(&directory).unwrap();
    let binding=f.core.accounts().storage_binding_for("owner").await.unwrap();
    let manifest=VerifiedStageBinding::verify_ready(&binding,STAGE,1024,|_|Ok(())).unwrap().manifest().clone();
    (directory,binding,manifest)
}
fn handles(path:&std::path::Path,dev:u64,ino:u64)->usize {
    // A closed inode can immediately be reused by a different parallel fixture.
    // Count actual original-name descriptions, including its unlinked form.
    let deleted=std::path::PathBuf::from(format!("{} (deleted)",path.display()));
    std::fs::read_dir("/proc/self/fd").unwrap().filter_map(|entry| {
        let fd=entry.ok()?.path();let name=std::fs::read_link(&fd).ok()?;
        if name!=path && name!=deleted {return None;}
        std::fs::metadata(fd).ok()
    }).filter(|m|m.dev()==dev&&m.ino()==ino).count()
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn three_hundred_real_disposals_reclaim_exact_origins_and_births_but_preserve_unknown_history() {
    let f=Fixture::new(false).await;let (directory,binding,legacy)=bound(&f).await;
    let legacy_json=std::fs::read(f.stage().join("manifest.json")).unwrap();
    let legacy_inode=std::fs::metadata(f.stage().join("bytes")).unwrap();
    let publisher=f.core.stage_publisher();
    for n in 0..300u32 {
        let stage=format!("{n:032x}");
        let next=f.core.accounts().storage_binding_for("owner").await.unwrap();
        let manifest=publisher.copy(next,crate::managed_stage::CopyDescription {
            stage_id:stage.clone(),scope:legacy.scope.clone(),created:1,name:"cycle.bin".into(),size:15,limit:1024,mp4_video:false,
        },memory_copy(b"synthetic bytes"),|_|Ok(())).await.unwrap();
        let path=f.core.host().config().upload_dir("owner").join(&stage).join("bytes");
        let inode=std::fs::metadata(&path).unwrap();
        let result=publisher.discard_ready(&binding,manifest.clone()).await.unwrap();
        let ReadyDiscard::Fresh(closed)=result else {panic!("fresh actual disposal at {n}");};
        closed.validate_original(&binding,&manifest,&path).unwrap();
        assert!(!path.parent().unwrap().exists());assert_eq!(handles(&path,inode.dev(),inode.ino()),0);
        assert_eq!(f.count("managed_stage_publication"),1);assert_eq!(f.count("managed_ready_retirement"),0);
        assert_eq!(f.core.managed_sources().catalog().view().inode_count(),2);
        assert_eq!(f.core.managed_sources().catalog().legacy_candidates().len(),1);
        if n%64==0 {assert!(matches!(publisher.discard_ready(&binding,manifest).await.unwrap(),ReadyDiscard::Historical));}
    }
    assert_eq!(f.count("managed_ready_receipt"),300);assert_eq!(f.count("managed_ready_retained"),0);
    assert_eq!(std::fs::read(f.stage().join("manifest.json")).unwrap(),legacy_json);
    assert_eq!(std::fs::read(f.stage().join("bytes")).unwrap(),b"synthetic bytes");
    assert!(f.core.managed_sources().catalog().lookup_inode(legacy_inode.dev(),legacy_inode.ino()).matched()
        ==crate::managed_stage::catalog::InodeMatch::KnownPrivate);
    f.assert_no_admission();f.assert_no_wire();drop(binding);f.close().await;drop(directory);
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn historical_receipt_does_not_open_or_remove_a_same_name_replacement() {
    let f=Fixture::new(false).await;let (directory,binding,manifest)=bound(&f).await;
    assert!(matches!(f.core.stage_publisher().discard_ready(&binding,manifest.clone()).await.unwrap(),ReadyDiscard::Fresh(_)));
    std::fs::create_dir(f.stage()).unwrap();std::fs::write(f.stage().join("bytes"),b"replacement must remain").unwrap();
    std::fs::write(f.stage().join("manifest.json"),b"invalid replacement metadata").unwrap();
    assert!(matches!(f.core.stage_publisher().discard_ready(&binding,manifest).await.unwrap(),ReadyDiscard::Historical));
    assert_eq!(std::fs::read(f.stage().join("bytes")).unwrap(),b"replacement must remain");
    assert_eq!(f.count("managed_ready_receipt"),1);assert_eq!(f.count("managed_stage_publication"),0);
    f.assert_no_wire();drop(binding);f.close().await;drop(directory);
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn every_physical_edge_failure_retains_negative_identity_and_no_quota_or_source_grant() {
    for phase in ["intent","before_mark","before_manifest_truncate","before_manifest_write","before_manifest_sync",
        "before_marked_directory_sync","marked","marked_commit","before_bytes_unlink","before_bytes_directory_sync","bytes_absent",
        "bytes_commit","before_metadata_unlink","before_metadata_directory_sync","before_stage_unlink","before_parent_sync",
        "removed","before_close","closed","stage_commit"] {
        let f=Fixture::new(false).await;let (directory,binding,manifest)=bound(&f).await;
        let inode=std::fs::metadata(f.stage().join("bytes")).unwrap();let metadata=std::fs::metadata(f.stage().join("manifest.json")).unwrap();
        let publisher=f.core.stage_publisher();
        publisher.retirement_checkpoint_for_test(Arc::new(move|point|if point==phase {Err(Error::Storage)} else {Ok(())}));
        assert!(matches!(publisher.discard_ready(&binding,manifest.clone()).await.unwrap(),ReadyDiscard::Retained),"{phase}");
        assert_eq!(handles(&f.stage().join("bytes"),inode.dev(),inode.ino()),0,"{phase}");assert_eq!(handles(&f.stage().join("manifest.json"),metadata.dev(),metadata.ino()),0,"{phase}");
        assert_eq!(f.count("managed_ready_retained"),1,"{phase}");assert_eq!(f.count("managed_ready_retirement"),0);
        assert_eq!(f.count("managed_ready_receipt"),0);assert_eq!(f.count("managed_stage_publication"),1);
        assert_eq!(f.core.managed_sources().census().2,1);assert!(!f.core.storage_failed());
        // Known negative handoff permits unrelated metadata, never a Source retry.
        let called=Arc::new(AtomicBool::new(false));let actual=called.clone();
        f.core.ingest().with_metadata(move||actual.store(true,Ordering::Release)).await.unwrap();
        assert!(called.load(Ordering::Acquire));
        assert!(matches!(publisher.discard_ready(&binding,manifest).await.unwrap(),ReadyDiscard::Retained));
        f.assert_no_admission();f.assert_no_wire();drop(binding);f.close().await;drop(directory);
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn actual_live_reader_and_reference_veto_precede_intent_or_metadata_change() {
    let f=Fixture::new(false).await;let (directory,binding,manifest)=bound(&f).await;
    let original=std::fs::read(f.stage().join("manifest.json")).unwrap();
    let reader=VerifiedStageBinding::verify_ready(&binding,STAGE,1024,|_|Ok(())).unwrap();
    assert!(matches!(f.core.stage_publisher().discard_ready(&binding,manifest.clone()).await,Err(Error::Busy)));
    drop(reader);
    let db=f.core.open_db().unwrap();let conversation=ch_db::get_conversation(db.conn(),"owner","chat").unwrap().unwrap().id;
    let row=ch_db::insert_message(db.conn(),&ch_db::MessageRow {conversation_id:conversation,message_id:"literal".into(),
        direction:"in".into(),sent_at:1,..Default::default()}).unwrap();
    db.conn().execute("UPDATE message SET media_json=?1 WHERE id=?2",rusqlite::params![
        serde_json::json!({"kind":"document","path":f.stage().join("bytes")}).to_string(),row]).unwrap();
    assert!(matches!(f.core.stage_publisher().discard_ready(&binding,manifest).await,Err(Error::Busy)));
    assert_eq!(std::fs::read(f.stage().join("manifest.json")).unwrap(),original);
    assert_eq!(f.count("managed_ready_retirement"),0);assert_eq!(f.count("managed_ready_receipt"),0);
    drop(binding);f.close().await;drop(directory);
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn lost_discard_waiter_and_interrupted_shutdown_do_not_release_actual_descriptors_or_kernel_early() {
    let f=Fixture::new(false).await;let (directory,binding,manifest)=bound(&f).await;
    let inode=std::fs::metadata(f.stage().join("bytes")).unwrap();let catalog=f.core.managed_sources().catalog();
    let (release,hold,reached)=pause("bytes_absent");
    f.core.stage_publisher().retirement_checkpoint_for_test(Arc::new(move|point| {hold(point);Ok(())}));
    let core=f.core.clone();let request=tokio::spawn(async move {core.stage_publisher().discard_ready(&binding,manifest).await});
    tokio::time::timeout(Duration::from_secs(5),reached).await.unwrap().unwrap();
    assert_eq!(handles(&f.stage().join("bytes"),inode.dev(),inode.ino()),1);assert!(catalog.exclude_readers_for_test().is_err());
    request.abort();assert!(matches!(request.await,Err(error) if error.is_cancelled()));drop(directory);
    assert!(DataDirectoryLock::acquire(f.temp.path()).is_err());assert_eq!(handles(&f.stage().join("bytes"),inode.dev(),inode.ino()),1);
    let core=f.core.clone();let first=tokio::spawn(async move {core.shutdown().await;});
    tokio::time::timeout(Duration::from_secs(5),async {
        while !matches!(f.core.stage_mutations().read_scope(),Err(Error::Cancelled)) {tokio::task::yield_now().await;}
    }).await.unwrap();
    first.abort();assert!(first.await.unwrap_err().is_cancelled());
    let mut second=Box::pin(f.core.shutdown());
    assert!(tokio::time::timeout(Duration::from_millis(20),&mut second).await.is_err());
    assert_eq!(handles(&f.stage().join("bytes"),inode.dev(),inode.ino()),1);assert!(DataDirectoryLock::acquire(f.temp.path()).is_err());
    release.release();tokio::time::timeout(Duration::from_secs(5),second).await.unwrap();
    assert_eq!(handles(&f.stage().join("bytes"),inode.dev(),inode.ino()),0);assert_eq!(f.count("managed_ready_receipt"),0);
    assert_eq!(f.count("managed_ready_retained"),1);assert_eq!(f.count("managed_ready_retirement"),0);
    f.assert_no_admission();f.assert_no_wire();drop(catalog);f.close().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn late_stage_replacement_after_intent_is_retained_without_touching_replacement_bytes() {
    let f=Fixture::new(false).await;let (directory,binding,manifest)=bound(&f).await;
    let stage=f.stage();let moved=stage.with_file_name("original-stage-held");
    let moved_check=moved.clone();let stage_check=stage.clone();
    f.core.stage_publisher().retirement_checkpoint_for_test(Arc::new(move|point| {
        if point=="before_bytes_unlink" {
            std::fs::rename(&stage,&moved).unwrap();std::fs::create_dir(&stage).unwrap();
            std::fs::write(stage.join("bytes"),b"foreign replacement").unwrap();
        }
        Ok(())
    }));
    assert!(matches!(f.core.stage_publisher().discard_ready(&binding,manifest).await.unwrap(),ReadyDiscard::Retained));
    assert_eq!(std::fs::read(stage_check.join("bytes")).unwrap(),b"foreign replacement");
    assert_eq!(std::fs::read(moved_check.join("bytes")).unwrap(),b"synthetic bytes");
    assert_eq!(f.count("managed_ready_retained"),1);assert_eq!(f.count("managed_ready_receipt"),0);
    f.assert_no_admission();f.assert_no_wire();drop(binding);f.close().await;drop(directory);
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn failed_full_progress_commit_stops_filesystem_and_publishes_storage_failure() {
    let f=Fixture::new(false).await;let (directory,binding,manifest)=bound(&f).await;
    f.core.open_db().unwrap().conn().execute_batch("CREATE TABLE discard_deferred_fault(
        owner TEXT REFERENCES account(account_id) DEFERRABLE INITIALLY DEFERRED);
        CREATE TRIGGER fail_marked_commit AFTER UPDATE OF phase ON managed_ready_retirement WHEN NEW.phase='marked'
        BEGIN INSERT INTO discard_deferred_fault VALUES('missing-owner'); END;").unwrap();
    let _result=f.core.stage_publisher().discard_ready(&binding,manifest).await;
    assert!(f.core.storage_failed());
    assert_eq!(std::fs::read(f.stage().join("bytes")).unwrap(),b"synthetic bytes");
    let m:Manifest=serde_json::from_slice(&std::fs::read(f.stage().join("manifest.json")).unwrap()).unwrap();
    assert!(m.phase==Phase::Discarded);assert_eq!(f.count("managed_ready_receipt"),0);
    f.assert_no_admission();f.assert_no_wire();drop(binding);f.close().await;drop(directory);
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn disposal_checks_all_reference_pages_including_a_late_live_alias() {
    use std::os::unix::fs::symlink;
    let f=Fixture::new(false).await;let (directory,binding,manifest)=bound(&f).await;
    let outside=f.temp.path().join("outside");std::fs::write(&outside,b"ordinary").unwrap();
    let alias=f.temp.path().join("alias");std::fs::write(&alias,b"initial outside").unwrap();
    let db=f.core.open_db().unwrap();let conversation=ch_db::get_conversation(db.conn(),"owner","chat").unwrap().unwrap().id;
    for n in 0..300 {
        let row=ch_db::insert_message(db.conn(),&ch_db::MessageRow {conversation_id:conversation,message_id:format!("page-{n}"),
            direction:"in".into(),sent_at:1,..Default::default()}).unwrap();
        db.conn().execute("UPDATE message SET media_json=?1 WHERE id=?2",rusqlite::params![
            serde_json::json!({"kind":"document","path":outside}).to_string(),row]).unwrap();
    }
    let last:i64=db.conn().query_row("SELECT id FROM message ORDER BY CAST(id AS TEXT) DESC LIMIT 1",[],|r|r.get(0)).unwrap();
    db.conn().execute("UPDATE message SET ext_json=?1 WHERE id=?2",rusqlite::params![
        serde_json::json!({"nested":{"attachment_path":alias}}).to_string(),last]).unwrap();
    // Actual normal indexed extraction, never a caller-vouched coverage flag.
    loop {let step=ch_db::backfill_managed_references(db.conn()).unwrap();if step.coverage.complete&&!step.coverage.dirty {break;}}
    let original=std::fs::read(f.stage().join("manifest.json")).unwrap();
    std::fs::remove_file(&alias).unwrap();symlink(f.stage().join("bytes"),&alias).unwrap();
    let _warm=std::fs::metadata(&alias).unwrap();
    assert!(matches!(f.core.stage_publisher().discard_ready(&binding,manifest.clone()).await,Err(Error::Busy)));
    assert_eq!(std::fs::read(f.stage().join("manifest.json")).unwrap(),original);assert_eq!(f.count("managed_ready_retirement"),0);
    // An extension path is deliberately blocked by the frozen index contract,
    // even while it currently points outside. Repointing cannot cure that deny.
    std::fs::remove_file(&alias).unwrap();std::fs::write(&alias,b"outside again").unwrap();
    assert!(matches!(f.core.stage_publisher().discard_ready(&binding,manifest.clone()).await,Err(Error::Busy)));
    // A real writer replaces the unsupported extension with the known Media.path
    // slot. Bounded extraction must independently establish healthy coverage.
    db.conn().execute("UPDATE message SET ext_json=NULL,media_json=?1 WHERE id=?2",rusqlite::params![
        serde_json::json!({"kind":"document","path":alias}).to_string(),last]).unwrap();
    let repaired=ch_db::backfill_managed_references(db.conn()).unwrap().coverage;
    assert!(repaired.complete&&!repaired.dirty&&!repaired.blocked);
    std::fs::remove_file(&alias).unwrap();symlink(f.stage().join("bytes"),&alias).unwrap();
    let _warm=std::fs::metadata(&alias).unwrap();
    assert!(matches!(f.core.stage_publisher().discard_ready(&binding,manifest.clone()).await,Err(Error::Busy)));
    // The final PK alias is beyond256 valid references. Only changing its actual
    // CURRENT target outside allows Fresh; there is no global-history cutoff.
    std::fs::remove_file(&alias).unwrap();std::fs::write(&alias,b"outside again").unwrap();
    let warm=std::fs::File::open(&alias).unwrap();assert!(warm.metadata().unwrap().is_file());drop(warm);
    let phases=Arc::new(Mutex::new(Vec::new()));let trace=phases.clone();
    f.core.stage_publisher().retirement_checkpoint_for_test(Arc::new(move|point| {trace.lock().unwrap().push(point.to_owned());Ok(())}));
    let result=f.core.stage_publisher().discard_ready(&binding,manifest).await;
    assert!(matches!(result,Ok(ReadyDiscard::Fresh(_))),"positive alias disposal failed; phases={:?}; coverage={:?}; error={:?}",
        phases.lock().unwrap(),ch_db::managed_reference_coverage(db.conn()),result.err());
    assert_eq!(f.count("managed_ready_receipt"),1);assert_eq!(f.count("managed_stage_publication"),0);
    f.assert_no_wire();drop(binding);f.close().await;drop(directory);
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn a_known_compact_receipt_without_current_catalog_settlement_never_returns_a_fresh_charge_grant() {
    let f=Fixture::new(false).await;let (directory,binding,manifest)=bound(&f).await;
    let publisher=f.core.stage_publisher();
    let mutations=f.core.stage_mutations();
    publisher.retirement_checkpoint_for_test(Arc::new(move|point| {
        if point=="before_settle" {drop(mutations.begin()?);}
        Ok(())
    }));
    assert!(matches!(publisher.discard_ready(&binding,manifest.clone()).await,Err(Error::Unknown)));
    assert_eq!(f.count("managed_ready_receipt"),1);assert_eq!(f.count("managed_stage_publication"),0);
    assert!(!f.stage().exists());
    assert_eq!(f.core.managed_sources().catalog().view().inode_count(),2,"failed settlement retains original negative evidence");
    assert!(matches!(publisher.discard_ready(&binding,manifest).await.unwrap(),ReadyDiscard::Historical));
    f.assert_no_admission();f.assert_no_wire();drop(binding);f.close().await;drop(directory);
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn locked_restart_after_actual_partial_removal_preserves_unknown_without_repair_or_replay() {
    for phase in ["before_manifest_write","before_metadata_unlink","closed"] {
        let f=Fixture::new(false).await;let (directory,binding,manifest)=bound(&f).await;
        f.core.stage_publisher().retirement_checkpoint_for_test(Arc::new(move|point|if point==phase {Err(Error::Storage)} else {Ok(())}));
        assert!(matches!(f.core.stage_publisher().discard_ready(&binding,manifest).await.unwrap(),ReadyDiscard::Retained));
        let bytes=std::fs::read(f.stage().join("bytes")).ok();let metadata=std::fs::read(f.stage().join("manifest.json")).ok();
        drop(binding);f.outbox.shutdown().await;f.core.shutdown().await;drop(directory);
        let directory=Arc::new(DataDirectoryLock::acquire(f.temp.path()).unwrap());
        let mut config=CoreConfig::new(f.temp.path(),f.secrets.clone());config.host=f.core.host().config().clone();
        config.autostart=false;config.directory_lock=Some(directory);
        let core=Core::open(config).await.unwrap();
        assert_eq!(core.managed_sources().census(),(0,0,1));
        assert_eq!(std::fs::read(f.stage().join("bytes")).ok(),bytes);
        assert_eq!(std::fs::read(f.stage().join("manifest.json")).ok(),metadata);
        assert_eq!(f.count("managed_ready_retained"),1);assert_eq!(f.count("managed_ready_receipt"),0);
        f.assert_no_admission();f.assert_no_wire();core.shutdown().await;drop(core);f.close().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn every_failed_full_edge_stops_at_earned_physical_state_without_a_fresh_result() {
    for edge in ["intent","bytes_absent","stage_absent","compact"] {
        let f=Fixture::new(false).await;let (directory,binding,manifest)=bound(&f).await;
        let sql=match edge {
            "intent"=>"CREATE TRIGGER fail_disposal_full AFTER INSERT ON managed_ready_retirement BEGIN INSERT INTO edge_deferred_fault VALUES('missing-owner'); END;".to_owned(),
            "compact"=>"CREATE TRIGGER fail_disposal_full AFTER INSERT ON managed_ready_receipt BEGIN INSERT INTO edge_deferred_fault VALUES('missing-owner'); END;".to_owned(),
            phase=>format!("CREATE TRIGGER fail_disposal_full AFTER UPDATE OF phase ON managed_ready_retirement WHEN NEW.phase='{phase}' BEGIN INSERT INTO edge_deferred_fault VALUES('missing-owner'); END;"),
        };
        f.core.open_db().unwrap().conn().execute_batch("CREATE TABLE edge_deferred_fault(owner TEXT REFERENCES account(account_id) DEFERRABLE INITIALLY DEFERRED)").unwrap();
        f.core.open_db().unwrap().conn().execute_batch(&sql).unwrap();
        let original=std::fs::read(f.stage().join("manifest.json")).unwrap();
        assert!(!matches!(f.core.stage_publisher().discard_ready(&binding,manifest).await,Ok(ReadyDiscard::Fresh(_))),"{edge}");
        assert_eq!(f.count("managed_ready_receipt"),0,"{edge}");
        if edge=="intent" {
            assert_eq!(std::fs::read(f.stage().join("manifest.json")).unwrap(),original);
            assert_eq!(std::fs::read(f.stage().join("bytes")).unwrap(),b"synthetic bytes");
        } else {
            assert!(f.core.storage_failed(),"{edge}");
            assert!(!f.stage().join("bytes").exists());
            if edge=="bytes_absent" {assert!(f.stage().join("manifest.json").exists());}
            else {assert!(!f.stage().exists());}
        }
        f.assert_no_admission();f.assert_no_wire();drop(binding);f.close().await;drop(directory);
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn malformed_typed_zero_reference_rows_beyond_256_are_not_erased_by_clean_index_coverage() {
    for mode in ["outbox","media","mediaArray","preview","oversized"] {
        let f=Fixture::new(false).await;let (directory,binding,manifest)=bound(&f).await;
        let db=f.core.open_db().unwrap();let conversation=ch_db::get_conversation(db.conn(),"owner","chat").unwrap().unwrap().id;
        let tx=db.transaction().unwrap();let mut last=0;
        for n in 0..300 {
            last=ch_db::insert_message(&tx,&ch_db::MessageRow {conversation_id:conversation,message_id:format!("semantic-{n}"),
                direction:"in".into(),text:Some("ordinary".into()),sent_at:1,..Default::default()}).unwrap();
        }
        match mode {
            "outbox"=>{tx.execute("INSERT INTO outbox(account_id,chat_id,client_id,kind,method,params_json,state,created_at,updated_at)
                VALUES('owner','chat','malformed','send_file','messages.send_file','{}','failed',0,0)",[]).unwrap();},
            "media"=>{tx.execute("UPDATE message SET media_json='{}' WHERE id=?1",[last]).unwrap();},
            "mediaArray"=>{tx.execute("UPDATE message SET media_json='[\"document\"]' WHERE id=?1",[last]).unwrap();},
            "preview"=>{tx.execute("UPDATE message SET link_preview_json='[]' WHERE id=?1",[last]).unwrap();},
            _=>{tx.execute("UPDATE message SET ext_json=?1 WHERE id=?2",rusqlite::params![
                serde_json::json!({"description":"x".repeat(70_000)}).to_string(),last]).unwrap();},
        }
        tx.commit().unwrap();
        loop {let step=ch_db::backfill_managed_references(db.conn()).unwrap();if step.coverage.complete&&!step.coverage.dirty {break;}}
        assert_eq!(f.count("managed_ref"),0);
        let before=std::fs::read(f.stage().join("manifest.json")).unwrap();
        assert!(matches!(f.core.stage_publisher().discard_ready(&binding,manifest.clone()).await,Err(Error::Busy)),"{mode}");
        assert_eq!(std::fs::read(f.stage().join("manifest.json")).unwrap(),before);assert_eq!(f.count("managed_ready_retirement"),0);
        assert_eq!(f.count("managed_ready_receipt"),0);assert_eq!(f.count("managed_source"),0);
        db.conn().execute("DELETE FROM outbox WHERE client_id='malformed'",[]).unwrap();
        db.conn().execute("UPDATE message SET media_json=NULL,link_preview_json=NULL,ext_json=NULL WHERE id=?1",[last]).unwrap();
        assert!(matches!(f.core.stage_publisher().discard_ready(&binding,manifest).await.unwrap(),ReadyDiscard::Fresh(_)),"{mode}");
        assert_eq!(f.count("managed_ready_receipt"),1);f.assert_no_wire();drop(binding);f.close().await;drop(directory);
    }
}
