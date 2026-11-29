use super::*;
use crate::host::MemorySecretStore;
use std::sync::{Condvar,atomic::{AtomicUsize,Ordering}};
use std::time::Duration;
use tokio::sync::oneshot;

const PAYLOAD:&str="{\n  \"kind\":\"document\", \"path\":\"/tmp/reference-backfill-fixture.bin\", \"vendor\":{\"literal\":\"keep\"}\n}";
fn seed(root:&Path,count:usize,payload:&str) {
    let db=Db::open(root.join(DB_FILE)).unwrap();
    db.conn().execute("INSERT INTO plugin(plugin_id,name,first_seen_at,last_seen_at) VALUES('fixture','Fixture',1,1)",[]).unwrap();
    ch_db::create_account(db.conn(),"owner","fixture",None,&Default::default()).unwrap();
    db.conn().execute("UPDATE account SET enabled=0 WHERE account_id='owner'",[]).unwrap();
    let conversation=ch_db::insert_conversation(db.conn(),&ch_db::ConversationRow {
        account_id:"owner".into(),chat_id:"chat".into(),kind:"group".into(),..Default::default()
    }).unwrap();
    for n in 0..count {
        let id=ch_db::insert_message(db.conn(),&ch_db::MessageRow {conversation_id:conversation,
            message_id:format!("old-{n}"),direction:"in".into(),sent_at:1,..Default::default()}).unwrap();
        db.conn().execute("UPDATE message SET media_json=?1 WHERE id=?2",rusqlite::params![payload,id]).unwrap();
    }
    // Actual historical content without extracted rows, as after schema upgrade.
    db.conn().execute("DELETE FROM managed_ref_row",[]).unwrap();
    assert_eq!(db.conn().query_row("SELECT count(*) FROM managed_ref",[],|r|r.get::<_,i64>(0)).unwrap(),0);
}
async fn open(root:&Path)->Core {
    let mut config=CoreConfig::new(root,Arc::new(MemorySecretStore::new()));config.autostart=false;
    Core::open(config).await.unwrap()
}
struct Release(Arc<(Mutex<bool>,Condvar)>);
impl Release {
    fn release(&self) {*self.0.0.lock().unwrap()=true;self.0.1.notify_all();}
}
impl Drop for Release {fn drop(&mut self) {self.release();}}
fn pause(core:&Core)->(Release,oneshot::Receiver<(usize,usize)>,Arc<AtomicUsize>) {
    let gate=Arc::new((Mutex::new(false),Condvar::new()));let release=Release(gate.clone());
    let count=Arc::new(AtomicUsize::new(0));let observed=count.clone();
    let (send,reached)=oneshot::channel();let send=Mutex::new(Some(send));
    core.reference_backfill.checkpoint(Arc::new(move|step| {
        let step=step.as_ref().unwrap();assert!(step.rows<=128 && step.bytes<=1_048_576);
        let first=observed.fetch_add(1,Ordering::SeqCst)==0;
        if first {
            let _=send.lock().unwrap().take().unwrap().send((step.rows,step.bytes));
            let mut open=gate.0.lock().unwrap();while !*open {open=gate.1.wait(open).unwrap();}
        }
    }));
    (release,reached,count)
}

// Current-thread execution installs the per-instance hold before the background
// task first polls; the actual DB callback itself runs on its owned blocking worker.
#[tokio::test]
async fn initial_backfill_is_bounded_and_preserves_historical_payload_without_a_global_row_cap() {
    let temp=tempfile::tempdir().unwrap();seed(temp.path(),300,PAYLOAD);
    let core=open(temp.path()).await;
    let queue=core.ingest().reference_queue();let exclusive=queue.exclusive_for_test().await;
    let (release,reached,count)=pause(&core);
    tokio::time::timeout(Duration::from_secs(5),async {
        while queue.waiting_for_test()==0 {tokio::task::yield_now().await;}
    }).await.unwrap();
    assert_eq!(core.open_db().unwrap().conn().query_row("SELECT count(*) FROM managed_ref WHERE consumer_kind='message'",[],|r|r.get::<_,i64>(0)).unwrap(),0);
    drop(exclusive);
    let (rows,bytes)=tokio::time::timeout(Duration::from_secs(5),reached).await.unwrap().unwrap();
    assert_eq!(rows,128);assert!(bytes<=1_048_576);
    let db=core.open_db().unwrap();
    assert_eq!(db.conn().query_row("SELECT count(*) FROM managed_ref WHERE consumer_kind='message'",[],|r|r.get::<_,i64>(0)).unwrap(),128);
    assert!(!ch_db::managed_reference_coverage(db.conn()).unwrap().complete);
    release.release();tokio::time::timeout(Duration::from_secs(5),core.reference_backfill.drain()).await.unwrap();
    assert!(count.load(Ordering::SeqCst)>=3);
    let coverage=ch_db::managed_reference_coverage(db.conn()).unwrap();
    assert!(coverage.complete && !coverage.dirty && !coverage.blocked);
    assert_eq!(db.conn().query_row("SELECT count(*) FROM managed_ref WHERE consumer_kind='message'",[],|r|r.get::<_,i64>(0)).unwrap(),300);
    assert_eq!(db.conn().query_row("SELECT count(*) FROM message WHERE media_json=?1",[PAYLOAD],|r|r.get::<_,i64>(0)).unwrap(),300);
    assert_eq!(db.conn().query_row("SELECT count(*) FROM managed_source",[],|r|r.get::<_,i64>(0)).unwrap(),0);
    core.shutdown().await;
}

