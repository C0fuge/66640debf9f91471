//! Synthetic SQL metadata only. No filesystem or closure facts are manufactured.
use ch_db::{Db,migrations};
use rusqlite::{Connection,params};
fn setup(c:&Connection) {
 c.execute_batch("INSERT INTO plugin(plugin_id,name,first_seen_at,last_seen_at) VALUES('fixture','Fixture',0,0);
 INSERT INTO account(account_id,plugin_id,created_at,updated_at) VALUES('owner','fixture',0,0);").unwrap();
}
fn seed(c:&Connection,n:i64) {
 let client=format!("{n:032x}");let stage=format!("{:032x}",n+1000);let birth=format!("{:032x}",n+2000);
 let nonce=format!("{:032x}",n+3000);let producer=format!("{:032x}",n+4000);let path=format!("/synthetic/{n}/bytes");
 c.execute("INSERT INTO managed_source(id,stage_id,client_id,account_id,plugin_id,account_created_at,chat_id,path,
 fingerprint_json,intent_json,created_at,updated_at) VALUES(?1,?2,?3,'owner','fixture',0,'chat',?4,'{}','{}',0,0)",params![n,stage,client,path]).unwrap();
 c.execute("INSERT INTO managed_stage_publication(stage_id,nonce,client_id,account_id,plugin_id,account_created_at,path,identity_json,source_id,created_at)
 VALUES(?1,?2,?3,'owner','fixture',0,?4,'{}',?5,0)",params![stage,birth,client,path,n]).unwrap();
 c.execute("INSERT INTO managed_producer(id,nonce,core_nonce,platform) VALUES(?1,?2,?2,'linux')",params![n,producer]).unwrap();
 c.execute("INSERT INTO outbox(id,account_id,chat_id,client_id,kind,method,params_json,state,result_message_ids,created_at,updated_at)
 VALUES(?1,'owner','chat',?2,'send_file','messages.send_file','{}','sent','[\"remote\"]',0,1)",params![n,client]).unwrap();
 c.execute("INSERT INTO managed_dispatch(id,nonce,source_id,producer_id,outbox_id,client_id,method,params_json,source_fingerprint,
 state,result_ids_json,response_digest,created_at,updated_at) VALUES(?1,?2,?1,?1,?1,?3,'messages.send_file','{}','{}','unknown','[\"remote\"]',?4,0,1)",params![n,nonce,client,"a".repeat(64)]).unwrap();
 c.execute("INSERT INTO managed_outbox_dispatch(outbox_id,dispatch_id) VALUES(?1,?1)",[n]).unwrap();
}
fn insert(c:&Connection,n:i64,change:Option<(&str,&str)>)->rusqlite::Result<usize> {
 let cols=["client_id","outbox_id","source_id","stage_id","birth_nonce","dispatch_id","dispatch_nonce","producer_nonce","account_id","plugin_id","account_created_at","chat_id","topic_id","path","fingerprint_json","params_json","result_ids_json","response_digest","item_json","created_at","settled_at"];
 let mut vals=vec!["s.client_id","o.id","s.id","s.stage_id","b.nonce","d.id","d.nonce","p.nonce","s.account_id","s.plugin_id","s.account_created_at","s.chat_id","s.topic_id","s.path","s.fingerprint_json","s.intent_json","d.result_ids_json","d.response_digest","'{}'","o.created_at","o.updated_at"];
 if let Some((col,value))=change {vals[cols.iter().position(|c|*c==col).unwrap()]=value;}
 c.execute(&format!("INSERT INTO managed_sent_receipt({}) SELECT {} FROM managed_source s
 JOIN managed_stage_publication b ON b.source_id=s.id JOIN managed_dispatch d ON d.source_id=s.id
 JOIN managed_producer p ON p.id=d.producer_id JOIN outbox o ON o.id=d.outbox_id WHERE s.id=?1",cols.join(","),vals.join(",")),[n])
}
#[test]
fn sent_metadata_requires_exact_lineage_and_preserves_immutable_identity() {
 let db=Db::open_in_memory().unwrap();let c=db.conn();setup(c);seed(c,1);
 for (col,value) in [("client_id","'ffffffffffffffffffffffffffffffff'"),("outbox_id","2"),("source_id","2"),
 ("stage_id","'ffffffffffffffffffffffffffffffff'"),("birth_nonce","'ffffffffffffffffffffffffffffffff'"),
 ("dispatch_id","2"),("dispatch_nonce","'ffffffffffffffffffffffffffffffff'"),("producer_nonce","'ffffffffffffffffffffffffffffffff'"),
 ("account_id","'foreign'"),("plugin_id","'foreign'"),("account_created_at","1"),("chat_id","'foreign'"),("topic_id","'foreign'"),
 ("path","'/other'"),("fingerprint_json","'{\"wrong\":true}'"),("params_json","'{\"wrong\":true}'"),
 ("result_ids_json","'[\"other\"]'"),("response_digest","'ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff'"),
 ("created_at","1"),("settled_at","2"),("item_json","quote(zeroblob(131073))")] {
 assert!(insert(c,1,Some((col,value))).is_err(),"{col}");
 }
 insert(c,1,None).unwrap();
 assert_eq!(c.execute("UPDATE outbox SET params_json=params_json",[]).unwrap(),1,"bounded reference backfill must retain its real no-op extraction write");
 assert!(c.execute("UPDATE managed_sent_receipt SET settled_at=settled_at",[]).is_err());
 assert!(c.execute("DELETE FROM managed_sent_receipt",[]).is_err());
 assert!(c.execute("UPDATE outbox SET client_id='replacement'",[]).is_err());
 c.execute("DELETE FROM outbox",[]).unwrap();
 assert_eq!(c.query_row("SELECT count(*) FROM managed_sent_receipt",[],|r|r.get::<_,i64>(0)).unwrap(),1);
 assert!(c.execute("INSERT INTO outbox(account_id,chat_id,client_id,kind,method,params_json,created_at,updated_at)
 VALUES('owner','chat','new','send_text','messages.send','{}',0,0)",[]).is_err(),"old item ID cannot target a new queued operation");
 c.execute("DELETE FROM managed_stage_publication",[]).unwrap();c.execute("DELETE FROM managed_source",[]).unwrap();
 assert!(c.execute("INSERT INTO managed_stage_publication(stage_id,nonce,client_id,account_id,plugin_id,account_created_at,path,identity_json,created_at)
 SELECT stage_id,birth_nonce,client_id,account_id,plugin_id,account_created_at,path,'{}',0 FROM managed_sent_receipt",[]).is_err());
 assert!(c.execute("INSERT INTO managed_source(stage_id,client_id,account_id,plugin_id,account_created_at,chat_id,path,fingerprint_json,intent_json,created_at,updated_at)
 SELECT stage_id,client_id,account_id,plugin_id,account_created_at,chat_id,path,'{}','{}',0,0 FROM managed_sent_receipt",[]).is_err());
 c.execute("DELETE FROM account WHERE account_id='owner'",[]).unwrap();
 assert_eq!(c.query_row("SELECT count(*) FROM managed_sent_receipt",[],|r|r.get::<_,i64>(0)).unwrap(),0);
 assert!(db.integrity_ok().unwrap());
}
#[test]
fn logical_history_over_256_is_not_an_active_resource_budget() {
 let db=Db::open_in_memory().unwrap();let c=db.conn();setup(c);
 let tx=db.transaction().unwrap();for n in 1..=300 {seed(&tx,n);insert(&tx,n,None).unwrap();}tx.commit().unwrap();
 assert_eq!(c.query_row("SELECT count(*) FROM managed_sent_receipt",[],|r|r.get::<_,i64>(0)).unwrap(),300);
 c.execute("DELETE FROM outbox",[]).unwrap();c.execute("DELETE FROM managed_stage_publication",[]).unwrap();
 c.execute("DELETE FROM managed_source",[]).unwrap();
 assert_eq!(c.query_row("SELECT source_id FROM managed_sent_receipt WHERE client_id=?1",[format!("{:032x}",300)],|r|r.get::<_,i64>(0)).unwrap(),300);
 assert!(db.integrity_ok().unwrap());
}
#[test]
fn sent_history_upgrade_reapply_and_failed_upgrade_are_atomic() {
 let tmp=tempfile::tempdir().unwrap();let path=tmp.path().join("isolated.db");
 let db=Db::open_unmigrated(&path).unwrap();db.migrate_to(9).unwrap();setup(db.conn());seed(db.conn(),1);
 db.migrate_to(10).unwrap();insert(db.conn(),1,None).unwrap();
 // Replay this historical object's SQL, not whichever migration is latest.
 // Later ADD COLUMN steps must run only through their actual version guard.
 let sql=migrations::MIGRATIONS.iter().find(|m|m.version==10).unwrap().sql;
 db.conn().execute_batch(sql).unwrap();assert_eq!(db.schema_version().unwrap(),10);
 assert!(!migrations::has_column(db.conn(),"folder","kind").unwrap());drop(db);
 let db=Db::open(&path).unwrap();assert_eq!(db.schema_version().unwrap(),migrations::LATEST);assert!(db.integrity_ok().unwrap());
 assert_eq!(db.conn().query_row("SELECT source_id FROM managed_sent_receipt",[],|r|r.get::<_,i64>(0)).unwrap(),1);
 let bad=Db::open_unmigrated(tmp.path().join("bad.db")).unwrap();bad.migrate_to(9).unwrap();
 bad.conn().execute("CREATE TABLE managed_sent_receipt(collision TEXT)",[]).unwrap();
 assert!(bad.migrate_to(10).is_err());assert_eq!(bad.schema_version().unwrap(),9);
 assert_eq!(bad.conn().query_row("SELECT count(*) FROM sqlite_master WHERE name='managed_sent_lineage'",[],|r|r.get::<_,i64>(0)).unwrap(),0);
}

fn queued(client:&str)->ch_db::OutboxRow {
 ch_db::OutboxRow {id:999,account_id:"owner".into(),chat_id:"chat".into(),client_id:client.into(),
 kind:"send_text".into(),method:"messages.send".into(),params:serde_json::json!({"text":"synthetic"}),..Default::default()}
}
#[test]
fn actual_insertion_skips_compacted_history_ids_and_preserves_old_schema_behavior() {
 let db=Db::open_in_memory().unwrap();let c=db.conn();setup(c);
 for n in 1..=300 {seed(c,n);insert(c,n,None).unwrap();}
 c.execute("DELETE FROM outbox",[]).unwrap();
 let next=ch_db::insert_outbox(c,&queued("new-operation")).unwrap();assert_eq!(next,301);
 assert!(ch_db::get_outbox(c,300).unwrap().is_none());assert_eq!(ch_db::get_outbox(c,next).unwrap().unwrap().client_id,"new-operation");
 assert_eq!(c.query_row("SELECT count(*) FROM managed_sent_receipt",[],|r|r.get::<_,i64>(0)).unwrap(),300);
 assert_eq!(ch_db::insert_outbox(c,&queued("following-operation")).unwrap(),302);
 let tmp=tempfile::tempdir().unwrap();let old=Db::open_unmigrated(tmp.path().join("old.db")).unwrap();old.migrate_to(9).unwrap();setup(old.conn());
 assert_eq!(ch_db::insert_outbox(old.conn(),&queued("old-schema")).unwrap(),1);
}
#[test]
fn exhausted_or_unavailable_history_refuses_without_new_active_rows_or_dirty_reference_state() {
 for mode in ["exhausted","missing"] {
  let db=Db::open_in_memory().unwrap();let c=db.conn();setup(c);seed(c,1);insert(c,1,None).unwrap();c.execute("DELETE FROM outbox",[]).unwrap();
  if mode=="exhausted" {
   // Corrupt only isolated descriptive metadata to exercise the numeric bound.
   c.execute_batch("DROP TRIGGER managed_sent_immutable;").unwrap();
   c.execute("UPDATE managed_sent_receipt SET outbox_id=?1",[i64::MAX]).unwrap();
  } else {c.execute("DROP TABLE managed_sent_receipt",[]).unwrap();}
  let before=ch_db::managed_reference_coverage(c).unwrap();
  assert!(ch_db::insert_outbox(c,&queued("refused-operation")).is_err(),"{mode}");
  assert_eq!(c.query_row("SELECT count(*) FROM outbox",[],|r|r.get::<_,i64>(0)).unwrap(),0);
  assert_eq!(ch_db::managed_reference_coverage(c).unwrap(),before);assert!(c.is_autocommit());
 }
}
