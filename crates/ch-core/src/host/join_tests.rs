//! Cloud-only isolated subprocess and real Core writer regressions. Source only
//! locally: no real account, SDK/native imports, network, messages or outbox.
use super::*;
use crate::{host::MemorySecretStore,runtime::{Core,CoreConfig,NewAccount},group_join::JoinedGroupRow};
use serde_json::json;
use std::{fs,sync::atomic::AtomicUsize};

struct Fixture {dir:tempfile::TempDir,core:Arc<Core>,mode:String}
impl Fixture {
    async fn new(mode:&str)->Self {
        let dir=tempfile::tempdir().unwrap();let plugin=dir.path().join("plugins/fixture");fs::create_dir_all(&plugin).unwrap();
        fs::write(plugin.join("peer.py"),include_bytes!("../../tests/fixtures/group_join.py")).unwrap();
        fs::write(plugin.join("plugin.json"),json!({"id":"fixture","name":"Synthetic","version":"0.0.1","api_version":"1.10.0","entry":["python3","-I","./peer.py"],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
        let mut config=CoreConfig::new(dir.path(),Arc::new(MemorySecretStore::new()));config.autostart=false;config.host.plugin_log_dir=None;
        config.host.timeout_scale=0.1;config.host.shutdown_grace=Duration::from_millis(100);config.host.exit_grace=Duration::from_millis(100);
        config.host.env.insert("CH_TEST_JOIN_MODE".into(),mode.into());config.host.env.insert("CH_TEST_JOIN_LOG".into(),dir.path().join("events.jsonl").to_string_lossy().into_owned());
        let core=Arc::new(Core::open(config).await.unwrap());core.accounts().add(NewAccount::new("fixture").id("owner").no_start()).await.unwrap();core.accounts().start("owner").await.unwrap();
        tokio::time::timeout(Duration::from_secs(3),async {loop {
            let storage=core.accounts().storage_observation_for("owner").await.unwrap();
            if storage.owner().me_user_id.as_deref()==Some("1") {break;}
            tokio::task::yield_now().await;
        }}).await.unwrap();
        Self {dir,core,mode:mode.into()}
    }
    async fn origin(&self)->JoinOrigin {self.core.host().capture_group_join_origin(self.core.accounts().storage_observation_for("owner").await.unwrap()).await.unwrap()}
    async fn complete<T>(&self,method:&str,call:impl std::future::Future<Output=Result<T,HostError>>)->Result<T,HostError> {
        // Arm only this expected response; deliberately raw/held negative calls
        // never enter this helper. The peer buffers its exact mode-specific
        // reply, without replacing the original request or its native identity.
        self.setup(method,"arm").await;
        let before=self.count(method);
        let (result,())=tokio::join!(call,async {
            until(||self.count(method)==before+1).await;
            // Same-writer ordering proves the original positive write/flush
            // before the peer can emit the held original completion.
            self.setup(method,"release").await;
        });
        result
    }
    async fn review(&self)->JoinReview {
        let origin=self.origin().await;
        self.complete("group.preview_join_by_link",self.core.host().preview_group_join(&origin,intent(),CancellationToken::new(),Arc::new(()),deadline())).await
            .unwrap_or_else(|error|panic!("mode={} preview: {error:?}; previews={}",self.mode,self.count("group.preview_join_by_link")))
    }
    async fn ack(&self)->JoinAck {self.ack_with(Arc::new(())).await}
    async fn ack_with(&self,actual:JoinWorkOwner)->JoinAck {
        let review=self.review().await;
        match self.complete("group.join_by_link",self.core.host().join_original_group(review,CancellationToken::new(),actual,deadline())).await
            .unwrap_or_else(|error|panic!("mode={} final: {error:?}; previews={} finals={}",self.mode,self.count("group.preview_join_by_link"),self.count("group.join_by_link"))) {
            JoinOutcome::Acknowledged(v)=>v,_=>panic!("mode={} expected ACK",self.mode)
        }
    }
    async fn observed(&self)->JoinedGroupObservation {
        let ack=self.ack().await;
        self.complete("chats.get",self.core.host().read_joined_group(ack,CancellationToken::new(),Arc::new(()))).await.unwrap()
    }
    fn count(&self,method:&str)->usize {fs::read_to_string(self.dir.path().join("events.jsonl")).unwrap_or_default().lines().filter_map(|line|serde_json::from_str::<Value>(line).ok()).filter(|v|v["method"]==method).count()}
    async fn setup(&self,phase:&str,action:&str) {self.core.host().call_raw("fixture","chats.get",json!({"account_id":"owner","chat_id":"-1000000000042","fixture_setup":true,"phase":phase,"action":action}),None).await.unwrap();}
    async fn barrier(&self,action:&str) {self.core.host().call_raw("fixture","chats.get",json!({"account_id":"owner","chat_id":"-1000000000042","fixture_response":action}),None).await.unwrap();}
    async fn unsent_completion(&self,record:&Record,refusal:bool) {
        self.core.host().call_raw("fixture","chats.get",json!({"account_id":"owner","chat_id":"-1000000000042",
            "fixture_response":"unsent_completion","fixture_id":record.id,"fixture_phase":record.method,"fixture_refusal":refusal}),None).await.unwrap();
    }
    async fn no_messages(&self) {self.core.ingest().with_ingest(|ing| {
        for table in ["message","message_version","outbox","member","draft"] {let count:i64=ing.db().conn().query_row(&format!("SELECT count(*) FROM {table}"),[],|r|r.get(0)).unwrap();assert_eq!(count,0,"{table}");}
    }).await.unwrap();}
}
fn deadline()->Instant {Instant::now()+Duration::from_secs(60)}
fn intent()->GroupPreviewJoinByLinkParams {GroupPreviewJoinByLinkParams {account_id:"owner".into(),link:"https://t.me/+SyntheticPrivateBearer".into()}}
async fn until(f:impl Fn()->bool) {tokio::time::timeout(Duration::from_secs(3),async {while !f() {tokio::task::yield_now().await;}}).await.unwrap();}
struct Actual(Arc<AtomicUsize>);
impl Drop for Actual {fn drop(&mut self) {self.0.fetch_add(1,Ordering::SeqCst);}}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn original_preview_matrix_and_no_authority_for_already_or_unavailable() {
    for (mode,state,actionable) in [("valid","eligible",true),("already","already_member",false),("unavailable_text","unavailable",false),("unavailable_null","unavailable",false)] {
        let f=Fixture::new(mode).await;let review=f.review().await;
        assert_eq!(review.preview().state,state);assert_eq!(review.preview().can_join,actionable);
        assert_eq!(f.core.group_join_target_is_absent(&review).await.unwrap(),actionable);
        if !actionable {assert!(f.core.host().join_original_group(review,CancellationToken::new(),Arc::new(()),deadline()).await.is_err());assert_eq!(f.count("group.join_by_link"),0);}
        f.no_messages().await;f.core.shutdown().await;
    }
    for mode in ["false_eligible","true_already","missing_about","unknown_state","partial","unavailable_id"] {
        let f=Fixture::new(mode).await;
        assert!(f.core.host().preview_group_join(&f.origin().await,intent(),CancellationToken::new(),Arc::new(()),deadline()).await.is_err(),"{mode}");
        assert_eq!(f.count("group.join_by_link"),0);f.core.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn original_ack_canonical_conditional_ingestion_bus_and_pure_same_row_open() {
    let f=Fixture::new("valid").await;let observed=f.observed().await;
    assert!(observed.conversation.ext.is_none());
    let mut changes=f.core.bus().subscribe();
    let row=f.core.ingest_joined_group(observed,Arc::new(||true)).await.unwrap();
    assert_eq!(row.account_id(),"owner");assert_eq!(row.chat_id(),"-1000000000042");
    let applied=tokio::time::timeout(Duration::from_secs(3),async {loop {
        if let crate::runtime::CoreChange::Local {service:"group_join",applied}=changes.recv().await.unwrap() {break applied;}
    }}).await.unwrap();
    assert_eq!(applied.event,"local.group_joined");assert_eq!(applied.account_id,"owner");assert_eq!(applied.changes.len(),1);
    for _ in 0..3 {assert!(f.core.joined_group_row_is_current(&row).await.unwrap());}
    assert_eq!(f.count("group.join_by_link"),1);assert_eq!(f.count("chats.get"),1);
    f.core.ingest().with_ingest(|ing| {
        let row=ch_db::get_conversation(ing.db().conn(),"owner","-1000000000042").unwrap().unwrap();
        assert!(!format!("{row:?}").contains("SyntheticPrivateBearer"));
    }).await.unwrap();
    assert!(!fs::read_to_string(f.dir.path().join("events.jsonl")).unwrap().contains("SyntheticPrivateBearer"));
    f.no_messages().await;f.core.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn only_genuine_original_closed_final_refusal_has_positive_private_evidence() {
    let f=Fixture::new("refusal").await;let drops=Arc::new(AtomicUsize::new(0));
    let review=f.review().await;
    let result=f.complete("group.join_by_link",f.core.host().join_original_group(review,CancellationToken::new(),Arc::new(Actual(drops.clone())),deadline())).await.unwrap();
    let JoinOutcome::Refused(refused)=result else {panic!("expected private refusal")};
    assert_eq!(refused.basis(),"not_dispatched");assert_eq!(refused.origin().account_id(),"owner");assert_eq!(drops.load(Ordering::SeqCst),0);
    drop(refused);until(||drops.load(Ordering::SeqCst)==1).await;f.core.shutdown().await;
    let f=Fixture::new("generic_error").await;let drops=Arc::new(AtomicUsize::new(0));
    let review=f.review().await;
    let result=f.complete("group.join_by_link",f.core.host().join_original_group(review,CancellationToken::new(),Arc::new(Actual(drops.clone())),deadline())).await;
    let Err(error)=result else {panic!("generic error grants no ACK/refusal")};
    assert_eq!(error.error_code(),Some(ErrorCode::InvalidParams));
    assert!(!format!("{error:?} {error}").contains("SyntheticPrivateBearer"));
    until(||drops.load(Ordering::SeqCst)==1).await;f.core.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn every_malformed_live_and_retained_late_frame_cancels_but_keeps_actual_owner() {
    for mode in ["malformed_duplicate","malformed_aliases","malformed_exponent","malformed_mixed","malformed_pending","malformed_missing_chat","malformed_nested","malformed_refusal_message","malformed_refusal_extra","malformed_refusal_duplicate","malformed_refusal_pair",
        "malformed_generic_pair","malformed_generic_missing_data","malformed_generic_null_data","malformed_generic_missing_code","malformed_generic_unknown_code","malformed_generic_float_code","malformed_generic_nested_duplicate"] {
        for late in [false,true] {
            let f=Fixture::new(mode).await;let mut review=f.review().await;
            if late {review.deadline=Instant::now()+Duration::from_millis(100);}
            let conn=review.origin.connection.upgrade().unwrap();let drops=Arc::new(AtomicUsize::new(0));let actual=Arc::new(Actual(drops.clone()));let core=f.core.clone();
            let caller=tokio::spawn(async move {core.host().join_original_group(review,CancellationToken::new(),actual,deadline()).await});
            until(||f.count("group.join_by_link")==1).await;
            let (id,original)={let records=conn.joins();let (id,record)=records.iter().find(|(_,r)|r.method=="group.join_by_link").unwrap();(*id,record.clone())};
            if late {until(||caller.is_finished()).await;}
            f.barrier("foreign").await;assert_eq!(drops.load(Ordering::SeqCst),0);
            f.barrier("invalid").await;assert!(caller.await.unwrap().is_err());
            assert_eq!(drops.load(Ordering::SeqCst),0);assert!(Arc::ptr_eq(conn.joins().get(&id).unwrap(),&original));
            assert!(original.lock().input.is_some());
            f.barrier("invalid").await;assert_eq!(drops.load(Ordering::SeqCst),0);
            // Genuine original success drains after revocation, with no late
            // receipt adoption or healing. It is the same retained record.
            f.barrier("valid").await;until(||drops.load(Ordering::SeqCst)==1).await;
            assert!(!conn.joins().contains_key(&id));assert!(original.lock().input.is_none());assert_eq!(f.count("group.join_by_link"),1);
            f.no_messages().await;f.core.shutdown().await;
        }
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn dropped_callers_hold_preview_final_and_canonical_read_until_actual_process_drain() {
    for (mode,method) in [("hold_preview","group.preview_join_by_link"),("hold","group.join_by_link"),("hold_get","chats.get")] {
        let f=Fixture::new(mode).await;let origin=f.origin().await;
        let review=if method=="group.join_by_link" {Some(f.review().await)} else {None};
        let drops=Arc::new(AtomicUsize::new(0));let actual:JoinWorkOwner=Arc::new(Actual(drops.clone()));
        let ack=if method=="chats.get" {Some(f.ack_with(actual.clone()).await)} else {None};let core=f.core.clone();
        let caller=tokio::spawn(async move {match method {
            "group.preview_join_by_link"=>{let _=core.host().preview_group_join(&origin,intent(),CancellationToken::new(),actual,deadline()).await;},
            "group.join_by_link"=>{let _=core.host().join_original_group(review.unwrap(),CancellationToken::new(),actual,deadline()).await;},
            _=>{drop(actual);let _=core.host().read_joined_group(ack.unwrap(),CancellationToken::new(),Arc::new(())).await;},
        }});
        until(||f.count(method)==1).await;caller.abort();let _=caller.await;assert_eq!(drops.load(Ordering::SeqCst),0);
        f.core.host().restart_plugin("fixture").await.unwrap();until(||drops.load(Ordering::SeqCst)==1).await;f.no_messages().await;f.core.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn original_handshake_storage_run_and_expiry_cannot_be_recaptured() {
    for mode in ["old","truthy"] {
        let f=Fixture::new(mode).await;assert!(f.core.host().capture_group_join_origin(f.core.accounts().storage_observation_for("owner").await.unwrap()).await.is_err());assert_eq!(f.count("group.join_by_link"),0);f.core.shutdown().await;
    }
    let f=Fixture::new("valid").await;let origin=f.origin().await;f.core.host().restart_plugin("fixture").await.unwrap();
    assert!(f.core.host().preview_group_join(&origin,intent(),CancellationToken::new(),Arc::new(()),deadline()).await.is_err());f.core.shutdown().await;
    let f=Fixture::new("valid").await;let drops=Arc::new(AtomicUsize::new(0));
    let origin=f.origin().await;
    let mut review=f.complete("group.preview_join_by_link",f.core.host().preview_group_join(&origin,intent(),CancellationToken::new(),Arc::new(Actual(drops.clone())),deadline())).await.unwrap();
    until(||drops.load(Ordering::SeqCst)==1).await; // Human review owns no actual work.
    review.deadline=Instant::now();assert!(f.core.host().join_original_group(review,CancellationToken::new(),Arc::new(()),deadline()).await.is_err());assert_eq!(f.count("group.join_by_link"),0);
    let review=f.review().await;f.core.accounts().set_enabled("owner",false).await.unwrap();
    assert!(f.core.host().join_original_group(review,CancellationToken::new(),Arc::new(()),deadline()).await.is_err());f.core.shutdown().await;
}

async fn stored(f:&Fixture)->ch_db::types::ConversationRow {f.core.ingest().with_ingest(|ing|ch_db::get_conversation(ing.db().conn(),"owner","-1000000000042").unwrap().unwrap()).await.unwrap()}
async fn insert(f:&Fixture)->JoinedGroupRow {f.core.ingest_joined_group(f.observed().await,Arc::new(||true)).await.unwrap()}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn independent_row_collision_replacement_and_account_birth_never_adopt() {
    let f=Fixture::new("valid").await;let observed=f.observed().await;
    f.core.ingest().with_ingest(|ing| {
        let row=ch_db::types::ConversationRow {account_id:"owner".into(),chat_id:"-1000000000042".into(),title:Some("Independent".into()),kind:"group".into(),..Default::default()};
        ch_db::insert_conversation(ing.db().conn(),&row).unwrap();
    }).await.unwrap();
    assert!(!f.core.group_join_target_is_absent(&f.review().await).await.unwrap());
    assert!(f.core.ingest_joined_group(observed,Arc::new(||true)).await.is_err());assert_eq!(stored(&f).await.title.as_deref(),Some("Independent"));f.core.shutdown().await;
    let f=Fixture::new("valid").await;let row=insert(&f).await;
    f.core.ingest().with_ingest(|ing| {let mut replacement=ch_db::get_conversation(ing.db().conn(),"owner","-1000000000042").unwrap().unwrap();
        ing.db().conn().execute("DELETE FROM conversation WHERE id=?1",[replacement.id]).unwrap();replacement.id=0;replacement.created_at+=1;ch_db::insert_conversation(ing.db().conn(),&replacement).unwrap();}).await.unwrap();
    assert!(!f.core.joined_group_row_is_current(&row).await.unwrap());f.core.shutdown().await;
    let f=Fixture::new("valid").await;let observed=f.observed().await;
    f.core.ingest().with_ingest(|ing| {ing.db().conn().execute("UPDATE account SET created_at=created_at+1 WHERE account_id='owner'",[]).unwrap();}).await.unwrap();
    assert!(f.core.ingest_joined_group(observed,Arc::new(||true)).await.is_err());f.core.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn lost_owned_writer_keeps_same_actual_thread_and_binding_through_worker_settlement() {
    let f=Fixture::new("valid").await;let drops=Arc::new(AtomicUsize::new(0));let thread_drops=Arc::new(AtomicUsize::new(0));
    let ack=f.ack_with(Arc::new(Actual(drops.clone()))).await;
    let observed=f.complete("chats.get",f.core.host().read_joined_group(ack,CancellationToken::new(),Arc::new(Actual(thread_drops.clone())))).await.unwrap();
    let (entered_tx,entered_rx)=tokio::sync::oneshot::channel();let entered=Arc::new(Mutex::new(Some(entered_tx)));
    let (release_tx,release_rx)=std::sync::mpsc::channel();let release=Arc::new(Mutex::new(release_rx));let hits=Arc::new(AtomicUsize::new(0));
    let core=f.core.clone();let caller=tokio::spawn(async move {core.ingest_joined_group(observed,Arc::new(move|| {
        if hits.fetch_add(1,Ordering::SeqCst)==2 {if let Some(tx)=entered.lock().unwrap().take() {let _=tx.send(());}release.lock().unwrap().recv().unwrap();}true
    })).await});
    entered_rx.await.unwrap();caller.abort();let _=caller.await;assert_eq!(drops.load(Ordering::SeqCst),0);assert_eq!(thread_drops.load(Ordering::SeqCst),0);
    f.core.host().restart_plugin("fixture").await.unwrap();assert_eq!(drops.load(Ordering::SeqCst),0);assert_eq!(thread_drops.load(Ordering::SeqCst),0);
    release_tx.send(()).unwrap();until(||drops.load(Ordering::SeqCst)==1 && thread_drops.load(Ordering::SeqCst)==1).await;
    assert!(f.core.ingest().with_ingest(|ing|ch_db::get_conversation(ing.db().conn(),"owner","-1000000000042").unwrap().is_none()).await.unwrap());f.no_messages().await;f.core.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn targeted_drift_and_writer_veto_cannot_ingest() {
    for mode in ["wrong_title","wrong_kind","wrong_metadata"] {
        let f=Fixture::new(mode).await;let ack=f.ack().await;
        assert!(f.complete("chats.get",f.core.host().read_joined_group(ack,CancellationToken::new(),Arc::new(()))).await.is_err());
        assert_eq!(f.count("group.preview_join_by_link"),1,"{mode}");assert_eq!(f.count("group.join_by_link"),1,"{mode}");
        assert!(f.core.ingest().with_ingest(|ing|ch_db::get_conversation(ing.db().conn(),"owner","-1000000000042").unwrap().is_none()).await.unwrap());f.core.shutdown().await;
    }
    let f=Fixture::new("valid").await;assert!(f.core.ingest_joined_group(f.observed().await,Arc::new(||false)).await.is_err());f.no_messages().await;f.core.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn opposite_direction_request_has_independent_numeric_identity() {
    let f=Fixture::new("hold").await;let review=f.review().await;let conn=review.origin.connection.upgrade().unwrap();let core=f.core.clone();
    let caller=tokio::spawn(async move {core.host().join_original_group(review,CancellationToken::new(),Arc::new(()),deadline()).await});
    until(||f.count("group.join_by_link")==1).await;
    f.barrier("opposite").await;
    assert!(!caller.is_finished());assert!(conn.joins().values().all(|r|!r.cancel.is_cancelled()));
    f.barrier("valid").await;
    assert!(matches!(caller.await.unwrap().unwrap(),JoinOutcome::Acknowledged(_)));f.core.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn replacement_pending_cannot_certify_original_settlement_or_refusal() {
    let f=Fixture::new("hold").await;let review=f.review().await;let conn=review.origin.connection.upgrade().unwrap();let drops=Arc::new(AtomicUsize::new(0));let actual=Arc::new(Actual(drops.clone()));let core=f.core.clone();
    let caller=tokio::spawn(async move {core.host().join_original_group(review,CancellationToken::new(),actual,deadline()).await});
    until(||f.count("group.join_by_link")==1).await;
    let id={let records=conn.joins();*records.keys().next().unwrap()};
    conn.pending().get_mut(&id).unwrap().kind=PendingKind::Call;
    f.barrier("valid").await;assert!(caller.await.unwrap().is_err());assert_eq!(drops.load(Ordering::SeqCst),0);
    f.core.host().restart_plugin("fixture").await.unwrap();until(||drops.load(Ordering::SeqCst)==1).await;f.core.shutdown().await;
}

#[test]
fn raw_id_candidates_cover_aliases_without_accepting_wire_identity() {
    for raw in ["7","7.0","7e0","70e-1","\"7\""] {assert_eq!(photo_raw::id_candidate(raw.as_bytes()),Some(7));}
    assert_eq!(photo_raw::id_candidate(b"true"),Some(1));assert_eq!(photo_raw::id_candidate(b"false"),Some(0));
    for raw in ["null","7.1","9223372036854775808","9223372036854775807.0"] {assert_eq!(photo_raw::id_candidate(raw.as_bytes()),None);}
    // Candidate scanning revokes possible owners; strict response identity still
    // requires an original integer JSON value, never any of these aliases.
    for raw in ["7.0","7e0","70e-1","\"7\"","true","false"] {assert!(serde_json::from_slice::<i64>(raw.as_bytes()).is_err());}
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn duplicate_and_alias_members_revoke_every_original_live_owner_before_projection() {
    let f=Fixture::new("hold_two_previews").await;let origin=f.origin().await;let conn=origin.connection.upgrade().unwrap();let drops=Arc::new(AtomicUsize::new(0));let mut callers=Vec::new();
    for _ in 0..2 {
        let origin=origin.detached();let core=f.core.clone();let actual=Arc::new(Actual(drops.clone()));
        callers.push(tokio::spawn(async move {core.host().preview_group_join(&origin,intent(),CancellationToken::new(),actual,deadline()).await}));
    }
    until(||f.count("group.preview_join_by_link")==2).await;
    let originals:Vec<_>=conn.joins().values().cloned().collect();assert_eq!(originals.len(),2);
    f.barrier("invalid_many").await;
    for caller in callers {assert!(caller.await.unwrap().is_err());}
    assert_eq!(drops.load(Ordering::SeqCst),0);
    for original in originals {assert!(original.cancel.is_cancelled());assert!(Arc::ptr_eq(conn.joins().get(&original.id).unwrap(),&original));}
    f.core.host().restart_plugin("fixture").await.unwrap();until(||drops.load(Ordering::SeqCst)==2).await;f.core.shutdown().await;
}

/// The real owned writer loop is tested with a held flush rather than treating
/// a logical reply, permit count or queued-frame removal as writer settlement.
#[tokio::test]
async fn original_owned_writer_keeps_actual_owner_until_its_held_flush_closes() {
    use std::{pin::Pin,task::{Context,Poll},future::Future};
    struct HeldFlush {entered:Option<tokio::sync::oneshot::Sender<()>>,release:tokio::sync::oneshot::Receiver<()>}
    impl tokio::io::AsyncWrite for HeldFlush {
        fn poll_write(self:Pin<&mut Self>,_:&mut Context<'_>,bytes:&[u8])->Poll<std::io::Result<usize>> {Poll::Ready(Ok(bytes.len()))}
        fn poll_flush(mut self:Pin<&mut Self>,cx:&mut Context<'_>)->Poll<std::io::Result<()>> {
            if let Some(entered)=self.entered.take() {let _=entered.send(());}
            match Pin::new(&mut self.release).poll(cx) {Poll::Pending=>Poll::Pending,Poll::Ready(_)=>Poll::Ready(Ok(()))}
        }
        fn poll_shutdown(self:Pin<&mut Self>,_:&mut Context<'_>)->Poll<std::io::Result<()>> {Poll::Ready(Ok(()))}
    }
    let (entered_tx,entered_rx)=tokio::sync::oneshot::channel();let (release_tx,release_rx)=tokio::sync::oneshot::channel();
    let (send,receive)=mpsc::channel(1);let drops=Arc::new(AtomicUsize::new(0));let actual:JoinWorkOwner=Arc::new(Actual(drops.clone()));
    // This authority authorizes only this synthetic byte writer; it creates no
    // JoinOrigin/Review/Ack/refusal/observation or insertion authority.
    struct SyntheticPublication;
    impl FramePublication for SyntheticPublication {fn admit(&self)->bool {true} fn published(&self) {}}
    assert!(send.try_send(Out::OwnedFrame(b"synthetic\n".to_vec(),actual,Arc::new(SyntheticPublication))).is_ok());drop(send);
    let task=tokio::spawn(super::super::writer_loop(HeldFlush {entered:Some(entered_tx),release:release_rx},receive));
    entered_rx.await.unwrap();assert_eq!(drops.load(Ordering::SeqCst),0);
    release_tx.send(()).unwrap();assert!(task.await.unwrap().is_none());assert_eq!(drops.load(Ordering::SeqCst),1);
}

/// A real poll_write barrier accepts zero bytes until released. The original
/// Record, its real captured owner/Pending, and the production writer all run;
/// no publication callback or production test hook replaces the byte count.
struct BlockedWrite {
    record:Arc<Record>,
    reply:oneshot::Receiver<Result<Output,HostError>>,
    release:oneshot::Sender<()>,
    bytes:Arc<Mutex<Vec<u8>>>,
    expected:Vec<u8>,
    polls:Arc<AtomicUsize>,
    drops:Arc<AtomicUsize>,
    writer:JoinHandle<Option<std::io::Error>>,
}
async fn blocked_original_write(input:Input)->BlockedWrite {
    use std::{pin::Pin,task::{Context,Poll},future::Future};
    struct HeldWrite {
        entered:Option<oneshot::Sender<()>>,release:oneshot::Receiver<()>,
        bytes:Arc<Mutex<Vec<u8>>>,polls:Arc<AtomicUsize>,
    }
    impl tokio::io::AsyncWrite for HeldWrite {
        fn poll_write(mut self:Pin<&mut Self>,cx:&mut Context<'_>,bytes:&[u8])->Poll<std::io::Result<usize>> {
            self.polls.fetch_add(1,Ordering::SeqCst);
            match Pin::new(&mut self.release).poll(cx) {
                Poll::Pending=>{
                    if let Some(entered)=self.entered.take() {let _=entered.send(());}
                    Poll::Pending
                },
                Poll::Ready(Ok(()))=>{self.bytes.lock().unwrap().extend_from_slice(bytes);Poll::Ready(Ok(bytes.len()))},
                Poll::Ready(Err(_))=>Poll::Ready(Err(std::io::Error::from(std::io::ErrorKind::BrokenPipe))),
            }
        }
        fn poll_flush(self:Pin<&mut Self>,_:&mut Context<'_>)->Poll<std::io::Result<()>> {Poll::Ready(Ok(()))}
        fn poll_shutdown(self:Pin<&mut Self>,_:&mut Context<'_>)->Poll<std::io::Result<()>> {Poll::Ready(Ok(()))}
    }
    let (conn,expires,params)={let (origin,expires,params)=request(&input).unwrap();
        let conn=origin.connection.upgrade().unwrap();assert!(origin.current(&conn));(conn,expires,params)};
    let method=match &input {Input::Preview {..}=>METHODS[0],Input::Join(_)=>METHODS[1],_=>panic!("preview or final")};
    let id=NEXT_REQUEST_ID.fetch_add(1,Ordering::Relaxed);
    let frame=encode(&Request::new(id,method,params)).unwrap();
    let expected=frame.clone();let drops=Arc::new(AtomicUsize::new(0));let actual:JoinWorkOwner=Arc::new(Actual(drops.clone()));
    let (reply_tx,reply)=oneshot::channel();
    let record=Arc::new(Record {connection:conn.clone(),id,method,cancel:CancellationToken::new(),deadline:expires,
        finished:CancellationToken::new(),published:AtomicBool::new(false),retained:AtomicBool::new(false),
        work:Mutex::new(Work {input:Some(input),actual:Some(actual.clone()),reply:Some(reply_tx)})});
    let (pending_tx,_)=oneshot::channel();let timeout=expires.saturating_duration_since(Instant::now());
    conn.joins().insert(id,record.clone());
    conn.pending().insert(id,Pending {owner:PendingOwner::default(),kind:PendingKind::Join(record.clone()),method,
        deadline:expires,timeout,reply:pending_tx,_done:None});
    let (send,receive)=mpsc::channel(1);let (entered_tx,entered_rx)=oneshot::channel();let (release,release_rx)=oneshot::channel();
    let bytes=Arc::new(Mutex::new(Vec::new()));let polls=Arc::new(AtomicUsize::new(0));
    assert!(send.try_send(Out::OwnedFrame(frame,actual,record.clone())).is_ok());drop(send);
    let writer=tokio::spawn(super::super::writer_loop(HeldWrite {entered:Some(entered_tx),release:release_rx,bytes:bytes.clone(),polls:polls.clone()},receive));
    tokio::time::timeout(Duration::from_secs(3),entered_rx).await.unwrap().unwrap();
    assert_eq!(polls.load(Ordering::SeqCst),1);assert!(bytes.lock().unwrap().is_empty());
    assert!(!record.published.load(Ordering::Acquire));assert_eq!(drops.load(Ordering::SeqCst),0);
    BlockedWrite {record,reply,release,bytes,expected,polls,drops,writer}
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn zero_byte_pending_becomes_published_only_after_actual_positive_write() {
    let f=Fixture::new("valid").await;
    let blocked=blocked_original_write(Input::preview(&f.origin().await,intent(),deadline())).await;
    blocked.release.send(()).unwrap();assert!(blocked.writer.await.unwrap().is_none());
    assert_eq!(*blocked.bytes.lock().unwrap(),blocked.expected);assert_eq!(blocked.polls.load(Ordering::SeqCst),2);
    assert!(blocked.record.published.load(Ordering::Acquire));assert_eq!(blocked.drops.load(Ordering::SeqCst),0);
    f.unsent_completion(&blocked.record,false).await;
    assert!(matches!(blocked.reply.await,Ok(Ok(Output::Preview(_)))));
    assert!(blocked.record.lock().input.is_none());assert_eq!(blocked.drops.load(Ordering::SeqCst),1);
    f.no_messages().await;f.core.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn zero_byte_pending_writer_rechecks_cancel_deadline_owner_and_original_pending() {
    for drift in ["cancel","deadline","owner","pending"] {
        let f=Fixture::new("valid").await;let origin=f.origin().await;
        let expires=if drift=="deadline" {Instant::now()+Duration::from_secs(1)} else {deadline()};
        let blocked=blocked_original_write(Input::preview(&origin,intent(),expires)).await;
        let conn=&blocked.record.connection;let id=blocked.record.id;
        match drift {
            "cancel"=>blocked.record.cancel(),
            "deadline"=>until(||Instant::now()>=expires).await,
            "owner"=>{f.core.accounts().set_enabled("owner",false).await.unwrap();assert!(!origin.current(conn));},
            "pending"=>{
                // Same numeric id/method, different actual Record pointer.
                conn.pending().get_mut(&id).unwrap().kind=PendingKind::Join(Arc::new(Record {
                    connection:conn.clone(),id,method:blocked.record.method,cancel:CancellationToken::new(),deadline:expires,
                    finished:CancellationToken::new(),published:AtomicBool::new(false),retained:AtomicBool::new(false),
                    work:Mutex::new(Work {input:None,actual:None,reply:None}),
                }));
            },
            _=>unreachable!(),
        }
        assert!(blocked.bytes.lock().unwrap().is_empty());assert_eq!(blocked.drops.load(Ordering::SeqCst),0);
        blocked.release.send(()).unwrap();assert!(blocked.writer.await.unwrap().is_none());
        assert!(blocked.bytes.lock().unwrap().is_empty());assert_eq!(blocked.polls.load(Ordering::SeqCst),1);
        assert!(!blocked.record.published.load(Ordering::Acquire));assert!(matches!(blocked.reply.await,Ok(Err(_))));
        assert!(blocked.record.lock().input.is_none());assert!(!conn.joins().contains_key(&id));
        assert_eq!(blocked.drops.load(Ordering::SeqCst),1);assert_eq!(f.count("group.preview_join_by_link"),0);
        if drift=="pending" {assert!(matches!(&conn.pending().get(&id).unwrap().kind,PendingKind::Join(other) if !Arc::ptr_eq(other,&blocked.record)));}
        f.no_messages().await;f.core.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn exact_unsent_success_or_refusal_cannot_mint_authority_or_release_actual_writer() {
    for phase in ["preview","final_success","final_refusal"] {
        let f=Fixture::new("valid").await;
        let input=if phase=="preview" {Input::preview(&f.origin().await,intent(),deadline())} else {Input::Join(f.review().await)};
        let blocked=blocked_original_write(input).await;let original=blocked.record.clone();let conn=&original.connection;
        // Inject through the actual subprocess stdout/reader preprojection path.
        // Both strict result schemas and the private refusal schema are genuine.
        f.unsent_completion(&original,phase=="final_refusal").await;
        assert!(matches!(blocked.reply.await,Ok(Err(_)))); // no Review/ACK/refusal
        assert!(!original.published.load(Ordering::Acquire));assert!(original.cancel.is_cancelled());
        assert!(Arc::ptr_eq(conn.joins().get(&original.id).unwrap(),&original));assert!(original.lock().input.is_some());
        assert!(blocked.bytes.lock().unwrap().is_empty());assert_eq!(blocked.drops.load(Ordering::SeqCst),0);
        // A duplicate strict completion cannot certify actual closure either.
        f.unsent_completion(&original,phase=="final_refusal").await;
        assert!(original.lock().input.is_some());assert_eq!(blocked.drops.load(Ordering::SeqCst),0);
        f.core.host().restart_plugin("fixture").await.unwrap();
        // Restart acknowledges the command before Process::finish settles its
        // reader/writer. Wait for the original Record's genuine drain signal;
        // the separate synthetic writer stays held until the explicit release.
        tokio::time::timeout(Duration::from_secs(3),original.finished.cancelled()).await.unwrap();
        assert!(original.lock().input.is_none());assert!(!conn.joins().contains_key(&original.id));
        assert!(!blocked.writer.is_finished());
        assert_eq!(blocked.drops.load(Ordering::SeqCst),0); // actual writer still held
        blocked.release.send(()).unwrap();assert!(blocked.writer.await.unwrap().is_none());
        assert!(blocked.bytes.lock().unwrap().is_empty());assert_eq!(blocked.polls.load(Ordering::SeqCst),1);
        assert_eq!(blocked.drops.load(Ordering::SeqCst),1);assert!(!original.published.load(Ordering::Acquire));
        assert_eq!(f.count("group.join_by_link"),0);f.no_messages().await;f.core.shutdown().await;
    }
}