#[tokio::test]
async fn closing_and_lost_drain_waiter_do_not_abandon_the_accepted_real_page() {
    let temp=tempfile::tempdir().unwrap();seed(temp.path(),300,PAYLOAD);
    let core=Arc::new(open(temp.path()).await);let (release,reached,count)=pause(&core);
    tokio::time::timeout(Duration::from_secs(5),reached).await.unwrap().unwrap();
    let close=core.clone();let shutdown=tokio::spawn(async move {close.shutdown().await;});
    tokio::time::timeout(Duration::from_secs(5),async {
        while core.ingest().with_metadata(||()).await.is_ok() {tokio::task::yield_now().await;}
    }).await.unwrap();
    let one=core.clone();let first=tokio::spawn(async move {one.reference_backfill.drain().await;});
    tokio::task::yield_now().await;first.abort();let _=first.await;
    let two=core.clone();let mut second=tokio::spawn(async move {two.reference_backfill.drain().await;});
    assert!(tokio::time::timeout(Duration::from_millis(30),&mut second).await.is_err());
    assert!(!shutdown.is_finished());
    release.release();tokio::time::timeout(Duration::from_secs(5),second).await.unwrap().unwrap();
    tokio::time::timeout(Duration::from_secs(5),shutdown).await.unwrap().unwrap();
    assert_eq!(count.load(Ordering::SeqCst),1,"stop never admits a second page");
    assert!(core.ingest().with_ingest(|_|()).await.is_err());
    let db=core.open_db().unwrap();assert!(!ch_db::managed_reference_coverage(db.conn()).unwrap().complete);
    assert_eq!(db.conn().query_row("SELECT count(*) FROM managed_ref WHERE consumer_kind='message'",[],|r|r.get::<_,i64>(0)).unwrap(),128);
}

#[tokio::test]
async fn malformed_markers_stop_without_repair_or_spin_and_blocked_payload_stays_blocked() {
    for mode in ["missing","format","blocked"] {
        let temp=tempfile::tempdir().unwrap();
        let payload=if mode=="blocked" {"{\"kind\":\"document\",\"path\":7}"} else {PAYLOAD};
        seed(temp.path(),1,payload);
        let db=Db::open(temp.path().join(DB_FILE)).unwrap();
        match mode {
            "missing"=>{db.conn().execute("DELETE FROM managed_ref_coverage WHERE consumer_kind='message'",[]).unwrap();},
            "format"=>{db.conn().execute_batch("PRAGMA ignore_check_constraints=ON; UPDATE managed_ref_coverage SET format_version=2,complete=1 WHERE consumer_kind='message'; PRAGMA ignore_check_constraints=OFF").unwrap();},
            _=>{},
        }
        let core=open(temp.path()).await;
        let count=Arc::new(AtomicUsize::new(0));let observed=count.clone();
        core.reference_backfill.checkpoint(Arc::new(move|_| {observed.fetch_add(1,Ordering::SeqCst);}));
        tokio::time::timeout(Duration::from_secs(5),core.reference_backfill.drain()).await.unwrap();
        assert!((1..=3).contains(&count.load(Ordering::SeqCst)),"{mode}");
        let coverage=ch_db::managed_reference_coverage(db.conn()).unwrap();
        if mode=="blocked" {assert!(coverage.complete && coverage.blocked && !coverage.dirty);}
        else {assert!(!coverage.complete);}
        assert_eq!(db.conn().query_row("SELECT media_json FROM message",[],|r|r.get::<_,String>(0)).unwrap(),payload);
        core.shutdown().await;
    }
}
