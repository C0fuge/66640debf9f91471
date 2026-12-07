//! Locked startup can retain UNKNOWN metadata, never resume physical cleanup.
use super::*;
use crate::runtime::DataDirectoryLock;
const SECOND:&str="eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";
fn config(f:&Fixture)->CoreConfig {
    let mut config=CoreConfig::new(f.temp.path(),f.secrets.clone());
    config.host=f.core.host().config().clone();config.autostart=false;config
}
fn journal(f:&Fixture,stage:&str,target:&str,with_retained:bool) {
    let db=f.core.open_db().unwrap();let tx=db.transaction().unwrap();
    let nonce=if stage==STAGE {"dddddddddddddddddddddddddddddddd"} else {"ffffffffffffffffffffffffffffffff"};
    tx.execute("INSERT INTO managed_ready_retirement(stage_id,nonce,birth_nonce,client_id,account_id,
        plugin_id,account_created_at,path,identity_json,created_at,updated_at)
        SELECT stage_id,?1,nonce,client_id,account_id,plugin_id,account_created_at,path,identity_json,0,0
        FROM managed_stage_publication WHERE stage_id=?2",rusqlite::params![nonce,stage]).unwrap();
    for phase in ["intent","marked","bytes_absent","stage_absent"] {
        tx.execute("UPDATE managed_ready_retirement SET phase=?1 WHERE stage_id=?2",rusqlite::params![phase,stage]).unwrap();
        if phase==target {break;}
    }
    if with_retained {
        tx.execute("INSERT INTO managed_ready_retained(stage_id,retirement_nonce,birth_nonce,client_id,
            account_id,plugin_id,account_created_at,path,version,identity_json,last_phase,created_at,updated_at,retained_at)
            SELECT stage_id,nonce,birth_nonce,client_id,account_id,plugin_id,account_created_at,path,version,
            identity_json,phase,created_at,updated_at,1 FROM managed_ready_retirement WHERE stage_id=?1",[stage]).unwrap();
    }
    tx.commit().unwrap();
}
fn unchanged(f:&Fixture,metadata:&[u8]) {
    assert_eq!(std::fs::read(f.stage().join("bytes")).unwrap(),b"synthetic bytes");
    assert_eq!(std::fs::read(f.stage().join("manifest.json")).unwrap(),metadata);
    f.assert_no_admission();f.assert_no_wire();assert_eq!(f.count("managed_ready_receipt"),0);
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn only_genuine_locked_startup_retains_every_pending_phase_without_payload_work_or_replay() {
    for phase in ["intent","marked","bytes_absent","stage_absent"] {
        for previous_negative in [false,true] {
            let f=Fixture::new(false).await;let metadata=std::fs::read(f.stage().join("manifest.json")).unwrap();
            // Descriptive phase hints deliberately do not match physical state:
            // original Ready bytes remain. They cannot authorize resumed unlink.
            journal(&f,STAGE,phase,previous_negative);f.outbox.shutdown().await;f.core.shutdown().await;
            assert!(matches!(Core::open(config(&f)).await,Err(RuntimeError::ManagedLifetimeRecoveryUnavailable)));
            let directory=Arc::new(DataDirectoryLock::acquire(f.temp.path()).unwrap());
            let mut settings=config(&f);settings.directory_lock=Some(directory.clone());
            let core=Core::open(settings).await.unwrap();
            assert_eq!(f.count("managed_ready_retirement"),0);assert_eq!(f.count("managed_ready_retained"),1);
            assert_eq!(core.managed_sources().census(),(0,0,1));unchanged(&f,&metadata);
            let retained:String=core.open_db().unwrap().conn().query_row("SELECT last_phase FROM managed_ready_retained",[],|r|r.get(0)).unwrap();
            assert_eq!(retained,phase);drop(directory);
            assert!(DataDirectoryLock::acquire(f.temp.path()).is_err(),"actual Core owns its configured genuine lock");
            core.shutdown().await;drop(core);
            // Reopen needs a fresh actual kernel object; the old once-bound
            // object can never be reassigned to a second Core issuer.
            let directory=Arc::new(DataDirectoryLock::acquire(f.temp.path()).unwrap());
            let mut settings=config(&f);settings.directory_lock=Some(directory);
            let core=Core::open(settings).await.unwrap();assert_eq!(core.managed_sources().census(),(0,0,1));
            unchanged(&f,&metadata);core.shutdown().await;drop(core);f.close().await;
        }
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn foreign_lock_and_malformed_second_journal_refuse_without_partial_negative_handoff() {
    for mode in ["foreign","owner","budget","mismatched-negative"] {
        let f=Fixture::new(false).await;let metadata=std::fs::read(f.stage().join("manifest.json")).unwrap();
        let binding=f.core.accounts().storage_binding_for("owner").await.unwrap();
        f.core.stage_publisher().copy(binding,crate::managed_stage::CopyDescription {
            stage_id:SECOND.into(),scope:Scope {account:"owner".into(),plugin:"fixture".into(),
                account_created:f.core.accounts().get("owner").await.unwrap().unwrap().created_at,
                chat:"chat".into(),topic:Some("topic".into())},created:1,name:"second.bin".into(),size:15,limit:1024,mp4_video:false,
        },memory_copy(b"synthetic bytes"),|_|Ok(())).await.unwrap();
        journal(&f,STAGE,"intent",false);journal(&f,SECOND,"intent",mode=="mismatched-negative");
        f.outbox.shutdown().await;f.core.shutdown().await;
        if mode!="foreign" {
            let db=f.core.open_db().unwrap();
            db.conn().execute_batch("DROP TRIGGER managed_ready_retirement_identity_immutable; PRAGMA ignore_check_constraints=ON;").unwrap();
            match mode {
                "owner"=>{db.conn().execute("UPDATE managed_ready_retirement SET plugin_id='foreign' WHERE stage_id=?1",[SECOND]).unwrap();},
                "budget"=>{db.conn().execute("UPDATE managed_ready_retirement SET identity_json=printf('%.*c',1048576,'x') WHERE stage_id=?1",[SECOND]).unwrap();},
                _=>{db.conn().execute_batch("DROP TRIGGER managed_ready_retained_stops_journal").unwrap();
                    db.conn().execute("UPDATE managed_ready_retirement SET phase='marked' WHERE stage_id=?1",[SECOND]).unwrap();},
            }
            db.conn().execute_batch("PRAGMA ignore_check_constraints=OFF").unwrap();
        }
        let other=tempfile::tempdir().unwrap();
        let directory=Arc::new(DataDirectoryLock::acquire(if mode=="foreign" {other.path()} else {f.temp.path()}).unwrap());
        let mut settings=config(&f);settings.directory_lock=Some(directory.clone());
        assert!(Core::open(settings).await.is_err(),"{mode}");
        assert_eq!(f.count("managed_ready_retirement"),2,"the first row must roll back too: {mode}");
        assert_eq!(f.count("managed_ready_retained"),i64::from(mode=="mismatched-negative"));
        unchanged(&f,&metadata);drop(directory);f.close().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn lost_actual_startup_waiter_keeps_kernel_owner_through_real_database_worker_and_unreceived_result() {
    let f=Fixture::new(false).await;let metadata=std::fs::read(f.stage().join("manifest.json")).unwrap();
    journal(&f,STAGE,"intent",false);f.outbox.shutdown().await;f.core.shutdown().await;
    let directory=Arc::new(DataDirectoryLock::acquire(f.temp.path()).unwrap());
    let (release,hold,reached)=pause("database");
    let mut settings=config(&f);settings.directory_lock=Some(directory);settings.startup_checkpoint=Some(hold);
    let request=tokio::spawn(Core::open(settings));
    tokio::time::timeout(Duration::from_secs(5),reached).await.unwrap().unwrap();
    request.abort();assert!(request.await.unwrap_err().is_cancelled());
    assert!(DataDirectoryLock::acquire(f.temp.path()).is_err());assert_eq!(f.count("managed_ready_retirement"),1);
    release.release();
    let next=tokio::time::timeout(Duration::from_secs(5),async {
        loop {if let Ok(directory)=DataDirectoryLock::acquire(f.temp.path()) {break directory;}tokio::task::yield_now().await;}
    }).await.unwrap();
    assert_eq!(f.count("managed_ready_retirement"),0);assert_eq!(f.count("managed_ready_retained"),1);
    unchanged(&f,&metadata);drop(next);f.close().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn negative_handoff_has_no_normal_durability_fallback() {
    let f=Fixture::new(false).await;journal(&f,STAGE,"intent",false);f.outbox.shutdown().await;f.core.shutdown().await;
    let directory=Arc::new(DataDirectoryLock::acquire(f.temp.path()).unwrap());let normal=f.core.open_db().unwrap();
    assert!(crate::managed_sources::retain_pending_ready(&normal,f.core.host().config(),&directory).is_err());
    assert_eq!(f.count("managed_ready_retirement"),1);assert_eq!(f.count("managed_ready_retained"),0);
    f.assert_no_admission();f.assert_no_wire();drop(normal);drop(directory);f.close().await;
}
