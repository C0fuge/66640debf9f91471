//! Real native readers/results and FULL work. No successful observation factory.
use super::*;
fn count(f:&Fixture)->usize {f.core.managed_sources().owner_barriers().native_observations_for_test()}
pub(super) async fn observed(f:&Fixture) {
    tokio::time::timeout(Duration::from_secs(5),async {
        while count(f)!=1 {tokio::task::yield_now().await;}
    }).await.unwrap();
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn actual_current_promised_native_observation_retains_all_source_resources_and_is_not_restored_from_rows() {
    let f=Fixture::with_mode(true,Some("early")).await;
    let item=f.outbox.enqueue_managed_file_checked(f.claim().await).await.unwrap();f.outbox.start().unwrap();
    tokio::time::timeout(Duration::from_secs(5),async {
        while !f.temp.path().join("wire").exists() {tokio::task::yield_now().await;}
    }).await.unwrap();
    assert_eq!(count(&f),0);assert!(!f.temp.path().join("wire.closed").exists());
    std::fs::write(f.temp.path().join("wire.release"),b"close actual promised reader").unwrap();
    wait_native_state(&f,item.id,OutboxState::Sent).await;observed(&f).await;
    assert_eq!(std::fs::read_to_string(f.temp.path().join("wire.closed")).unwrap(),"True");
    assert_eq!(f.core.managed_sources().census(),(0,1,0));
    assert_eq!(f.count("managed_source"),1);assert_eq!(f.count("managed_stage_publication"),1);
    assert_eq!(f.count("managed_dispatch"),1);assert_eq!(f.count("managed_ready_receipt"),0);assert_eq!(f.count("managed_retirement"),0);
    assert_eq!(std::fs::read(f.stage().join("bytes")).unwrap(),b"synthetic bytes");
    let db=f.core.open_db().unwrap();
    assert_eq!(db.conn().query_row("SELECT state FROM managed_source",[],|r|r.get::<_,String>(0)).unwrap(),"retained");
    assert_eq!(db.conn().query_row("SELECT state FROM managed_producer",[],|r|r.get::<_,String>(0)).unwrap(),"unresolved");
    let before=std::fs::read(f.temp.path().join("wire")).unwrap();
    f.outbox.shutdown().await;f.core.shutdown().await;
    let mut config=CoreConfig::new(f.temp.path(),f.secrets.clone());config.host=f.core.host().config().clone();config.autostart=false;
    let core=Core::open(config).await.unwrap();
    assert_eq!(core.managed_sources().owner_barriers().native_observations_for_test(),0,"positive SQL cannot recreate the actual callback observation");
    assert_eq!(core.managed_sources().census(),(0,0,1));
    assert_eq!(std::fs::read(f.temp.path().join("wire")).unwrap(),before);
    assert_eq!(std::fs::read(f.stage().join("bytes")).unwrap(),b"synthetic bytes");
    assert!(matches!(f.outbox.retry(item.id),Err(OutboxError::ManagedUnavailable)));
    core.shutdown().await;drop(core);f.close().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn positive_sql_labels_while_the_actual_native_reader_is_open_do_not_mint_an_observation() {
    let f=Fixture::with_mode(true,Some("never")).await;
    let item=f.outbox.enqueue_managed_file_checked(f.claim().await).await.unwrap();f.outbox.start().unwrap();
    tokio::time::timeout(Duration::from_secs(5),async {
        while !f.temp.path().join("wire").exists() {tokio::task::yield_now().await;}
    }).await.unwrap();
    assert!(!f.temp.path().join("wire.closed").exists());assert_eq!(count(&f),0);
    // Deliberately fake descriptive metadata, not a successful reader/FS result.
    let db=f.core.open_db().unwrap();let tx=db.transaction().unwrap();
    tx.execute("UPDATE managed_dispatch SET state='positive',result_ids_json='[\"remote-file\"]',response_digest=?1",
        ["a".repeat(64)]).unwrap();
    tx.execute("UPDATE managed_source SET settled_dispatch_id=(SELECT id FROM managed_dispatch LIMIT 1)",[]).unwrap();tx.commit().unwrap();
    wait_native_state(&f,item.id,OutboxState::Failed).await;
    assert_eq!(count(&f),0);assert!(!f.temp.path().join("wire.closed").exists());
    assert_eq!(f.count("managed_source"),1);assert_eq!(f.count("managed_retirement"),0);
    assert_eq!(std::fs::read(f.stage().join("bytes")).unwrap(),b"synthetic bytes");
    assert!(matches!(f.outbox.retry(item.id),Err(OutboxError::ManagedUnavailable)));
    f.close().await;
}
