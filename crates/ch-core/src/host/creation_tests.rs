//! Cloud-only isolated subprocess and real Core writer regressions. Source only
//! locally: no real account, SDK/native imports, network, messages or outbox.
use super::*;
use crate::{host::MemorySecretStore,runtime::{Core,CoreConfig,NewAccount},group_creation::CreatedGroupRow};
use serde_json::json;
use std::{fs,sync::atomic::AtomicUsize};

struct Fixture {dir:tempfile::TempDir,core:Arc<Core>}
impl Fixture {
    async fn new(mode:&str)->Self {
        let dir=tempfile::tempdir().unwrap();let plugin=dir.path().join("plugins/fixture");fs::create_dir_all(&plugin).unwrap();
        fs::write(plugin.join("peer.py"),include_bytes!("../../tests/fixtures/group_creation.py")).unwrap();
        fs::write(plugin.join("plugin.json"),json!({"id":"fixture","name":"Synthetic","version":"0.0.1","api_version":"1.9.0","entry":["python3","-I","./peer.py"],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
        let mut config=CoreConfig::new(dir.path(),Arc::new(MemorySecretStore::new()));config.autostart=false;config.host.plugin_log_dir=None;
        config.host.timeout_scale=0.1;config.host.shutdown_grace=Duration::from_millis(100);config.host.exit_grace=Duration::from_millis(100);
        config.host.env.insert("CH_TEST_CREATE_MODE".into(),mode.into());config.host.env.insert("CH_TEST_CREATE_LOG".into(),dir.path().join("events.jsonl").to_string_lossy().into_owned());
        let core=Arc::new(Core::open(config).await.unwrap());core.accounts().add(NewAccount::new("fixture").id("owner").no_start()).await.unwrap();core.accounts().start("owner").await.unwrap();
        tokio::time::timeout(Duration::from_secs(3),async {loop {
            let storage=core.accounts().storage_observation_for("owner").await.unwrap();
            if storage.owner().me_user_id.as_deref()==Some("1") {break;}
            tokio::task::yield_now().await;
        }}).await.unwrap();
        Self {dir,core}
    }
    async fn origin(&self)->CreationOrigin {self.core.host().capture_group_creation_origin(self.core.accounts().storage_observation_for("owner").await.unwrap()).await.unwrap()}
    async fn review(&self)->CreationReview {self.core.host().preview_group_creation(&self.origin().await,intent(),CancellationToken::new(),Arc::new(()),deadline()).await.unwrap()}
    async fn ack(&self)->CreationAck {self.ack_with(Arc::new(())).await}
    async fn ack_with(&self,actual:CreationWorkOwner)->CreationAck {match self.core.host().create_original_group(self.review().await,CancellationToken::new(),actual,deadline()).await.unwrap() {CreationOutcome::Acknowledged(v)=>v,_=>panic!("expected ACK")}}
    async fn observed(&self)->NewGroupObservation {self.core.host().read_created_group(self.ack().await,CancellationToken::new(),Arc::new(())).await.unwrap()}
    fn count(&self,method:&str)->usize {fs::read_to_string(self.dir.path().join("events.jsonl")).unwrap_or_default().lines().filter_map(|line|serde_json::from_str::<Value>(line).ok()).filter(|v|v["method"]==method).count()}
    async fn barrier(&self,action:&str) {self.core.host().call_raw("fixture","chats.get",json!({"account_id":"owner","chat_id":"-42","fixture_response":action}),None).await.unwrap();}
    async fn no_messages(&self) {self.core.ingest().with_ingest(|ing| {
        for table in ["message","message_version","outbox","member","draft"] {let count:i64=ing.db().conn().query_row(&format!("SELECT count(*) FROM {table}"),[],|r|r.get(0)).unwrap();assert_eq!(count,0,"{table}");}
    }).await.unwrap();}
}
fn deadline()->Instant {Instant::now()+Duration::from_secs(60)}
fn intent()->GroupPreviewCreateParams {GroupPreviewCreateParams {account_id:"owner".into(),title:"Synthetic".into(),user_id:"2".into()}}
async fn until(f:impl Fn()->bool) {tokio::time::timeout(Duration::from_secs(3),async {while !f() {tokio::task::yield_now().await;}}).await.unwrap();}
struct Actual(Arc<AtomicUsize>);
impl Drop for Actual {fn drop(&mut self) {self.0.fetch_add(1,Ordering::SeqCst);}}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn original_supported_choices_preview_ack_and_owned_absence_insert_only() {
    let f=Fixture::new("valid").await;let origin=f.origin().await;
    let choices=f.core.host().read_group_creation_choices(&origin,CancellationToken::new(),Arc::new(()),deadline()).await.unwrap();
    assert_eq!(choices.len(),1);assert_eq!(choices[0].user_id,"2");assert_eq!(choices[0].label,"Synthetic Person");
    let observed=f.observed().await;assert_eq!(observed.chat_id(),"-42");
    let mut changes=f.core.bus().subscribe();
    let row=f.core.ingest_created_group(observed,Arc::new(||true)).await.unwrap();
    assert_eq!(row.account_id(),"owner");assert_eq!(row.chat_id(),"-42");assert!(f.core.created_group_row_is_current(&row).await.unwrap());
    // Host lifecycle events may already be queued; require the actual creation
    // effect within the same bound, rather than assuming it is the next event.
    let applied=tokio::time::timeout(Duration::from_secs(3),async {
        loop {
            if let crate::runtime::CoreChange::Local {service:"group_creation",applied}=changes.recv().await.unwrap() {break applied;}
        }
    }).await.unwrap();
    assert_eq!(applied.account_id,"owner");assert_eq!(applied.event,"local.group_created");
    assert_eq!(applied.changes.len(),1);
    assert!(matches!(&applied.changes[0],crate::ingest::Change::ConversationUpserted {chat_id,created:true} if chat_id=="-42"));
    assert_eq!(f.count("group.create"),1);assert_eq!(f.count("chats.get"),1);f.no_messages().await;f.core.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn only_actual_original_refusal_mints_private_settled_evidence() {
    let f=Fixture::new("refusal").await;
    let drops=Arc::new(AtomicUsize::new(0));let actual=Arc::new(Actual(drops.clone()));
    let outcome=f.core.host().create_original_group(f.review().await,CancellationToken::new(),actual,deadline()).await.unwrap();
    let CreationOutcome::Refused(refused)=outcome else {panic!("expected private refusal")};
    assert_eq!(refused.basis(),"not_dispatched");assert_eq!(refused.origin().account_id(),"owner");assert_eq!(drops.load(Ordering::SeqCst),0);
    drop(refused);until(||drops.load(Ordering::SeqCst)==1).await;f.no_messages().await;f.core.shutdown().await;
    let generic=Fixture::new("generic_error").await;let drops=Arc::new(AtomicUsize::new(0));
    let result=generic.core.host().create_original_group(generic.review().await,CancellationToken::new(),Arc::new(Actual(drops.clone())),deadline()).await;
    let Err(HostError::Rpc(error))=result else {panic!("coherent generic error must stay generic, never private Refused or ACK")};
    assert_eq!(error.code,-32602);let data=error.data.unwrap();assert_eq!(data.code,ErrorCode::InvalidParams);
    assert!(data.group_create_detail().is_none());assert_eq!(data.extra.get("fixture_extra"),Some(&json!({"nested":[1,true,null,{"safe":"value"}]})));
    until(||drops.load(Ordering::SeqCst)==1).await;generic.no_messages().await;generic.core.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn live_and_late_malformed_refusal_never_settle_actual_work_or_upgrade_unknown() {
    for mode in ["malformed_duplicate","malformed_message","malformed_extra","malformed_float","malformed_id","malformed_pair","malformed_method","malformed_success"] {
        for process_exit in [false,true] {
            let f=Fixture::new(mode).await;let review=f.review().await;let drops=Arc::new(AtomicUsize::new(0));let actual=Arc::new(Actual(drops.clone()));let core=f.core.clone();
            let caller=tokio::spawn(async move {core.host().create_original_group(review,CancellationToken::new(),actual,deadline()).await});
            until(||f.count("group.create")==1).await;
            f.barrier("foreign").await;assert_eq!(drops.load(Ordering::SeqCst),0);
            f.barrier("invalid").await;assert!(caller.await.unwrap().is_err());assert_eq!(drops.load(Ordering::SeqCst),0);
            f.barrier("invalid").await;assert_eq!(drops.load(Ordering::SeqCst),0);
            if process_exit {f.core.host().restart_plugin("fixture").await.unwrap();} else {f.barrier("valid").await;}
            until(||drops.load(Ordering::SeqCst)==1).await;assert_eq!(f.count("group.create"),1);f.no_messages().await;f.core.shutdown().await;
        }
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn caller_loss_during_each_actual_read_or_write_keeps_original_work_until_process_drain() {
    for (mode,method) in [("hold_choices","contacts.list"),("hold_preview","group.preview_create"),("hold","group.create"),("hold_get","chats.get")] {
        let f=Fixture::new(mode).await;let origin=f.origin().await;let drops=Arc::new(AtomicUsize::new(0));let actual=Arc::new(Actual(drops.clone()));
        let review=if method=="group.create" {Some(f.review().await)} else {None};
        let ack=if method=="chats.get" {Some(f.ack().await)} else {None};let core=f.core.clone();
        let caller=tokio::spawn(async move {
            match method {
                "contacts.list"=>{let _=core.host().read_group_creation_choices(&origin,CancellationToken::new(),actual,deadline()).await;},
                "group.preview_create"=>{let _=core.host().preview_group_creation(&origin,intent(),CancellationToken::new(),actual,deadline()).await;},
                "group.create"=>{let _=core.host().create_original_group(review.unwrap(),CancellationToken::new(),actual,deadline()).await;},
                _=>{let _=core.host().read_created_group(ack.unwrap(),CancellationToken::new(),actual).await;},
            }
        });
        until(||f.count(method)==1).await;caller.abort();let _=caller.await;assert_eq!(drops.load(Ordering::SeqCst),0);
        f.core.host().restart_plugin("fixture").await.unwrap();until(||drops.load(Ordering::SeqCst)==1).await;f.no_messages().await;f.core.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn original_handshake_and_storage_run_cannot_be_replaced() {
    for mode in ["old","truthy"] {
        let f=Fixture::new(mode).await;assert!(f.core.host().capture_group_creation_origin(f.core.accounts().storage_observation_for("owner").await.unwrap()).await.is_err());assert_eq!(f.count("group.create"),0);f.core.shutdown().await;
    }
    let f=Fixture::new("valid").await;let origin=f.origin().await;f.core.host().restart_plugin("fixture").await.unwrap();
    assert!(f.core.host().preview_group_creation(&origin,intent(),CancellationToken::new(),Arc::new(()),deadline()).await.is_err());assert_eq!(f.count("group.preview_create"),0);f.core.shutdown().await;
}

async fn stored(f:&Fixture)->ch_db::types::ConversationRow {f.core.ingest().with_ingest(|ing|ch_db::get_conversation(ing.db().conn(),"owner","-42").unwrap().unwrap()).await.unwrap()}
async fn insert(f:&Fixture)->CreatedGroupRow {f.core.ingest_created_group(f.observed().await,Arc::new(||true)).await.unwrap()}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn collision_independent_sync_row_replacement_and_account_replacement_never_adopt() {
    let f=Fixture::new("valid").await;let observed=f.observed().await;
    f.core.ingest().with_ingest(|ing| {
        let row=ch_db::types::ConversationRow {account_id:"owner".into(),chat_id:"-42".into(),title:Some("Independent".into()),kind:"group".into(),..Default::default()};
        ch_db::insert_conversation(ing.db().conn(),&row).unwrap();
    }).await.unwrap();
    assert!(f.core.ingest_created_group(observed,Arc::new(||true)).await.is_err());assert_eq!(stored(&f).await.title.as_deref(),Some("Independent"));f.no_messages().await;f.core.shutdown().await;
    let f=Fixture::new("valid").await;let row=insert(&f).await;
    f.core.ingest().with_ingest(|ing| {let mut replacement=ch_db::get_conversation(ing.db().conn(),"owner","-42").unwrap().unwrap();
        ing.db().conn().execute("DELETE FROM conversation WHERE id=?1",[replacement.id]).unwrap();replacement.id=0;replacement.created_at+=1;ch_db::insert_conversation(ing.db().conn(),&replacement).unwrap();}).await.unwrap();
    assert!(!f.core.created_group_row_is_current(&row).await.unwrap());f.core.shutdown().await;
    let f=Fixture::new("valid").await;let observed=f.observed().await;
    f.core.ingest().with_ingest(|ing| {ing.db().conn().execute("UPDATE account SET created_at=created_at+1 WHERE account_id='owner'",[]).unwrap();}).await.unwrap();
    assert!(f.core.ingest_created_group(observed,Arc::new(||true)).await.is_err());f.core.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn writer_error_and_last_veto_roll_back_without_side_effects() {
    for veto in [false,true] {
        let f=Fixture::new("valid").await;let observed=f.observed().await;
        if !veto {f.core.ingest().with_ingest(|ing|ing.db().conn().execute_batch("CREATE TRIGGER reject_created BEFORE INSERT ON conversation BEGIN SELECT RAISE(ABORT,'synthetic writer failure'); END").unwrap()).await.unwrap();}
        let hits=Arc::new(AtomicUsize::new(0));let check=hits.clone();
        let result=f.core.ingest_created_group(observed,Arc::new(move||!veto || check.fetch_add(1,Ordering::SeqCst)<3)).await;
        assert!(result.is_err());assert!(f.core.ingest().with_ingest(|ing|ch_db::get_conversation(ing.db().conn(),"owner","-42").unwrap().is_none()).await.unwrap());f.no_messages().await;f.core.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn lost_ingestion_caller_keeps_same_actual_worker_thread_and_storage_owners() {
    let f=Fixture::new("valid").await;let drops=Arc::new(AtomicUsize::new(0));
    let ack=f.ack_with(Arc::new(Actual(drops.clone()))).await;
    let observed=f.core.host().read_created_group(ack,CancellationToken::new(),Arc::new(())).await.unwrap();
    let (entered_tx,entered_rx)=tokio::sync::oneshot::channel();let entered=Arc::new(Mutex::new(Some(entered_tx)));
    let (release_tx,release_rx)=std::sync::mpsc::channel();let release=Arc::new(Mutex::new(release_rx));let hits=Arc::new(AtomicUsize::new(0));
    let core=f.core.clone();let caller=tokio::spawn(async move {core.ingest_created_group(observed,Arc::new(move|| {
        if hits.fetch_add(1,Ordering::SeqCst)==2 {if let Some(tx)=entered.lock().unwrap().take() {let _=tx.send(());}release.lock().unwrap().recv().unwrap();}true
    })).await});
    entered_rx.await.unwrap();caller.abort();let _=caller.await;assert_eq!(drops.load(Ordering::SeqCst),0);
    f.core.host().restart_plugin("fixture").await.unwrap();
    assert_eq!(drops.load(Ordering::SeqCst),0,"original process exit cannot settle a still-running counted DB worker");
    release_tx.send(()).unwrap();until(||drops.load(Ordering::SeqCst)==1).await;
    assert!(f.core.ingest().with_ingest(|ing|ch_db::get_conversation(ing.db().conn(),"owner","-42").unwrap().is_none()).await.unwrap());f.no_messages().await;f.core.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn original_deadline_timeout_retains_actual_owner_until_valid_late_completion() {
    let f=Fixture::new("hold").await;let mut review=f.review().await;
    review.deadline=Instant::now()+Duration::from_millis(100);
    let drops=Arc::new(AtomicUsize::new(0));let actual=Arc::new(Actual(drops.clone()));
    let result=f.core.host().create_original_group(review,CancellationToken::new(),actual,deadline()).await;
    assert!(result.is_err());assert_eq!(f.count("group.create"),1);assert_eq!(drops.load(Ordering::SeqCst),0);
    f.barrier("valid").await;until(||drops.load(Ordering::SeqCst)==1).await;
    assert_eq!(f.count("group.create"),1);f.no_messages().await;f.core.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn human_review_holds_metadata_only_and_cannot_reacquire_replacement_owner() {
    let f=Fixture::new("valid").await;let origin=f.origin().await;let drops=Arc::new(AtomicUsize::new(0));
    let review=f.core.host().preview_group_creation(&origin,intent(),CancellationToken::new(),Arc::new(Actual(drops.clone())),deadline()).await.unwrap();
    until(||drops.load(Ordering::SeqCst)==1).await;
    // A genuine account storage writer can acquire while review is open.
    f.core.accounts().set_enabled("owner",false).await.unwrap();
    assert!(f.core.host().create_original_group(review,CancellationToken::new(),Arc::new(()),deadline()).await.is_err());
    assert_eq!(f.count("group.create"),0);f.core.shutdown().await;
}

#[test]
fn full_contact_list_is_bounded_validated_before_safe_projection() {
    let raw=json!({"contacts":[{"id":"2","display_name":"Synthetic Person","is_contact":true,"is_bot":false,"is_deleted":false,"phone":"synthetic-private","ext":{"hash":"synthetic-private"}}]});
    let candidates=choices(&serde_json::to_vec(&raw).unwrap(),"1").unwrap();assert_eq!(candidates.len(),1);
    for value in [json!({"contacts":[{"id":"2","is_bot":true},{"id":"bad","is_contact":false}]}),json!({"contacts":[{"id":"2"},{"id":"2"}]}),json!({"contacts":[],"next_cursor":"more"})] {assert!(choices(&serde_json::to_vec(&value).unwrap(),"1").is_none());}
    assert!(choices(&serde_json::to_vec(&json!({"contacts":vec![json!({"id":"2"});257]})).unwrap(),"1").is_none());
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn genuine_allowlisted_rejection_keeps_basis_and_targeted_drift_never_ingests() {
    let f=Fixture::new("rejected").await;
    match f.core.host().create_original_group(f.review().await,CancellationToken::new(),Arc::new(()),deadline()).await.unwrap() {
        CreationOutcome::Refused(value)=>assert_eq!(value.basis(),"telegram_rejected"),_=>panic!("expected private refusal"),
    }
    f.core.shutdown().await;
    for mode in ["wrong_title","wrong_ttl","wrong_members","wrong_kind"] {
        let f=Fixture::new(mode).await;let ack=f.ack().await;
        assert!(f.core.host().read_created_group(ack,CancellationToken::new(),Arc::new(())).await.is_err());
        assert!(f.core.ingest().with_ingest(|ing|ch_db::get_conversation(ing.db().conn(),"owner","-42").unwrap().is_none()).await.unwrap());
        f.no_messages().await;f.core.shutdown().await;
    }
}


#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn malformed_generic_errors_keep_same_record_and_actual_owner_live_and_draining() {
    // These frames deliberately have NO group_create detail. Existing closed
    // refusal syntax cannot conceal a generic settlement admission regression.
    for variant in ["pair","missing_data","null_data","string_data","array_data","missing_data_code","null_data_code","number_data_code","bool_data_code","object_data_code","unknown_data_code","fractional_code","string_code","missing_code","missing_message","null_message"] {
        for process_exit in [false,true] {
            let f=Fixture::new(&format!("malformed_generic_{variant}")).await;let review=f.review().await;
            let conn=review.origin.connection.upgrade().unwrap();let drops=Arc::new(AtomicUsize::new(0));
            let actual=Arc::new(Actual(drops.clone()));let weak=Arc::downgrade(&actual);let core=f.core.clone();
            let caller=tokio::spawn(async move {core.host().create_original_group(review,CancellationToken::new(),actual,deadline()).await});
            until(||f.count("group.create")==1).await;
            let (id,original)={let records=conn.creations();let (id,record)=records.iter().find(|(_,r)|r.method=="group.create").unwrap();(*id,record.clone())};
            let retained=|| {
                let same=conn.creations().get(&id).cloned().expect("original work must remain draining");
                assert!(Arc::ptr_eq(&same,&original));assert_eq!(drops.load(Ordering::SeqCst),0);
                let expected:CreationWorkOwner=weak.upgrade().unwrap();let work=same.lock();
                assert!(work.input.is_some());assert!(Arc::ptr_eq(work.actual.as_ref().unwrap(),&expected));
            };
            assert!(conn.pending().contains_key(&id));f.barrier("invalid").await;
            assert!(caller.await.unwrap().is_err(),"{variant}: malformed live generic error cannot be adopted");
            assert!(!conn.pending().contains_key(&id));retained();
            // Same original malformed frame now targets the retained late path.
            f.barrier("invalid").await;retained();
            if process_exit {f.core.host().restart_plugin("fixture").await.unwrap();} else {f.barrier("generic").await;}
            // The error closure may drop Actual before finish removes the record.
            // Observe both cleanup facts within the same existing bounded wait.
            until(||drops.load(Ordering::SeqCst)==1 && !conn.creations().contains_key(&id)).await;
            assert!(!conn.creations().contains_key(&id));
            assert!(original.lock().input.is_none());assert_eq!(f.count("group.create"),1);
            assert!(f.core.ingest().with_ingest(|ing|ch_db::get_conversation(ing.db().conn(),"owner","-42").unwrap().is_none()).await.unwrap());
            f.no_messages().await;f.core.shutdown().await;
        }
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn generic_code_pair_cannot_settle_already_timed_out_original_record() {
    let f=Fixture::new("malformed_generic_pair").await;let mut review=f.review().await;
    let conn=review.origin.connection.upgrade().unwrap();review.deadline=Instant::now()+Duration::from_millis(100);
    let drops=Arc::new(AtomicUsize::new(0));let actual=Arc::new(Actual(drops.clone()));let core=f.core.clone();
    let caller=tokio::spawn(async move {core.host().create_original_group(review,CancellationToken::new(),actual,deadline()).await});
    until(||f.count("group.create")==1).await;
    let (id,original)={let records=conn.creations();let (id,record)=records.iter().find(|(_,r)|r.method=="group.create").unwrap();(*id,record.clone())};
    assert!(caller.await.unwrap().is_err());assert!(!conn.pending().contains_key(&id));assert_eq!(drops.load(Ordering::SeqCst),0);
    f.barrier("invalid").await;
    assert!(Arc::ptr_eq(conn.creations().get(&id).unwrap(),&original));assert_eq!(drops.load(Ordering::SeqCst),0);assert!(original.lock().input.is_some());
    f.barrier("generic").await;
    // Owner destruction alone does not observe the later record-map cleanup.
    until(||drops.load(Ordering::SeqCst)==1 && !conn.creations().contains_key(&id)).await;
    assert!(!conn.creations().contains_key(&id));assert!(original.lock().input.is_none());assert_eq!(f.count("group.create"),1);
    f.no_messages().await;f.core.shutdown().await;
}
