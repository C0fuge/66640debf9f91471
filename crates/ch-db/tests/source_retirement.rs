//! SQL metadata only. Phase/result labels never supply Source/FD authority.
use ch_db::{Db,migrations};
use rusqlite::{Connection,params};
const STAGE:&str="11111111111111111111111111111111";
const CLIENT:&str="22222222222222222222222222222222";
const BIRTH:&str="33333333333333333333333333333333";
const PRODUCER:&str="44444444444444444444444444444444";
const DISPATCH:&str="55555555555555555555555555555555";
const NONCE:&str="66666666666666666666666666666666";
const PATH:&str="/synthetic/source/bytes";
fn setup(c:&Connection,promised:bool,archive:bool) {
 c.execute_batch("INSERT INTO plugin(plugin_id,name,first_seen_at,last_seen_at) VALUES('fixture','Fixture',0,0);
 INSERT INTO account(account_id,plugin_id,created_at,updated_at) VALUES('owner','fixture',0,0);
 INSERT INTO conversation(id,account_id,chat_id,kind,created_at,updated_at) VALUES(1,'owner','chat','group',0,0);
 INSERT INTO message(id,conversation_id,message_id,direction,sent_at,created_at,updated_at) VALUES(1,1,'other','in',0,0,0);").unwrap();
 c.execute("INSERT INTO managed_source(id,stage_id,client_id,account_id,plugin_id,account_created_at,chat_id,path,fingerprint_json,intent_json,created_at,updated_at)
 VALUES(1,?1,?2,'owner','fixture',0,'chat',?3,'{}','{}',0,0)",params![STAGE,CLIENT,PATH]).unwrap();
 c.execute("INSERT INTO managed_stage_publication(stage_id,nonce,client_id,account_id,plugin_id,account_created_at,path,identity_json,source_id,created_at)
 VALUES(?1,?2,?3,'owner','fixture',0,?4,'{}',1,0)",params![STAGE,BIRTH,CLIENT,PATH]).unwrap();
 c.execute("INSERT INTO managed_producer(id,nonce,core_nonce,platform) VALUES(1,?1,?1,'linux')",[PRODUCER]).unwrap();
 c.execute("INSERT INTO outbox(id,account_id,chat_id,client_id,kind,method,params_json,state,result_message_ids,created_at,updated_at)
 VALUES(1,'owner','chat',?1,'send_file','messages.send_file','{}','sent','[\"remote\"]',0,1)",[CLIENT]).unwrap();
 c.execute("INSERT INTO managed_dispatch(id,nonce,source_id,producer_id,outbox_id,client_id,method,params_json,source_fingerprint,source_release,state,result_ids_json,response_digest,created_at,updated_at)
 VALUES(1,?1,1,1,1,?2,'messages.send_file','{}','{}',?3,?4,'[\"remote\"]',?5,0,1)",
 params![DISPATCH,CLIENT,promised.then_some("on_success"),if promised {"positive"} else {"unknown"},"a".repeat(64)]).unwrap();
 c.execute("UPDATE managed_source SET settled_dispatch_id=1",[]).unwrap();
 c.execute("INSERT INTO managed_outbox_dispatch(outbox_id,dispatch_id) VALUES(1,1)",[]).unwrap();
 if archive {c.execute("INSERT INTO managed_sent_receipt(client_id,outbox_id,source_id,stage_id,birth_nonce,dispatch_id,dispatch_nonce,producer_nonce,
 account_id,plugin_id,account_created_at,chat_id,path,fingerprint_json,params_json,result_ids_json,response_digest,item_json,created_at,settled_at)
 VALUES(?1,1,1,?2,?3,1,?4,?5,'owner','fixture',0,'chat',?6,'{}','{}','[\"remote\"]',?7,'{}',0,1)",
 params![CLIENT,STAGE,BIRTH,DISPATCH,PRODUCER,PATH,"a".repeat(64)]).unwrap();}
}
fn intent(c:&Connection,overrides:Option<(&str,&str)>)->rusqlite::Result<usize> {
 let columns=["source_id","stage_id","nonce","birth_nonce","client_id","dispatch_id","dispatch_nonce","producer_nonce","account_id","plugin_id","account_created_at","chat_id","topic_id","path","fingerprint_json","canonical_evidence_json","response_digest","created_at","updated_at"];
 let mut values=vec!["s.id","s.stage_id","?1","b.nonce","s.client_id","d.id","d.nonce","p.nonce","s.account_id","s.plugin_id","s.account_created_at","s.chat_id","s.topic_id","s.path","s.fingerprint_json","'{}'","d.response_digest","2","2"];
 if let Some((name,value))=overrides {values[columns.iter().position(|c|*c==name).unwrap()]=value;}
 c.execute(&format!("INSERT INTO managed_source_retirement({}) SELECT {} FROM managed_source s
 JOIN managed_stage_publication b ON b.source_id=s.id JOIN managed_dispatch d ON d.id=s.settled_dispatch_id
 JOIN managed_producer p ON p.id=d.producer_id",columns.join(","),values.join(",")),[NONCE])
}
fn retain(c:&Connection)->rusqlite::Result<usize> {
 c.execute("INSERT INTO managed_source_retained(source_id,stage_id,nonce,birth_nonce,client_id,dispatch_id,dispatch_nonce,producer_nonce,
 account_id,plugin_id,account_created_at,chat_id,topic_id,path,version,fingerprint_json,canonical_evidence_json,response_digest,created_at,updated_at,last_phase,retained_at)
 SELECT source_id,stage_id,nonce,birth_nonce,client_id,dispatch_id,dispatch_nonce,producer_nonce,account_id,plugin_id,account_created_at,
 chat_id,topic_id,path,version,fingerprint_json,canonical_evidence_json,response_digest,created_at,updated_at,phase,3 FROM managed_source_retirement",[])
}
fn reference(c:&Connection)->rusqlite::Result<usize> {
 c.execute("UPDATE message SET media_json='{\"kind\":\"document\",\"path\":\"/outside/ordinary\"}' WHERE id=1",[])
}
#[test]
fn source_intent_requires_original_promised_native_sent_owner_and_birth() {
 for (promise,archive) in [(false,true),(true,false)] {
  let db=Db::open_in_memory().unwrap();setup(db.conn(),promise,archive);assert!(intent(db.conn(),None).is_err());
 }
 let db=Db::open_in_memory().unwrap();let c=db.conn();setup(c,true,true);
 for change in [("source_id","2"),("stage_id","'ffffffffffffffffffffffffffffffff'"),("nonce","'invalid'"),
 ("birth_nonce","'ffffffffffffffffffffffffffffffff'"),("client_id","'ffffffffffffffffffffffffffffffff'"),
 ("dispatch_id","2"),("dispatch_nonce","'ffffffffffffffffffffffffffffffff'"),("producer_nonce","'ffffffffffffffffffffffffffffffff'"),
 ("account_id","'foreign'"),("plugin_id","'foreign'"),("account_created_at","1"),("chat_id","'other'"),("topic_id","'other'"),
 ("path","'/other'"),("fingerprint_json","'{\"bad\":true}'"),("response_digest","'ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff'"),
 ("canonical_evidence_json","'[]'"),("created_at","-1"),("updated_at","1")] {
  assert!(intent(c,Some(change)).is_err(),"{}",change.0);
 }
 intent(c,None).unwrap();assert!(c.execute("UPDATE managed_source_retirement SET path=path",[]).is_err());
 assert!(c.execute("UPDATE managed_source_retirement SET phase='stage_absent'",[]).is_err());
 assert!(reference(c).is_err());assert!(c.execute("UPDATE message SET ext_json='{' WHERE id=1",[]).is_err());
 assert!(c.execute("DELETE FROM managed_source_retirement",[]).is_err());assert!(c.execute("DELETE FROM managed_source",[]).is_err());
}
#[test]
fn every_source_phase_hands_off_only_exact_negative_history_and_never_resumes() {
 for target in ["intent","marked","bytes_absent","stage_absent"] {
  let db=Db::open_in_memory().unwrap();let c=db.conn();setup(c,true,true);intent(c,None).unwrap();
  for next in ["intent","marked","bytes_absent","stage_absent"] {
   c.execute("UPDATE managed_source_retirement SET phase=?1",[next]).unwrap();if next==target {break;}
  }
  let tx=db.transaction().unwrap();retain(&tx).unwrap();tx.execute("DELETE FROM managed_source_retirement",[]).unwrap();tx.commit().unwrap();
  assert_eq!(c.query_row("SELECT last_phase FROM managed_source_retained",[],|r|r.get::<_,String>(0)).unwrap(),target);
  reference(c).unwrap();assert!(c.execute("UPDATE managed_source_retained SET retained_at=retained_at",[]).is_err());
  assert!(c.execute("DELETE FROM managed_source_retained",[]).is_err());assert!(c.execute("DELETE FROM managed_source",[]).is_err());
  assert!(intent(c,None).is_err());assert_eq!(c.query_row("SELECT count(*) FROM managed_source",[],|r|r.get::<_,i64>(0)).unwrap(),1);
  c.execute("DELETE FROM account WHERE account_id='owner'",[]).unwrap();assert!(db.integrity_ok().unwrap());
  assert_eq!(c.query_row("SELECT count(*) FROM managed_source_retained",[],|r|r.get::<_,i64>(0)).unwrap(),0);
 }
}
#[test]
fn source_handoff_rollback_preserves_the_original_reference_fence() {
 let db=Db::open_in_memory().unwrap();let c=db.conn();setup(c,true,true);intent(c,None).unwrap();
 let tx=db.transaction().unwrap();retain(&tx).unwrap();tx.execute("DELETE FROM managed_source_retirement",[]).unwrap();tx.rollback().unwrap();
 assert_eq!(c.query_row("SELECT count(*) FROM managed_source_retained",[],|r|r.get::<_,i64>(0)).unwrap(),0);
 assert!(reference(c).is_err());
}
#[test]
fn source_metadata_upgrade_reapply_and_failure_preserve_whole_versions() {
 let temp=tempfile::tempdir().unwrap();let path=temp.path().join("metadata.db");
 let db=Db::open_unmigrated(&path).unwrap();db.migrate_to(10).unwrap();setup(db.conn(),true,true);
 db.migrate_to(11).unwrap();intent(db.conn(),None).unwrap();
 // Replay the source-retirement step while the fixture really remains v11;
 // do not apply a later ALTER without its transactional version stamp.
 let sql=migrations::MIGRATIONS.iter().find(|m|m.version==11).unwrap().sql;
 db.conn().execute_batch(sql).unwrap();assert_eq!(db.schema_version().unwrap(),11);
 assert!(!migrations::has_column(db.conn(),"folder","kind").unwrap());drop(db);
 let db=Db::open(&path).unwrap();assert_eq!(db.schema_version().unwrap(),migrations::LATEST);assert!(reference(db.conn()).is_err());
 assert_eq!(db.conn().query_row("SELECT source_id FROM managed_source_retirement",[],|r|r.get::<_,i64>(0)).unwrap(),1);
 assert_eq!(db.conn().query_row("SELECT source_id FROM managed_sent_receipt",[],|r|r.get::<_,i64>(0)).unwrap(),1);
 let bad=Db::open_unmigrated(temp.path().join("bad.db")).unwrap();bad.migrate_to(10).unwrap();
 bad.conn().execute("CREATE TABLE managed_source_retirement(collision TEXT)",[]).unwrap();
 assert!(bad.migrate_to(11).is_err());assert_eq!(bad.schema_version().unwrap(),10);
 assert_eq!(bad.conn().query_row("SELECT count(*) FROM sqlite_master WHERE name='managed_source_retirement_lineage'",[],|r|r.get::<_,i64>(0)).unwrap(),0);
}
