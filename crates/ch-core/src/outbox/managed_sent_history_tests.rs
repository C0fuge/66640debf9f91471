use super::*;
#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn actual_native_sent_history_recovers_exact_status_without_bytes_run_or_active_row() {
 let f=Fixture::with_mode(true,Some("success")).await;
 let claim=f.claim().await;let owner=claim.owner_binding().owner().clone();let request=claim.canonical_request().unwrap();
 let item=f.outbox.enqueue_managed_file_checked(claim).await.unwrap();f.outbox.start().unwrap();
 wait_native_state(&f,item.id,OutboxState::Sent).await;
 assert_eq!(f.count("managed_sent_receipt"),1);assert_eq!(f.count("managed_source"),1);
 assert_eq!(f.count("managed_stage_publication"),1);assert_eq!(f.count("managed_dispatch"),1);
 let original=f.outbox.get_by_client_id(&f.client).unwrap().unwrap();
 assert_eq!(original.state,OutboxState::Sent);
 f.outbox.shutdown().await;
 let db=f.core.open_db().unwrap();db.conn().execute("DELETE FROM outbox WHERE id=?1",[item.id]).unwrap();
 // Deliberately change synthetic bytes after deleting only the active row. A
 // metadata lookup cannot reopen/validate/send the path, even when the run ended.
 std::fs::set_permissions(f.stage().join("bytes"),std::fs::Permissions::from_mode(0o600)).unwrap();
 std::fs::write(f.stage().join("bytes"),b"changed synthetic bytes").unwrap();
 let before=std::fs::read(f.temp.path().join("wire")).unwrap();
 assert_eq!(f.outbox.get_by_client_id(&f.client).unwrap(),Some(original.clone()));
 assert_eq!(f.outbox.get_matching_admission(&owner,&f.client,&request).unwrap(),Some(original.clone()));
 assert_eq!(f.outbox.enqueue_with_id(&owner,&f.client,request.clone(),None).unwrap(),original.clone());
 let OutboxRequest::SendFile(mut wrong)=request else {panic!("file request")};wrong.caption=Some("other intent".into());
 assert!(matches!(f.outbox.get_matching_admission(&owner,&f.client,&OutboxRequest::SendFile(wrong)),Err(OutboxError::AdmissionConflict)));
 let mut foreign=owner.clone();foreign.created_at+=1;
 assert!(matches!(f.outbox.get_matching_admission(&foreign,&f.client,&OutboxRequest::SendText(MessagesSendParams {
     account_id:owner.account_id.clone(),chat_id:"chat".into(),text:"collision".into(),..Default::default()
 })),Err(OutboxError::AdmissionConflict)));
 assert_eq!(f.count("outbox"),0);assert_eq!(f.count("message"),1);
 assert_eq!(std::fs::read(f.temp.path().join("wire")).unwrap(),before);
 f.core.shutdown().await;
 let mut config=CoreConfig::new(f.temp.path(),f.secrets.clone());config.host=f.core.host().config().clone();config.autostart=false;
 let cold=Core::open(config).await.unwrap();let history=Outbox::for_core(&cold,OutboxPolicy::default());
 assert_eq!(history.get_by_client_id(&f.client).unwrap(),Some(original));
 assert_eq!(cold.managed_sources().owner_barriers().native_observations_for_test(),0);
 assert_eq!(std::fs::read(f.temp.path().join("wire")).unwrap(),before);
 history.shutdown().await;cold.shutdown().await;f.close().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn malformed_or_oversized_history_never_becomes_absence_or_fresh_admission() {
 let f=Fixture::with_mode(true,Some("success")).await;
 let claim=f.claim().await;let owner=claim.owner_binding().owner().clone();let request=claim.canonical_request().unwrap();
 let item=f.outbox.enqueue_managed_file_checked(claim).await.unwrap();
 wait_native_state(&f,item.id,OutboxState::Sent).await;f.outbox.shutdown().await;
 let db=f.core.open_db().unwrap();db.conn().execute("DELETE FROM outbox",[]).unwrap();
 let original:String=db.conn().query_row("SELECT item_json FROM managed_sent_receipt",[],|r|r.get(0)).unwrap();
 // Damage only isolated descriptive SQL, never manufacture a successful callback.
 db.conn().execute_batch("DROP TRIGGER managed_sent_immutable; PRAGMA ignore_check_constraints=ON;").unwrap();
 let mut missing:serde_json::Value=serde_json::from_str(&original).unwrap();missing.as_object_mut().unwrap().remove("last_error");
 for bad in ["{}".to_owned(),"[]".to_owned()," ".repeat(131073),missing.to_string(),
     original.replace("\"version\":1","\"version\":2"),original.replace("\"state\":\"sent\"","\"state\":\"queued\"")] {
     db.conn().execute("UPDATE managed_sent_receipt SET item_json=?1",[bad]).unwrap();
     assert!(f.outbox.get_by_client_id(&f.client).is_err());
     assert!(f.outbox.get_matching_admission(&owner,&f.client,&request).is_err());
     assert!(f.outbox.enqueue_with_id(&owner,&f.client,request.clone(),None).is_err());
     assert_eq!(f.count("outbox"),0);assert_eq!(f.count("message"),1);
 }
 f.close().await;
}


