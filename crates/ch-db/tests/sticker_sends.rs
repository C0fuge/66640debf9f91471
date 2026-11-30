//! Schema14 durable evidence is neither a queue nor a permission to replay.
use ch_db::*;
fn seed(db:&Db) {db.conn().execute_batch("INSERT INTO plugin(plugin_id,name,first_seen_at,last_seen_at) VALUES('fixture','Fixture',0,0);INSERT INTO account(account_id,plugin_id,created_at,updated_at) VALUES('owner','fixture',11,11);").unwrap();}
fn row(key:&str)->StickerSendRow {StickerSendRow {id:format!("{:032x}",if key=="one"{1}else{2}),account_id:"owner".into(),request_key:key.into(),proof_hash:vec![1;32],intent_hash:vec![2;32],plugin_id:"fixture".into(),account_created_at:11,target_json:"{}".into(),phase:"queued".into(),message_id:None,error_code:None,created_at:12,updated_at:12}}
#[test]
fn migration13_upgrade_reopen_preserves_other_rows_and_constraints_retain_identity() {
    let temp=tempfile::tempdir().unwrap();let path=temp.path().join("isolated.db");let db=Db::open_unmigrated(&path).unwrap();db.migrate_to(13).unwrap();seed(&db);db.conn().execute("INSERT INTO settings(key,value_json,updated_at) VALUES('fixture','{\"kept\":true}',12)",[]).unwrap();db.migrate_to(14).unwrap();
    let first=row("one");let tx=db.transaction().unwrap();insert_sticker_send(&tx,&first).unwrap();tx.commit().unwrap();
    for sql in ["UPDATE sticker_send SET request_key='other'","UPDATE sticker_send SET proof_hash=zeroblob(32)","DELETE FROM sticker_send","UPDATE sticker_send SET phase='sent'","UPDATE sticker_send SET phase='refused',error_code='outcomeUnknown'","UPDATE sticker_send SET phase='unknown',error_code=NULL"] {assert!(db.conn().execute(sql,[]).is_err(),"{sql}");}
    assert!(!transition_sticker_send(db.conn(),&first.id,"sending","sent",Some("42"),None).unwrap());assert!(transition_sticker_send(db.conn(),&first.id,"queued","sending",None,None).unwrap());assert!(transition_sticker_send(db.conn(),&first.id,"sending","sent",Some("42"),None).unwrap());assert!(transition_sticker_send(db.conn(),&first.id,"sent","queued",None,None).is_err());
    drop(db);let db=Db::open(&path).unwrap();let stored=get_sticker_send(db.conn(),"owner","one").unwrap().unwrap();assert_eq!(stored.phase,"sent");assert_eq!(stored.message_id.as_deref(),Some("42"));assert_eq!(stored.proof_hash,first.proof_hash);assert_eq!(db.conn().query_row("SELECT value_json FROM settings WHERE key='fixture'",[],|r|r.get::<_,String>(0)).unwrap(),"{\"kept\":true}");
    db.conn().execute("DELETE FROM account WHERE account_id='owner'",[]).unwrap();assert!(get_sticker_send(db.conn(),"owner","one").unwrap().is_none());
}
#[test]
fn rollback_unique_key_and_target_byte_bound_do_not_leave_partial_admission() {
    let db=Db::open_in_memory().unwrap();seed(&db);{let tx=db.transaction().unwrap();insert_sticker_send(&tx,&row("one")).unwrap();tx.rollback().unwrap();}assert!(get_sticker_send(db.conn(),"owner","one").unwrap().is_none());insert_sticker_send(db.conn(),&row("one")).unwrap();let mut duplicate=row("one");duplicate.id="f".repeat(32);assert!(insert_sticker_send(db.conn(),&duplicate).is_err());
    let mut wide=row("two");wide.target_json=serde_json::json!({"literal":"я".repeat(2048)}).to_string();assert!(wide.target_json.len()>4096);assert!(insert_sticker_send(db.conn(),&wide).is_err());assert!(get_sticker_send(db.conn(),"owner","two").unwrap().is_none());assert!(db.integrity_ok().unwrap());
}
#[test]
fn cold_recovery_refuses_queued_marks_sending_unknown_and_never_requeues_terminal_evidence() {
    let db=Db::open_in_memory().unwrap();seed(&db);let first=row("one");let second=row("two");insert_sticker_send(db.conn(),&first).unwrap();insert_sticker_send(db.conn(),&second).unwrap();transition_sticker_send(db.conn(),&second.id,"queued","sending",None,None).unwrap();recover_sticker_sends(db.conn()).unwrap();
    let a=get_sticker_send(db.conn(),"owner","one").unwrap().unwrap();let b=get_sticker_send(db.conn(),"owner","two").unwrap().unwrap();assert_eq!((a.phase.as_str(),a.error_code.as_deref()),("refused",Some("unavailable")));assert_eq!((b.phase.as_str(),b.error_code.as_deref()),("unknown",Some("outcomeUnknown")));recover_sticker_sends(db.conn()).unwrap();assert_eq!(get_sticker_send(db.conn(),"owner","two").unwrap().unwrap().phase,"unknown");
}
