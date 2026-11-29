//! Actual file/SQL mutations exercise a negative precheck, never a cleanup proof.
use super::*;
use std::{os::unix::fs::{MetadataExt, symlink}, path::Path};

fn reference(f:&Fixture,name:&str,path:&Path)->i64 {
    let db=f.core.open_db().unwrap();
    let conversation=ch_db::get_conversation(db.conn(),"owner","chat").unwrap().unwrap().id;
    let id=ch_db::insert_message(db.conn(),&ch_db::MessageRow {conversation_id:conversation,
        message_id:name.into(),direction:"in".into(),sent_at:1,..Default::default()}).unwrap();
    db.conn().execute("UPDATE message SET media_json=?1 WHERE id=?2",
        rusqlite::params![serde_json::json!({"kind":"document","path":path}).to_string(),id]).unwrap();
    id
}
async fn check(f:&Fixture)->crate::managed_stage::Result<()> {
    let binding=f.core.accounts().storage_binding_for("owner").await.unwrap();
    let proof=VerifiedStageBinding::verify_ready(&binding,STAGE,1024,|_|Ok(())).unwrap();
    f.core.stage_publisher().check_unadmitted_ready(&proof).await
}
fn request(f:&Fixture)->tokio::task::JoinHandle<crate::managed_stage::Result<()>> {
    let core=f.core.clone();
    tokio::spawn(async move {
        let binding=core.accounts().storage_binding_for("owner").await.unwrap();
        let proof=VerifiedStageBinding::verify_ready(&binding,STAGE,1024,|_|Ok(())).unwrap();
        core.stage_publisher().check_unadmitted_ready(&proof).await
    })
}
fn unchanged(f:&Fixture,manifest:&[u8]) {
    assert_eq!(std::fs::read(f.stage().join("bytes")).unwrap(),b"synthetic bytes");
    assert_eq!(std::fs::read(f.stage().join("manifest.json")).unwrap(),manifest);
    for table in ["managed_source","managed_ready_retirement","managed_ready_receipt","outbox"] {assert_eq!(f.count(table),0);}
    assert_eq!(f.count("managed_stage_publication"),1);f.assert_no_wire();
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn every_indexed_page_is_probed_and_stale_outside_label_cannot_hide_a_retargeted_alias() {
    let f=Fixture::new(false).await;
    let manifest=std::fs::read(f.stage().join("manifest.json")).unwrap();
    let ordinary=f.temp.path().join("ordinary");std::fs::write(&ordinary,b"ordinary").unwrap();
    // More than256 references, with duplicate literal paths crossing PK pages.
    for n in 0..300 {reference(&f,&format!("ref-{n}"),&ordinary);}
    let alias=f.temp.path().join("alias");std::fs::write(&alias,b"independent outside file").unwrap();
    let db=f.core.open_db().unwrap();
    // The last actual PK key sorts after the duplicate outside paths, so a
    // truncated/global-cap walk cannot accidentally pass the alias regression.
    let row:i64=db.conn().query_row("SELECT id FROM message ORDER BY CAST(id AS TEXT) DESC LIMIT 1",[],|r|r.get(0)).unwrap();
    db.conn().execute("UPDATE message SET ext_json=?1 WHERE id=?2",
        rusqlite::params![serde_json::json!({"nested":{"attachment_path":alias}}).to_string(),row]).unwrap();
    let outside=std::fs::metadata(&alias).unwrap();
    db.conn().execute("UPDATE managed_ref SET classification='outside',resolved_dev=?1,resolved_ino=?2,
        identity_json='{}' WHERE path=?3",rusqlite::params![i64::try_from(outside.dev()).unwrap(),
        i64::try_from(outside.ino()).unwrap(),alias.to_str()]).unwrap();
    let pages=Arc::new(std::sync::atomic::AtomicUsize::new(0));let count=pages.clone();
    f.core.stage_publisher().alias_checkpoint_for_test(Arc::new(move|phase| {
        if phase=="page" {count.fetch_add(1,std::sync::atomic::Ordering::SeqCst);}
    }));
    check(&f).await.unwrap();assert!(pages.load(std::sync::atomic::Ordering::SeqCst)>=5);
    let revision:i64=db.conn().query_row("SELECT revision FROM managed_ref_clock",[],|r|r.get(0)).unwrap();
    std::fs::remove_file(&alias).unwrap();symlink(f.stage().join("bytes"),&alias).unwrap();
    std::fs::metadata(&alias).unwrap();
    assert_eq!(db.conn().query_row("SELECT revision FROM managed_ref_clock",[],|r|r.get::<_,i64>(0)).unwrap(),revision);
    pages.store(0,std::sync::atomic::Ordering::SeqCst);
    assert!(matches!(check(&f).await,Err(crate::managed_stage::Error::Busy)));
    assert!(pages.load(std::sync::atomic::Ordering::SeqCst)>=5,"the alias is beyond the first256 slots");
    unchanged(&f,&manifest);f.close().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn actual_literal_rebind_sql_revision_and_original_namespace_changes_refuse_the_live_walk() {
    for mode in ["literal","revision","original"] {
        let f=Fixture::new(false).await;
        let original=std::fs::read(f.stage().join("manifest.json")).unwrap();
        let first=f.temp.path().join("first");let second=f.temp.path().join("second");
        std::fs::write(&first,b"first").unwrap();std::fs::write(&second,b"second").unwrap();
        // A regular cached target reaches the first real O_PATH checkpoint.
        // Linux need not resolve even a warm symlink with RESOLVE_CACHED.
        let alias=f.temp.path().join("alias");std::fs::write(&alias,b"first literal target").unwrap();
        let row=reference(&f,"ref",&alias);
        let (release,hook,reached)=pause("probe");f.core.stage_publisher().alias_checkpoint_for_test(hook);
        let pending=request(&f);tokio::time::timeout(Duration::from_secs(5),reached).await.unwrap().unwrap();
        let moved=f.stage().with_file_name("moved-original");
        match mode {
            "literal"=>{std::fs::remove_file(&alias).unwrap();symlink(&second,&alias).unwrap();std::fs::metadata(&alias).unwrap();},
            "revision"=>{f.core.open_db().unwrap().conn().execute("UPDATE message SET media_json=?1 WHERE id=?2",
                rusqlite::params![serde_json::json!({"kind":"document","path":second}).to_string(),row]).unwrap();},
            _=>std::fs::rename(f.stage(),&moved).unwrap(),
        }
        release.release();assert!(pending.await.unwrap().is_err(),"{mode}");
        if mode=="original" {std::fs::rename(moved,f.stage()).unwrap();}
        unchanged(&f,&original);f.close().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn unavailable_fifo_and_oversized_index_fields_veto_without_payload_reads() {
    let f=Fixture::new(false).await;
    let original=std::fs::read(f.stage().join("manifest.json")).unwrap();
    let path=f.temp.path().join("target");
    std::fs::write(&path,b"ordinary").unwrap();let row=reference(&f,"ref",&path);
    check(&f).await.unwrap();
    std::fs::remove_file(&path).unwrap();assert!(check(&f).await.is_err());
    let name=std::ffi::CString::new(path.to_str().unwrap()).unwrap();
    // SAFETY: the path is terminated and the fixture owns its temporary parent.
    assert_eq!(unsafe {libc::mkfifo(name.as_ptr(),0o600)},0);
    assert!(tokio::time::timeout(Duration::from_secs(5),check(&f)).await.unwrap().is_err());
    std::fs::remove_file(&path).unwrap();std::fs::write(&path,b"ordinary").unwrap();
    let db=f.core.open_db().unwrap();
    for column in ["path","column_name","slot"] {
        db.conn().execute_batch("PRAGMA ignore_check_constraints=ON").unwrap();
        db.conn().execute(&format!("UPDATE managed_ref SET {column}=?1 WHERE consumer_kind='message' AND consumer_key=?2"),
            rusqlite::params!["x".repeat(1024*1024),row.to_string()]).unwrap();
        db.conn().execute_batch("PRAGMA ignore_check_constraints=OFF").unwrap();
        assert!(matches!(check(&f).await,Err(crate::managed_stage::Error::Busy)),"{column}");
        db.conn().execute("UPDATE message SET media_json=media_json WHERE id=?1",[row]).unwrap();
    }
    check(&f).await.unwrap();
    // Reference ambiguity must retain a valid Ready file, not label it corrupt.
    for literal in ["relative", "/tmp/../ambiguous", "/tmp/./ambiguous", "/tmp/zero\0suffix", ""] {
        db.conn().execute("UPDATE managed_ref SET path=?1 WHERE consumer_kind='message' AND consumer_key=?2",
            rusqlite::params![literal,row.to_string()]).unwrap();
        assert!(matches!(check(&f).await,Err(crate::managed_stage::Error::Busy)),"{literal:?}");
        db.conn().execute("UPDATE message SET media_json=media_json WHERE id=?1",[row]).unwrap();
    }
    check(&f).await.unwrap();unchanged(&f,&original);f.close().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn lost_alias_caller_retains_actual_descriptors_scope_and_owner_until_core_drain() {
    let f=Fixture::new(false).await;
    let original=std::fs::read(f.stage().join("manifest.json")).unwrap();
    let path=f.temp.path().join("ordinary");std::fs::write(&path,b"ordinary").unwrap();reference(&f,"ref",&path);
    let catalog=f.core.managed_sources().catalog();
    let (release,hook,reached)=pause("pinned");f.core.stage_publisher().alias_checkpoint_for_test(hook);
    let pending=request(&f);tokio::time::timeout(Duration::from_secs(5),reached).await.unwrap().unwrap();
    pending.abort();assert!(matches!(pending.await,Err(error) if error.is_cancelled()));
    assert!(catalog.exclude_readers_for_test().is_err());
    let core=f.core.clone();let shutdown=tokio::spawn(async move {core.shutdown().await;});
    tokio::time::timeout(Duration::from_secs(5),async {
        while f.core.stage_mutations().read_scope().is_ok() {tokio::task::yield_now().await;}
    }).await.unwrap();
    assert!(!shutdown.is_finished());assert!(catalog.exclude_readers_for_test().is_err());
    release.release();tokio::time::timeout(Duration::from_secs(5),shutdown).await.unwrap().unwrap();
    assert!(catalog.exclude_readers_for_test().is_ok());
    unchanged(&f,&original);f.close().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn actual_alias_writer_reuses_reserved_full_slot_while_all_other_metadata_jobs_wait() {
    use std::sync::atomic::{AtomicBool,AtomicUsize,Ordering};
    for lose_caller in [false,true] {
    let f=Fixture::new(false).await;
    f.core.drain_initial_references_for_test().await;
    let original=std::fs::read(f.stage().join("manifest.json")).unwrap();
    let path=f.temp.path().join("ordinary");std::fs::write(&path,b"ordinary").unwrap();reference(&f,"ref",&path);
    let queue=f.core.ingest().reference_queue();
    let (release,hold,reached)=pause("pinned");
    let pages=Arc::new(AtomicUsize::new(0));let visited=pages.clone();
    f.core.stage_publisher().alias_checkpoint_for_test(Arc::new(move|phase| {
        hold(phase);if phase=="page" {visited.fetch_add(1,Ordering::Release);}
    }));
    let pending=request(&f);tokio::time::timeout(Duration::from_secs(5),reached).await.unwrap().unwrap();
    let mut full=Vec::new();
    for n in 0..3 {
        let core=f.core.clone();full.push(tokio::spawn(async move {
            core.managed_proofs().with_transaction(move|scope|->rusqlite::Result<()> {
                scope.transaction().execute("INSERT INTO settings(key,value_json,updated_at) VALUES(?1,'true',0)",
                    [format!("alias-queued-full-{n}")])?;Ok(())
            }).await
        }));
    }
    let core=f.core.clone();let normal=tokio::spawn(async move {
        core.ingest().with_ingest(|ing|ing.db().conn().execute(
            "INSERT INTO settings(key,value_json,updated_at) VALUES('alias-queued-normal','true',0)",[])).await
    });
    let core=f.core.clone();let accounts=tokio::spawn(async move {core.accounts().list().await});
    tokio::time::timeout(Duration::from_secs(5),async {
        while queue.waiting_for_test()<5 {tokio::task::yield_now().await;}
    }).await.unwrap();
    let db=f.core.open_db().unwrap();
    let written=||db.conn().query_row("SELECT count(*) FROM settings WHERE key LIKE 'alias-queued-%'",[],|r|r.get::<_,i64>(0)).unwrap();
    assert_eq!(written(),0);assert!(!normal.is_finished());assert!(!accounts.is_finished());
    assert!(full.iter().all(|job|!job.is_finished()));
    let called=Arc::new(AtomicBool::new(false));let observed=called.clone();
    assert!(matches!(f.core.managed_proofs().with_transaction(move|_|->std::result::Result<(),()> {
        observed.store(true,Ordering::Release);Ok(())
    }).await,Err(crate::runtime::ManagedProofError::Busy)));
    assert!(!called.load(Ordering::Acquire),"all four real FULL slots are occupied");
    // Lose every actual requester. Accepted jobs, the real writer and original
    // descriptors still belong to their workers, rather than these waiters.
    let response=if lose_caller {
        pending.abort();assert!(pending.await.unwrap_err().is_cancelled());None
    } else {Some(pending)};
    for job in &full {job.abort();}normal.abort();accounts.abort();
    for job in full {assert!(job.await.unwrap_err().is_cancelled());}
    assert!(normal.await.unwrap_err().is_cancelled());assert!(accounts.await.unwrap_err().is_cancelled());
    assert_eq!(written(),0);
    release.release();
    if let Some(response)=response {
        tokio::time::timeout(Duration::from_secs(5),response).await.unwrap().unwrap().unwrap();
    }
    tokio::time::timeout(Duration::from_secs(5),async {
        while written()!=4 || queue.waiting_for_test()!=0 {tokio::task::yield_now().await;}
    }).await.unwrap();
    assert_eq!(written(),4);assert!(pages.load(Ordering::Acquire)>0,"actual inline DB page completed");
    unchanged(&f,&original);f.close().await;
    }
}