#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn actual_native_delivery_history_preserves_timestamps_when_wall_time_moves_backwards() {
 let f=Fixture::with_mode(true,Some("early")).await;
 let item=f.outbox.enqueue_managed_file_checked(f.claim().await).await.unwrap();f.outbox.start().unwrap();
 tokio::time::timeout(Duration::from_secs(5),async {
     while !f.temp.path().join("wire").exists() {tokio::task::yield_now().await;}
 }).await.unwrap();
 let future=now_millis()+60_000;
 // Isolated metadata models creation before a clock step backwards. Never
 // change the host clock and never fabricate a successful native result.
 f.core.open_db().unwrap().conn().execute("UPDATE outbox SET created_at=?1 WHERE id=?2",
     ch_db::rusqlite::params![future,item.id]).unwrap();
 std::fs::write(f.temp.path().join("wire.release"),b"close actual promised reader and reply").unwrap();
 wait_native_state(&f,item.id,OutboxState::Sent).await;
 let sent=f.outbox.get_by_client_id(&f.client).unwrap().unwrap();
 assert_eq!(sent.created_at,future);assert!(sent.updated_at<sent.created_at);
 assert_eq!(f.count("managed_sent_receipt"),1);assert_eq!(f.count("managed_source"),1);
 f.core.open_db().unwrap().conn().execute("DELETE FROM outbox WHERE id=?1",[item.id]).unwrap();
 assert_eq!(f.outbox.get_by_client_id(&f.client).unwrap(),Some(sent));f.close().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn acknowledged_canonical_clear_retains_genuine_managed_delivery_history_and_blocks_late_echo_reconciliation() {
    let f=Fixture::setup_scoped(true,Some("canonical-success"),true,None).await;
    let item=f.outbox.enqueue_managed_file_checked(f.claim().await).await.unwrap();f.outbox.start().unwrap();
    wait_native_state(&f,item.id,OutboxState::Sent).await;native_observation_tests::observed(&f).await;
    f.outbox.shutdown().await;
    let original=f.outbox.get_by_client_id(&f.client).unwrap().unwrap();assert_eq!(original.result_message_ids,Some(vec!["42".into()]));
    let bytes=std::fs::read(f.stage().join("bytes")).unwrap();let wire=std::fs::read(f.temp.path().join("wire")).unwrap();
    let client=f.client.clone();
    f.core.ingest().with_ingest(move|ingest| {
        let conn=ingest.db().conn();let c=ch_db::conversation_rowid(conn,"owner","chat").unwrap().unwrap();let generation=ch_db::history_generation(conn,c).unwrap();
        let tx=ingest.db().transaction().unwrap();ch_db::clear_history_in_transaction(&tx,&generation,42).unwrap();tx.commit().unwrap();
        let stale=serde_json::from_value::<ch_protocol::dto::Message>(serde_json::json!({"id":"42","chat_id":"chat","direction":"out","sent_at":"2023-11-14T22:13:20.000Z","text":"late managed delivery","ext":{"fixture":{"client_id":client}}})).unwrap();
        ingest.apply_sent("fixture","owner",Some(&client),std::slice::from_ref(&stale)).unwrap();
        let event=ch_protocol::Event::from_params("messages.upsert",serde_json::json!({"account_id":"owner","messages":[stale]})).unwrap().unwrap();ingest.apply("fixture",event).unwrap();
        assert!(ch_db::get_message(conn,c,"42").unwrap().is_none());
    }).await.unwrap();
    assert_eq!(f.count("managed_sent_receipt"),1);assert_eq!(f.count("managed_source"),1);assert_eq!(f.count("managed_dispatch"),1);
    // Active FK projection can be released; immutable delivery evidence remains.
    f.core.open_db().unwrap().conn().execute("DELETE FROM outbox WHERE id=?1",[item.id]).unwrap();
    assert_eq!(f.outbox.get_by_client_id(&f.client).unwrap(),Some(original));assert_eq!(f.count("message"),0);
    assert_eq!(std::fs::read(f.stage().join("bytes")).unwrap(),bytes);assert_eq!(std::fs::read(f.temp.path().join("wire")).unwrap(),wire);
    f.close().await;
}
