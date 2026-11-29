//! Negative SQL history on actual protected copies, never a physical success fixture.
use super::*;

fn retained_metadata(f:&Fixture) {
    let db=f.core.open_db().unwrap();let tx=db.transaction().unwrap();
    tx.execute("INSERT INTO managed_ready_retirement(stage_id,nonce,birth_nonce,client_id,account_id,
        plugin_id,account_created_at,path,identity_json,created_at,updated_at)
        SELECT stage_id,?1,nonce,client_id,account_id,plugin_id,account_created_at,path,identity_json,0,0
        FROM managed_stage_publication WHERE stage_id=?2",rusqlite::params!["dddddddddddddddddddddddddddddddd",STAGE]).unwrap();
    tx.execute("INSERT INTO managed_ready_retained(stage_id,retirement_nonce,birth_nonce,client_id,account_id,
        plugin_id,account_created_at,path,version,identity_json,last_phase,created_at,updated_at,retained_at)
        SELECT stage_id,nonce,birth_nonce,client_id,account_id,plugin_id,account_created_at,path,version,
        identity_json,phase,created_at,updated_at,1 FROM managed_ready_retirement",[]).unwrap();
    tx.execute("DELETE FROM managed_ready_retirement",[]).unwrap();tx.commit().unwrap();
}
fn config(f:&Fixture)->CoreConfig {
    let mut config=CoreConfig::new(f.temp.path(),f.secrets.clone());
    config.host=f.core.host().config().clone();config.autostart=false;config
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn retained_history_reopens_only_negative_barriers_without_read_replay_or_success() {
    let f=Fixture::new(false).await;
    let bytes=std::fs::read(f.stage().join("bytes")).unwrap();
    let metadata=std::fs::read(f.stage().join("manifest.json")).unwrap();
    // Seed a descriptive UNKNOWN outcome. No FS operation is performed or earned.
    retained_metadata(&f);f.outbox.shutdown().await;f.core.shutdown().await;
    let core=Core::open(config(&f)).await.unwrap();
    assert_eq!(core.managed_sources().census(),(0,0,1));
    assert_eq!(std::fs::read(f.stage().join("bytes")).unwrap(),bytes);
    assert_eq!(std::fs::read(f.stage().join("manifest.json")).unwrap(),metadata);
    f.assert_no_admission();f.assert_no_wire();
    let binding=core.accounts().storage_binding_for("owner").await.unwrap();
    let proof=VerifiedStageBinding::verify_ready(&binding,STAGE,1024,|_|Ok(())).unwrap();
    assert!(core.stage_publisher().check_unadmitted_ready(&proof).await.is_err());drop(proof);drop(binding);
    assert!(matches!(core.accounts().remove("owner").await,Err(RuntimeError::SourceInUse)));
    core.accounts().start("owner").await.unwrap();
    assert_input_barrier(core.host().call_raw("fixture","messages.send_file",
        serde_json::json!({"account_id":"owner","chat_id":"chat","path":f.stage().join("bytes")}),None).await.unwrap_err());
    f.assert_no_wire();
    // Ordinary no-input RPC still reaches the actual peer. Its marker proves the
    // negative history did not falsely turn every operation into a local success.
    let error=core.host().call_raw("fixture","messages.edit",
        serde_json::json!({"account_id":"owner","chat_id":"chat","text":"ordinary"}),None).await.unwrap_err();
    assert!(matches!(error,HostError::Rpc(ref e) if e.code()==ch_protocol::ErrorCode::MethodNotFound));
    assert_eq!(std::fs::read_to_string(f.temp.path().join("wire")).unwrap(),"messages.edit");
    assert_eq!(f.count("managed_source"),0);assert_eq!(f.count("outbox"),0);assert_eq!(f.count("managed_ready_receipt"),0);
    assert_eq!(f.count("managed_ready_retained"),1);
    core.shutdown().await;f.close().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn malformed_or_foreign_retained_identity_refuses_before_host_without_repairing_files() {
    for sql in ["UPDATE managed_ready_retained SET account_created_at=account_created_at+1",
        "UPDATE managed_ready_retained SET retirement_nonce='FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF'",
        "UPDATE managed_ready_retained SET identity_json=printf('%.*c',1048576,'x')",
        "UPDATE managed_ready_retained SET path='/outside/foreign'",
        "UPDATE managed_ready_retained SET last_phase='complete'"] {
        let f=Fixture::new(false).await;let metadata=std::fs::read(f.stage().join("manifest.json")).unwrap();
        retained_metadata(&f);f.outbox.shutdown().await;f.core.shutdown().await;
        let db=f.core.open_db().unwrap();
        db.conn().execute_batch("DROP TRIGGER managed_ready_retained_immutable;PRAGMA ignore_check_constraints=ON;").unwrap();
        db.conn().execute(sql,[]).unwrap();db.conn().execute_batch("PRAGMA ignore_check_constraints=OFF").unwrap();drop(db);
        assert!(matches!(Core::open(config(&f)).await,Err(RuntimeError::ManagedLifetimeRecoveryUnavailable)),"{sql}");
        assert_eq!(std::fs::read(f.stage().join("manifest.json")).unwrap(),metadata);
        assert_eq!(std::fs::read(f.stage().join("bytes")).unwrap(),b"synthetic bytes");
        assert_eq!(f.count("managed_ready_retained"),1);f.assert_no_admission();f.assert_no_wire();f.close().await;
    }
}
