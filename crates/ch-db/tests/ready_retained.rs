//! SQL metadata only. Retained rows are uncertainty, never FS/closure/success facts.
use ch_db::{Db,migrations};
use rusqlite::{Connection,params};
const STAGE:&str="11111111111111111111111111111111";
const CLIENT:&str="22222222222222222222222222222222";
const BIRTH:&str="33333333333333333333333333333333";
const JOURNAL:&str="44444444444444444444444444444444";
const PATH:&str="/synthetic/retained/bytes";
const COLUMNS:&str="stage_id,retirement_nonce,birth_nonce,client_id,account_id,plugin_id,account_created_at,path,version,identity_json,last_phase,created_at,updated_at,retained_at";
const VALUES:[&str;14]=["stage_id","nonce","birth_nonce","client_id","account_id","plugin_id","account_created_at","path","version","identity_json","phase","created_at","updated_at","2"];
fn seed(conn:&Connection) {
    conn.execute_batch("INSERT INTO plugin(plugin_id,name,first_seen_at,last_seen_at) VALUES('fixture','Fixture',0,0);
        INSERT INTO account(account_id,plugin_id,created_at,updated_at) VALUES('owner','fixture',0,0);
        INSERT INTO conversation(id,account_id,chat_id,kind,created_at,updated_at) VALUES(1,'owner','chat','group',0,0);
        INSERT INTO message(id,conversation_id,message_id,direction,sent_at,created_at,updated_at) VALUES(1,1,'original','in',0,0,0);").unwrap();
    conn.execute("INSERT INTO managed_stage_publication(stage_id,nonce,client_id,account_id,plugin_id,
        account_created_at,path,identity_json,created_at) VALUES(?1,?2,?3,'owner','fixture',0,?4,?5,0)",
        params![STAGE,BIRTH,CLIENT,PATH,serde_json::json!({"manifest":{"sha256":"a".repeat(64)}}).to_string()]).unwrap();
}
fn journal(conn:&Connection)->rusqlite::Result<usize> {
    conn.execute("INSERT INTO managed_ready_retirement(stage_id,nonce,birth_nonce,client_id,account_id,
        plugin_id,account_created_at,path,identity_json,created_at,updated_at)
        SELECT stage_id,?1,nonce,client_id,account_id,plugin_id,account_created_at,path,identity_json,0,0
        FROM managed_stage_publication",[JOURNAL])
}
fn retain(conn:&Connection)->rusqlite::Result<usize> {retain_values(conn,&VALUES)}
fn retain_values(conn:&Connection,values:&[&str;14])->rusqlite::Result<usize> {
    conn.execute(&format!("INSERT INTO managed_ready_retained({COLUMNS}) SELECT {} FROM managed_ready_retirement",values.join(",")),[])
}
fn phase(conn:&Connection,target:&str) {
    for next in ["intent","marked","bytes_absent","stage_absent"] {
        conn.execute("UPDATE managed_ready_retirement SET phase=?1",[next]).unwrap();if next==target {break;}
    }
}
fn path_write(conn:&Connection)->rusqlite::Result<usize> {
    conn.execute("UPDATE message SET media_json='{\"kind\":\"document\",\"path\":\"/outside/ordinary\"}' WHERE id=1",[])
}
fn count(conn:&Connection,table:&str)->i64 {conn.query_row(&format!("SELECT count(*) FROM {table}"),[],|r|r.get(0)).unwrap()}
fn source(conn:&Connection,stage:&str,client:&str,path:&str)->rusqlite::Result<usize> {
    conn.execute("INSERT INTO managed_source(stage_id,client_id,account_id,plugin_id,account_created_at,
        chat_id,path,fingerprint_json,intent_json,created_at,updated_at)
        VALUES(?1,?2,'owner','fixture',0,'chat',?3,'{}','{}',0,0)",params![stage,client,path])
}

#[test]
fn retained_metadata_requires_exact_current_journal_birth_owner_and_known_phase() {
    let db=Db::open_in_memory().unwrap();let conn=db.conn();seed(conn);
    assert_eq!(retain(conn).unwrap(),0);journal(conn).unwrap();
    for (index,wrong) in [(0,"'ffffffffffffffffffffffffffffffff'"),(1,"'ffffffffffffffffffffffffffffffff'"),
        (2,"'ffffffffffffffffffffffffffffffff'"),(3,"'ffffffffffffffffffffffffffffffff'"),(4,"'foreign'"),
        (5,"'foreign'"),(6,"1"),(7,"'/outside/foreign'"),(8,"2"),(9,"'{}'"),(10,"'stage_absent'"),(11,"1"),(12,"1"),(13,"-1")] {
        let mut values=VALUES;values[index]=wrong;assert!(retain_values(conn,&values).is_err(),"column {index}");
        assert_eq!(count(conn,"managed_ready_retained"),0);
    }
    retain(conn).unwrap();
    assert!(conn.execute("UPDATE managed_ready_retained SET retained_at=retained_at",[]).is_err());
    assert!(conn.execute("DELETE FROM managed_ready_retained",[]).is_err());
    assert!(conn.execute("UPDATE managed_ready_retirement SET phase='marked'",[]).is_err());
    assert!(path_write(conn).is_err(),"retained plus live journal still fences all path writes");
    assert_eq!(count(conn,"managed_ready_retirement"),1);
}

