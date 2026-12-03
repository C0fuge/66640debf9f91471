//! Actual Host/SQLite ownership, canonical merge and shutdown regressions.
use super::*;
use crate::App;
use ch_core::{host::MemorySecretStore,runtime::{CoreConfig,NewAccount,SpecDefaults}};
use std::{path::{Path,PathBuf},sync::{Condvar,atomic::AtomicUsize},time::Duration};

fn config(root:&Path)->CoreConfig {
    let mut config=CoreConfig::new(root,Arc::new(MemorySecretStore::new()));
    config.host.env.insert("CH_METADATA_TRACE".into(),root.join("trace.jsonl").to_string_lossy().into_owned());
    for key in ["CH_DATA_DIR","HOME","XDG_CONFIG_HOME","XDG_DATA_HOME","XDG_STATE_HOME","XDG_CACHE_HOME","XDG_RUNTIME_DIR"] {
        let path=root.join(key);std::fs::create_dir_all(&path).unwrap();config.host.env.insert(key.into(),path.to_string_lossy().into_owned());
    }config
}
async fn fixture(mode:&str)->(PathBuf,Arc<App>,Thread) {
    let temp=tempfile::tempdir().unwrap();let root=temp.path().to_owned();let folder=root.join("plugins/metadata_fixture");std::fs::create_dir_all(&folder).unwrap();
    let script=Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/metadata_actions_plugin.py");
    std::fs::write(folder.join("plugin.json"),json!({"id":"metadata_fixture","name":"Metadata fixture","version":"0.0.1","api_version":"1.0.0",
        "entry":["python3","-B","-s",script,mode],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
    let app=Arc::new(App::open(config(&root),Some(temp)).await.unwrap());app.core.accounts().set_spec_defaults(SpecDefaults {ghost:true,..Default::default()});
    app.core.accounts().add(NewAccount::new("metadata_fixture").id("owner")).await.unwrap();
    let thread=Thread {account_id:"owner".into(),chat_id:"chat".into(),topic_id:None};seed(&app,&thread).await;(root,app,thread)
}
fn poll(chosen:bool,closed:bool)->Poll {
    serde_json::from_value(json!({"id":"actual-poll","question":"Literal <poll>","options":[
        {"id":"a","text":"A","chosen":false,"voters":0},{"id":"b","text":"B","chosen":chosen,"voters":if chosen {7}else{0}}],"closed":closed,"total_voters":if chosen {7}else{0}})).unwrap()
}
async fn seed(app:&App,thread:&Thread) {
    let thread=thread.clone();app.read(move|db| {
        let chat=ch_db::insert_conversation(db.conn(),&ConversationRow {account_id:thread.account_id,chat_id:thread.chat_id,kind:"group".into(),created_at:1,..Default::default()})?;
        ch_db::insert_topic(db.conn(),&TopicRow {conversation_id:chat,topic_id:"topic".into(),title:"Closed topic".into(),closed:true,created_at:1,..Default::default()})?;
        for (id,topic,is_poll) in [("message",None,false),("poll-message",None,true),("message-topic",Some("topic"),false),("poll-topic",Some("topic"),true)] {
            ch_db::insert_message(db.conn(),&MessageRow {conversation_id:chat,message_id:id.into(),topic_id:topic.map(str::to_owned),direction:if is_poll {"out"} else {"in"}.into(),text:Some("Current text".into()),sent_at:1,created_at:1,poll:is_poll.then(||poll(false,false)),..Default::default()})?;
        }Ok(())
    }).await.unwrap();
}
fn message_id(thread:&Thread,method:&str)->&'static str {
    match (method.contains("Poll"),thread.topic_id.is_some()) {(true,false)=>"poll-message",(true,true)=>"poll-topic",(false,false)=>"message",(false,true)=>"message-topic"}
}
async fn request(app:&App,thread:&Thread,method:&str,context:&Value)->Value {
    let id=message_id(thread,method);let params=match method {
        "votePoll"=>json!({"thread":thread,"messageId":id,"optionIds":["b"]}),
        "closePoll"|"refreshPoll"|"refreshMessageReactions"=>json!({"thread":thread,"messageId":id}),
        "setMessageReactions"=>json!({"thread":thread,"messageId":id,"sessionId":context["sessionId"],"contextToken":context["contextToken"],"keys":[{"kind":"emoji","emoji":"❤️"}]}),
        "listMessageReactors"=>json!({"thread":thread,"messageId":id,"sessionId":context["sessionId"],"contextToken":context["contextToken"],"key":null,"cursor":null}),_=>panic!("unknown fixture method"),
    };app.request(json!({"method":method,"params":params})).await
}
async fn proof(app:&App,thread:&Thread,method:&str)->Value {
    if matches!(method,"setMessageReactions"|"listMessageReactors") {let value=request(app,thread,"refreshMessageReactions",&Value::Null).await;assert_eq!(value["ok"],true,"{value}");value["value"].clone()} else {Value::Null}
}
fn pending(app:Arc<App>,thread:Thread,method:&'static str,context:Value)->JoinHandle<Value> {tokio::spawn(async move{request(&app,&thread,method,&context).await})}
fn trace(app:&App)->Vec<Value> {std::fs::read_to_string(app.core.data_dir().join("trace.jsonl")).unwrap_or_default().lines().map(|line|serde_json::from_str(line).unwrap()).collect()}
fn calls(app:&App,method:&str)->usize {trace(app).iter().filter(|row|row["method"]==method).count()}
async fn wait_for(mut condition:impl FnMut()->bool) {tokio::time::timeout(Duration::from_secs(5),async {while !condition() {tokio::time::sleep(Duration::from_millis(5)).await;}}).await.unwrap();}
async fn release(app:&App) {let _:Value=app.core.host().call("metadata_fixture","messages.fetch_recent",&json!({"account_id":"owner","chat_id":"fixture-release","limit":1})).await.unwrap();}
async fn stored(app:&App,thread:&Thread,id:&str)->MessageRow {
    let thread=thread.clone();let id=id.to_owned();app.read(move|db| {let chat=ch_db::conversation_rowid(db.conn(),&thread.account_id,&thread.chat_id)?.unwrap();Ok(ch_db::get_message(db.conn(),chat,&id)?.unwrap())}).await.unwrap()
}
async fn baseline(app:&App,thread:&Thread)->Vec<ReactionRow> {let row=stored(app,thread,message_id(thread,"refreshMessageReactions")).await;app.read(move|db|Ok(ch_db::list_reactions(db.conn(),row.id)?)).await.unwrap()}
#[derive(Default)]
struct Gate {count:AtomicUsize,open:Mutex<bool>,wake:Condvar}
impl Gate {
    fn hold(&self) {self.count.fetch_add(1,Ordering::SeqCst);let mut open=self.open.lock().unwrap_or_else(|error|error.into_inner());while !*open {open=self.wake.wait(open).unwrap_or_else(|error|error.into_inner());}}
    async fn reached(&self) {wait_for(||self.count.load(Ordering::SeqCst)>0).await;}
    fn release(&self) {*self.open.lock().unwrap_or_else(|error|error.into_inner())=true;self.wake.notify_all();}
}
struct Checkpoint {gate:Arc<Gate>}
impl std::ops::Deref for Checkpoint {type Target=Gate;fn deref(&self)->&Gate {&self.gate}}
impl Drop for Checkpoint {fn drop(&mut self) {self.gate.release();}}
fn checkpoint(app:&App,phase:&'static str)->Checkpoint {let gate=Arc::new(Gate::default());let actual=gate.clone();*app.pinned.checkpoint.lock().unwrap()=Some(Arc::new(move|at|if at==phase {actual.hold();}));Checkpoint {gate}}
fn clear(app:&App) {*app.pinned.checkpoint.lock().unwrap()=None;}
fn mutation(method:&str)->bool {matches!(method,"votePoll"|"closePoll"|"setMessageReactions")}
const METHODS:[&str;6]=["votePoll","closePoll","refreshPoll","refreshMessageReactions","setMessageReactions","listMessageReactors"];

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn original_metadata_generation_rejects_surviving_equal_rows_at_preflight_and_commit() {
    for phase in ["metadata_check","metadata_reply"] {for method in ["votePoll","setMessageReactions"] {
        let (_root,app,thread)=fixture("good").await;let context=proof(&app,&thread,method).await;
        let before=stored(&app,&thread,message_id(&thread,method)).await;let before_reactions=baseline(&app,&thread).await;
        let native=if method=="votePoll" {"polls.vote"} else {"reactions.set"};let before_calls=calls(&app,native);
        let gate=checkpoint(&app,phase);let caller=pending(app.clone(),thread.clone(),method,context);gate.reached().await;
        // Advance only the committed clear generation: the original parent,
        // message incarnation and metadata all survive byte-for-byte unchanged.
        let scope=thread.clone();app.core.ingest().with_ingest(move|ingest| {
            let conn=ingest.db().conn();let chat=ch_db::conversation_rowid(conn,&scope.account_id,&scope.chat_id).unwrap().unwrap();
            assert_eq!(conn.execute("UPDATE conversation_clear_state SET generation=generation+1 WHERE conversation_id=?1",[chat]).unwrap(),1);
        }).await.unwrap();
        gate.release();let value=caller.await.unwrap();clear(&app);
        assert_eq!(value["ok"],false,"{phase}/{method}: {value}");
        assert_eq!(value["error"]["outcomeUnknown"]==true,phase=="metadata_reply","{phase}/{method}: {value}");
        assert_eq!(calls(&app,native)-before_calls,usize::from(phase=="metadata_reply"));
        assert_eq!(stored(&app,&thread,message_id(&thread,method)).await,before);assert_eq!(baseline(&app,&thread).await,before_reactions);
        app.shutdown().await;
    }}
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn all_six_received_replies_refuse_equal_birth_original_owner_replacement() {
    for method in METHODS {
        let (_root,app,thread)=fixture("good").await;let context=proof(&app,&thread,method).await;
        let old=app.core.accounts().storage_observation_for("owner").await.unwrap();let birth=old.owner().created_at;
        let gate=checkpoint(&app,"metadata_reply");let caller=pending(app.clone(),thread.clone(),method,context);gate.reached().await;
        tokio::time::timeout(Duration::from_secs(5),app.core.accounts().remove("owner")).await.unwrap().unwrap();
        app.core.accounts().add(NewAccount::new("metadata_fixture").id("owner").no_start()).await.unwrap();
        app.read(move|db| {db.conn().execute("UPDATE account SET created_at=?1 WHERE account_id='owner'",[birth]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap();seed(&app,&thread).await;
        let new=app.core.accounts().storage_observation_for("owner").await.unwrap();assert_ne!(old,new);assert_eq!(old.owner().created_at,new.owner().created_at);
        gate.release();let value=caller.await.unwrap();clear(&app);assert_eq!(value["ok"],false,"{method}: {value}");assert_eq!(value["error"]["outcomeUnknown"]==true,mutation(method),"{method}: {value}");
        assert_eq!(stored(&app,&thread,"poll-message").await.poll,Some(poll(false,false)));assert!(baseline(&app,&thread).await.is_empty());app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn all_six_received_replies_refuse_changed_parent_topic_or_message_incarnation() {
    for (index,method) in METHODS.into_iter().enumerate() {
        let (_root,app,parent)=fixture("good").await;let thread=Thread {topic_id:Some("topic".into()),..parent};let context=proof(&app,&thread,method).await;
        let gate=checkpoint(&app,"metadata_reply");let caller=pending(app.clone(),thread.clone(),method,context);gate.reached().await;
        let table=match index%3 {0=>"conversation",1=>"topic",_=>"message"};
        app.read(move|db| {db.conn().execute(&format!("UPDATE {table} SET created_at=2"),[]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap();
        gate.release();let value=caller.await.unwrap();clear(&app);assert_eq!(value["ok"],false,"{method}/{table}: {value}");assert_eq!(value["error"]["outcomeUnknown"]==true,mutation(method));app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn original_context_and_saved_who_receipt_cannot_adopt_same_connection_new_run() {
    for method in ["setMessageReactions","listMessageReactors"] {
        let (_root,app,thread)=fixture("good").await;let context=proof(&app,&thread,method).await;
        if method=="listMessageReactors" {assert_eq!(request(&app,&thread,method,&context).await["ok"],true);}
        let before=trace(&app).len();let old=app.core.host().running_account_token("metadata_fixture","owner").unwrap();
        app.core.host().stop_account("metadata_fixture","owner").await.unwrap();app.core.accounts().start("owner").await.unwrap();assert!(old.is_cancelled());
        let value=request(&app,&thread,method,&context).await;assert_eq!(value["ok"],false,"{method}: {value}");assert_ne!(value["error"]["outcomeUnknown"],true);assert_eq!(trace(&app).len(),before);
        assert_eq!(request(&app,&thread,"refreshMessageReactions",&Value::Null).await["ok"],true);app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn null_native_poll_and_reaction_replies_still_refuse_old_running_interval() {
    for (method,native) in [("votePoll","polls.vote"),("closePoll","polls.close"),("refreshPoll","messages.get.poll"),("refreshMessageReactions","messages.get.reaction"),("setMessageReactions","reactions.set")] {
        let (_root,app,thread)=fixture(&format!("null:{native}")).await;let context=proof(&app,&thread,method).await;let before=trace(&app).len();let caller=pending(app.clone(),thread.clone(),method,context);
        wait_for(||trace(&app).len()>before).await;app.core.host().stop_account("metadata_fixture","owner").await.unwrap();assert!(!caller.is_finished());app.core.accounts().start("owner").await.unwrap();release(&app).await;
        let value=caller.await.unwrap();assert_eq!(value["ok"],false,"{method}: {value}");assert_eq!(value["error"]["outcomeUnknown"]==true,mutation(method));assert_eq!(stored(&app,&thread,"poll-message").await.poll,Some(poll(false,false)));app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn real_four_jobs_keep_thread_ownership_and_busy_nonadmission_keeps_set_proof() {
    let (_root,app,parent)=fixture("hold:reactions.set").await;let mut prepared=Vec::new();
    for index in 0..5 {let thread=Thread {chat_id:format!("held-{index}"),..parent.clone()};seed(&app,&thread).await;let context=proof(&app,&thread,"setMessageReactions").await;prepared.push((thread,context));}
    let mut callers=Vec::new();for (thread,context) in prepared.iter().take(4) {callers.push(pending(app.clone(),thread.clone(),"setMessageReactions",context.clone()));}
    wait_for(||calls(&app,"reactions.set")==4).await;for caller in callers {caller.abort();let _=caller.await;}
    assert_eq!(app.pinned.slots.available_permits(),0);assert!(matches!(app.action_lock(&prepared[0].0).await,Err(Failure::Conflict)));
    assert_eq!(request(&app,&prepared[4].0,"setMessageReactions",&prepared[4].1).await["error"]["code"],"conflict");
    assert_eq!(request(&app,&parent,"refreshPoll",&Value::Null).await["error"]["code"],"conflict");
    release(&app).await;wait_for(||app.pinned.slots.available_permits()==JOBS as usize).await;
    let caller=pending(app.clone(),prepared[4].0.clone(),"setMessageReactions",prepared[4].1.clone());wait_for(||calls(&app,"reactions.set")==5).await;release(&app).await;assert_eq!(caller.await.unwrap()["ok"],true);
    assert_eq!(request(&app,&parent,"refreshPoll",&Value::Null).await["ok"],true);app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn lost_poll_caller_and_cancelled_shutdown_waiter_keep_actual_native_directory() {
    let (root,app,thread)=fixture("hold:polls.vote").await;let demo=app._demo.clone();let caller=pending(app.clone(),thread.clone(),"votePoll",Value::Null);wait_for(||calls(&app,"polls.vote")==1).await;caller.abort();let _=caller.await;
    let closing={let app=app.clone();tokio::spawn(async move{app.shutdown().await})};wait_for(||trace(&app).iter().any(|row|row.get("cancel").is_some())).await;
    assert!(!closing.is_finished());closing.abort();let _=closing.await;assert_eq!(app.pinned.slots.available_permits(),3);assert!(matches!(app.action_lock(&thread).await,Err(Failure::Conflict)));assert!(App::open(config(&root),None).await.is_err());
    release(&app).await;tokio::time::timeout(Duration::from_secs(5),app.shutdown()).await.unwrap();assert_eq!(app.pinned.slots.available_permits(),4);assert_eq!(stored(&app,&thread,"poll-message").await.poll,Some(poll(false,false)));drop(app);
    let reopened=App::open(config(&root),None).await.unwrap();reopened.shutdown().await;drop(reopened);drop(demo);
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_metadata_read_and_writer_drain_binding_after_lost_caller_and_removal() {
    for (phase,method) in [("metadata_check","refreshPoll"),("metadata_commit","setMessageReactions")] {
        let (_root,app,thread)=fixture("good").await;let context=proof(&app,&thread,method).await;let owner=app.core.accounts().storage_observation_for("owner").await.unwrap();let directory=app.core.host().config().state_dir("owner").parent().unwrap().to_owned();
        let gate=checkpoint(&app,phase);let caller=pending(app.clone(),thread.clone(),method,context);gate.reached().await;caller.abort();let _=caller.await;
        let removing={let app=app.clone();tokio::spawn(async move{app.core.accounts().remove("owner").await})};tokio::time::timeout(Duration::from_secs(5),owner.revocation().cancelled()).await.unwrap();
        assert!(!removing.is_finished());assert!(directory.is_dir());assert_eq!(app.pinned.slots.available_permits(),3);assert!(matches!(app.action_lock(&thread).await,Err(Failure::Conflict)));
        gate.release();tokio::time::timeout(Duration::from_secs(5),removing).await.unwrap().unwrap().unwrap();clear(&app);wait_for(||app.pinned.slots.available_permits()==4).await;assert!(!directory.exists());app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_canonical_metadata_callback_drains_when_shutdown_waiter_disappears() {
    let (root,app,thread)=fixture("good").await;let gate=checkpoint(&app,"metadata_commit");let caller=pending(app.clone(),thread,"votePoll",Value::Null);gate.reached().await;
    let closing={let app=app.clone();tokio::spawn(async move{app.shutdown().await})};tokio::time::timeout(Duration::from_secs(5),app.pinned.stop.cancelled()).await.unwrap();assert!(!closing.is_finished());closing.abort();let _=closing.await;
    assert!(App::open(config(&root),None).await.is_err());assert_eq!(app.pinned.slots.available_permits(),3);gate.release();assert_eq!(caller.await.unwrap()["error"]["outcomeUnknown"],true);clear(&app);tokio::time::timeout(Duration::from_secs(5),app.shutdown()).await.unwrap();assert_eq!(app.pinned.slots.available_permits(),4);
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_preflight_poll_gates_refuse_changed_closed_options_quiz_and_forwarding() {
    for change in ["closed","options","quiz","forward","unrelated"] {
        let (_root,app,thread)=fixture("good").await;let method=if change=="forward" {"closePoll"} else {"votePoll"};
        let gate=checkpoint(&app,"metadata_check");let caller=pending(app.clone(),thread.clone(),method,Value::Null);gate.reached().await;
        app.read(move|db| {let chat=ch_db::conversation_rowid(db.conn(),"owner","chat")?.unwrap();let mut row=ch_db::get_message(db.conn(),chat,"poll-message")?.unwrap();
            match change {
                "closed"=>row.poll.as_mut().unwrap().closed=true,
                "options"=>row.poll.as_mut().unwrap().options[1].id="changed".into(),
                "quiz"=>{let poll=row.poll.as_mut().unwrap();poll.quiz=true;poll.options[0].chosen=None;},
                "forward"=>row.forward_from=Some(serde_json::from_value(json!({"name":"Observed forward"})).unwrap()),
                _=>{row.text=Some("New text".into());row.read_by=Some(vec!["new".into()]);},
            }ch_db::update_message(db.conn(),&row)?;Ok(())
        }).await.unwrap();gate.release();let value=caller.await.unwrap();clear(&app);
        if change=="unrelated" {assert_eq!(value["ok"],true,"{value}");assert_eq!(stored(&app,&thread,"poll-message").await.text.as_deref(),Some("New text"));}
        else {assert_eq!(value["error"]["code"],"conflict","{change}: {value}");assert_ne!(value["error"]["outcomeUnknown"],true);assert_eq!(calls(&app,"polls.vote")+calls(&app,"polls.close"),0);}
        app.shutdown().await;
    }
}

fn nth_checkpoint(app:&App,phase:&'static str,nth:usize)->Checkpoint {
    let gate=Arc::new(Gate::default());let actual=gate.clone();let seen=AtomicUsize::new(0);
    *app.pinned.checkpoint.lock().unwrap()=Some(Arc::new(move|at|if at==phase && seen.fetch_add(1,Ordering::SeqCst)+1==nth {actual.hold();}));Checkpoint {gate}
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn final_null_snapshot_checks_original_control_after_actual_blocking_completion() {
    for (method,native) in [("votePoll","polls.vote"),("refreshPoll","messages.get.poll")] {
        let (_root,app,thread)=fixture(&format!("null:{native}")).await;
        // First metadata_check is preflight; the second is the real null-result
        // snapshot. Pause only after its callback and binding actually settle.
        let gate=nth_checkpoint(&app,"metadata_checked",2);let caller=pending(app.clone(),thread,method,Value::Null);
        wait_for(||!trace(&app).is_empty()).await;release(&app).await;gate.reached().await;
        app.core.host().stop_account("metadata_fixture","owner").await.unwrap();app.core.accounts().start("owner").await.unwrap();
        gate.release();let value=caller.await.unwrap();clear(&app);assert_eq!(value["ok"],false,"{method}: {value}");assert_eq!(value["error"]["outcomeUnknown"]==true,mutation(method));app.shutdown().await;
    }
}

fn observed_reactions(mine:bool)->Vec<Reaction> {vec![Reaction {key:ch_protocol::dto::ReactionKey::emoji("❤️"),count:u64::MAX,mine,my_count:None},Reaction {key:ch_protocol::dto::ReactionKey::paid(),count:5,mine:false,my_count:Some(0)}]}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn canonical_reaction_order_does_not_consume_valid_proof_or_truncate_native_u64() {
    let (_root,app,thread)=fixture("good").await;let context=proof(&app,&thread,"setMessageReactions").await;assert_eq!(context["snapshot"]["items"][0]["count"],u64::MAX.to_string());
    let row=stored(&app,&thread,"message").await;app.read(move|db| {let mut reactions=observed_reactions(false);reactions.reverse();ch_db::set_reactions(db.conn(),row.id,&reactions)?;Ok(())}).await.unwrap();
    let value=request(&app,&thread,"setMessageReactions",&context).await;assert_eq!(value["ok"],true,"{value}");assert_eq!(value["value"]["snapshot"]["items"][0]["count"],u64::MAX.to_string());
    let rows=baseline(&app,&thread).await;assert_eq!(rows.iter().find(|row|row.key=="e:❤️").unwrap().count,-1);assert_eq!(rows.iter().find(|row|row.key=="paid").unwrap().my_count,Some(0));app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_metadata_effects_converge_with_early_echo_but_never_overwrite_third_observation() {
    for (method,matching) in [("votePoll",true),("votePoll",false),("setMessageReactions",true),("setMessageReactions",false)] {
        let (_root,app,thread)=fixture("good").await;let context=proof(&app,&thread,method).await;
        let gate=checkpoint(&app,"metadata_reply");let caller=pending(app.clone(),thread.clone(),method,context);gate.reached().await;
        let is_poll=method=="votePoll";let message:Message=serde_json::from_value(json!({"id":if is_poll {"poll-message"}else{"message"},"chat_id":"chat","direction":if is_poll {"out"}else{"in"},"sent_at":"1970-01-01T00:00:00.001Z",
            "poll":if is_poll {Some(poll(true,!matching))}else{None},"reactions":if is_poll {None}else{let mut rows=observed_reactions(true);if !matching {rows[0].count=9;}Some(rows)}})).unwrap();
        app.core.ingest().with_ingest(move|ing|ing.apply_edited("metadata_fixture","owner",&message)).await.unwrap().unwrap();
        let id=message_id(&thread,method);let before=stored(&app,&thread,id).await;let before_reactions=baseline(&app,&thread).await;
        gate.release();let value=caller.await.unwrap();clear(&app);
        if matching {assert_eq!(value["ok"],true,"{method}: {value}");}else {assert_eq!(value["error"]["outcomeUnknown"],true,"{method}: {value}");}
        assert_eq!(stored(&app,&thread,id).await,before);assert_eq!(baseline(&app,&thread).await,before_reactions);
        app.read(move|db| {assert!(ch_db::list_message_versions(db.conn(),before.id)?.is_empty());Ok(())}).await.unwrap();app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn metadata_only_projection_preserves_unrelated_content_labels_reads_pins_and_other_metadata() {
    for method in ["votePoll","setMessageReactions"] {
        let (_root,app,thread)=fixture("good").await;let context=proof(&app,&thread,method).await;let gate=checkpoint(&app,"metadata_reply");let caller=pending(app.clone(),thread.clone(),method,context);gate.reached().await;
        let id=message_id(&thread,method);app.read(move|db| {let chat=ch_db::conversation_rowid(db.conn(),"owner","chat")?.unwrap();let mut row=ch_db::get_message(db.conn(),chat,id)?.unwrap();
            row.text=Some("Newest text".into());row.entities=Some(vec![serde_json::from_value(json!({"type":"bold","offset":0,"length":6})).unwrap()]);row.views=Some(99);row.read_by=Some(vec!["new-reader".into()]);row.sender_name=Some("New label".into());row.is_pinned=Some(true);row.sender_id=Some("enriched".into());
            if method=="setMessageReactions" {row.poll=Some(poll(false,false));}ch_db::update_message(db.conn(),&row)?;
            if method=="votePoll" {ch_db::set_reactions(db.conn(),row.id,&observed_reactions(false))?;}Ok(())
        }).await.unwrap();gate.release();let value=caller.await.unwrap();clear(&app);assert_eq!(value["ok"],true,"{method}: {value}");let row=stored(&app,&thread,id).await;
        assert_eq!(row.text.as_deref(),Some("Newest text"));assert_eq!(row.views,Some(99));assert_eq!(row.read_by,Some(vec!["new-reader".into()]));assert_eq!(row.sender_name.as_deref(),Some("New label"));assert_eq!(row.sender_id.as_deref(),Some("enriched"));assert_eq!(row.is_pinned,Some(true));assert_eq!(row.entities.as_ref().unwrap()[0].length,6);
        if method=="votePoll" {assert_eq!(baseline_poll(&app,row.id).await.len(),2);}else {assert_eq!(row.poll,Some(poll(false,false)));}
        app.read(move|db| {assert!(ch_db::list_message_versions(db.conn(),row.id)?.is_empty());Ok(())}).await.unwrap();app.shutdown().await;
    }
}
async fn baseline_poll(app:&App,id:i64)->Vec<ReactionRow> {app.read(move|db|Ok(ch_db::list_reactions(db.conn(),id)?)).await.unwrap()}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn real_sql_trigger_failures_roll_back_observed_effect_and_mutations_are_unknown() {
    for method in ["votePoll","setMessageReactions","refreshPoll","refreshMessageReactions"] {
        let (_root,app,thread)=fixture("good").await;let context=proof(&app,&thread,method).await;let before=stored(&app,&thread,message_id(&thread,method)).await;let before_reactions=baseline(&app,&thread).await;
        app.read(move|db| {let sql=if method.contains("Poll") {"CREATE TRIGGER metadata_fail BEFORE UPDATE ON message WHEN NEW.poll_json IS NOT OLD.poll_json BEGIN SELECT RAISE(ABORT,'fixture rollback'); END"}else{"CREATE TRIGGER metadata_fail BEFORE INSERT ON message_reaction BEGIN SELECT RAISE(ABORT,'fixture rollback'); END"};db.conn().execute_batch(sql).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap();
        let value=request(&app,&thread,method,&context).await;assert_eq!(value["ok"],false,"{method}: {value}");assert_eq!(value["error"]["outcomeUnknown"]==true,mutation(method));assert_eq!(stored(&app,&thread,message_id(&thread,method)).await,before);assert_eq!(baseline(&app,&thread).await,before_reactions);app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn native_unknown_marker_wins_over_forbidden_without_leaking_native_details() {
    for (method,native) in [("votePoll","polls.vote"),("setMessageReactions","reactions.set")] {
        let (_root,app,thread)=fixture(&format!("unknown-marker:{native}")).await;let context=proof(&app,&thread,method).await;let value=request(&app,&thread,method,&context).await;
        assert_eq!(value["error"]["outcomeUnknown"],true,"{value}");assert!(!value.to_string().contains("Private fixture"));app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_plugin_capability_replacement_refuses_received_poll_and_reaction_replies() {
    for method in ["refreshPoll","setMessageReactions","listMessageReactors"] {
        let (_root,app,thread)=fixture("good").await;let context=proof(&app,&thread,method).await;let old=app.core.host().plugin_state("metadata_fixture").unwrap().capabilities().unwrap().clone();
        let gate=checkpoint(&app,"metadata_reply");let caller=pending(app.clone(),thread.clone(),method,context);gate.reached().await;app.core.host().restart_plugin("metadata_fixture").await.unwrap();
        // Restart acknowledges lifecycle intent before the new handshake. Wait
        // for actual capabilities, retaining the original Arc as the witness.
        wait_for(||app.core.host().plugin_state("metadata_fixture").and_then(|state|state.capabilities().cloned()).is_some_and(|caps|!Arc::ptr_eq(&old,&caps))).await;
        let fresh=app.core.host().plugin_state("metadata_fixture").unwrap().capabilities().unwrap().clone();assert!(!Arc::ptr_eq(&old,&fresh));
        gate.release();let value=caller.await.unwrap();clear(&app);assert_eq!(value["ok"],false,"{method}: {value}");assert_eq!(value["error"]["outcomeUnknown"]==true,mutation(method));app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn reaction_capture_bounds_actual_sql_rows_without_restricting_poll_refresh() {
    let (_root,app,thread)=fixture("good").await;
    app.read(|db| {let chat=ch_db::conversation_rowid(db.conn(),"owner","chat")?.unwrap();let rows=(0..129).map(|index|Reaction {key:ch_protocol::dto::ReactionKey::custom(index.to_string()),count:1,mine:false,my_count:None}).collect::<Vec<_>>();
        for id in ["message","poll-message"] {let row=ch_db::get_message(db.conn(),chat,id)?.unwrap();ch_db::set_reactions(db.conn(),row.id,&rows)?;}Ok(())
    }).await.unwrap();
    let value=request(&app,&thread,"refreshMessageReactions",&Value::Null).await;assert_eq!(value["error"]["code"],"unsupported");assert_eq!(calls(&app,"messages.get"),0);
    let value=request(&app,&thread,"refreshPoll",&Value::Null).await;assert_eq!(value["ok"],true,"{value}");let row=stored(&app,&thread,"poll-message").await;assert_eq!(baseline_poll(&app,row.id).await.len(),129);app.shutdown().await;
}