#[test]
fn every_retained_phase_allows_unrelated_ingest_only_after_atomic_negative_handoff() {
    for target in ["intent","marked","bytes_absent","stage_absent"] {
        let db=Db::open_in_memory().unwrap();let conn=db.conn();seed(conn);journal(conn).unwrap();phase(conn,target);
        let tx=db.transaction().unwrap();retain(&tx).unwrap();
        assert!(path_write(&tx).is_err());
        tx.execute("DELETE FROM managed_ready_retirement",[]).unwrap();tx.commit().unwrap();
        path_write(conn).unwrap();
        // Ambiguous ordinary payloads remain retained blockers, not dropped
        // because an unrelated failed physical operation once held a journal.
        conn.execute("UPDATE message SET media_json='{' WHERE id=1",[]).unwrap();
        assert!(ch_db::managed_reference_coverage(conn).unwrap().blocked);
        for (stage,client,path) in [(STAGE,"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","/outside/other"),
            ("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",CLIENT,"/outside/other"),
            ("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",PATH)] {
            assert!(source(conn,stage,client,path).is_err());
        }
        assert!(journal(conn).is_err(),"retained metadata cannot restart unlink");
        let stored:String=conn.query_row("SELECT last_phase FROM managed_ready_retained",[],|r|r.get(0)).unwrap();assert_eq!(stored,target);
        assert_eq!(count(conn,"managed_ready_receipt"),0);assert_eq!(count(conn,"managed_stage_publication"),1);
        assert_eq!(count(conn,"managed_source"),0);assert!(db.integrity_ok().unwrap());
    }
}

#[test]
fn retained_stage_absent_hint_can_never_become_a_success_receipt_or_source_link() {
    let db=Db::open_in_memory().unwrap();let conn=db.conn();seed(conn);journal(conn).unwrap();phase(conn,"stage_absent");retain(conn).unwrap();
    assert!(conn.execute("INSERT INTO managed_ready_receipt(stage_id,birth_nonce,retirement_nonce,client_id,
        account_id,plugin_id,account_created_at,path,byte_sha256,identity_digest,created_at,settled_at)
        VALUES(?1,?2,?3,?4,'owner','fixture',0,?5,?6,?7,0,0)",
        params![STAGE,BIRTH,JOURNAL,CLIENT,PATH,"a".repeat(64),"b".repeat(64)]).is_err());
    conn.execute("DELETE FROM managed_ready_retirement",[]).unwrap();
    source(conn,"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","/outside/source").unwrap();
    let id=conn.last_insert_rowid();
    assert!(conn.execute("UPDATE managed_stage_publication SET source_id=?1",[id]).is_err());
    assert!(conn.execute("INSERT INTO managed_stage_publication(stage_id,nonce,client_id,account_id,plugin_id,
        account_created_at,path,identity_json,created_at) VALUES(?1,?2,?3,'owner','fixture',0,'/outside/new','{}',0)",
        params!["cccccccccccccccccccccccccccccccc",BIRTH,"dddddddddddddddddddddddddddddddd"]).is_err());
    assert_eq!(count(conn,"managed_ready_receipt"),0);assert_eq!(count(conn,"managed_ready_retained"),1);
}

#[test]
fn rolled_back_handoff_preserves_the_original_fence_and_known_uncertainty() {
    let db=Db::open_in_memory().unwrap();let conn=db.conn();seed(conn);journal(conn).unwrap();
    let tx=db.transaction().unwrap();retain(&tx).unwrap();tx.execute("DELETE FROM managed_ready_retirement",[]).unwrap();tx.rollback().unwrap();
    assert_eq!(count(conn,"managed_ready_retained"),0);assert_eq!(count(conn,"managed_ready_retirement"),1);assert!(path_write(conn).is_err());
    let tx=db.transaction().unwrap();retain(&tx).unwrap();tx.execute("DELETE FROM managed_ready_retirement",[]).unwrap();tx.commit().unwrap();
    assert_eq!(count(conn,"managed_ready_retained"),1);assert_eq!(count(conn,"managed_ready_retirement"),0);path_write(conn).unwrap();
}

#[test]
fn retained_upgrade_reapply_reopen_cascade_and_failed_migration_preserve_metadata() {
    let temp=tempfile::tempdir().unwrap();let path=temp.path().join("hub.db");
    let db=Db::open_unmigrated(&path).unwrap();db.migrate_to(8).unwrap();seed(db.conn());journal(db.conn()).unwrap();
    db.migrate_to(9).unwrap();retain(db.conn()).unwrap();db.conn().execute("DELETE FROM managed_ready_retirement",[]).unwrap();
    let sql=migrations::MIGRATIONS.iter().find(|m|m.version==9).unwrap().sql;
    db.conn().execute_batch(sql).unwrap();db.conn().execute_batch(sql).unwrap();drop(db);
    let db=Db::open(&path).unwrap();assert_eq!(db.schema_version().unwrap(),migrations::LATEST);assert_eq!(count(db.conn(),"managed_ready_retained"),1);
    assert!(db.conn().execute("DELETE FROM managed_stage_publication",[]).is_err());
    db.conn().execute("DELETE FROM account WHERE account_id='owner'",[]).unwrap();
    assert_eq!(count(db.conn(),"managed_ready_retained"),0);assert_eq!(count(db.conn(),"managed_stage_publication"),0);assert!(db.integrity_ok().unwrap());
    let bad=Db::open_unmigrated(temp.path().join("bad.db")).unwrap();bad.migrate_to(8).unwrap();seed(bad.conn());
    bad.conn().execute("CREATE TABLE managed_ready_retained(deliberate_collision TEXT)",[]).unwrap();
    assert!(bad.migrate_to(9).is_err());assert_eq!(bad.schema_version().unwrap(),8);
    assert_eq!(count(bad.conn(),"managed_stage_publication"),1);
    assert_eq!(bad.conn().query_row("SELECT count(*) FROM sqlite_master WHERE name='managed_ready_retained_lineage'",[],|r|r.get::<_,i64>(0)).unwrap(),0);
}
