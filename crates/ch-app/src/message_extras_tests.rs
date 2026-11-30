//! Actual isolated Host/SQLite reads, source fences and owned callback lifetimes.
use super::*;
use crate::App;
use ch_core::{host::MemorySecretStore,runtime::{CoreConfig,NewAccount,SpecDefaults}};
use std::{path::{Path,PathBuf},sync::{Condvar,atomic::AtomicUsize}};
fn config(root:&Path)->CoreConfig {
    let mut config=CoreConfig::new(root,Arc::new(MemorySecretStore::new()));config.host.env.insert("CH_EXTRA_TRACE".into(),root.join("trace.jsonl").to_string_lossy().into_owned());
    for key in ["CH_DATA_DIR","HOME","XDG_CONFIG_HOME","XDG_DATA_HOME","XDG_STATE_HOME","XDG_CACHE_HOME","XDG_RUNTIME_DIR"] {let path=root.join(key);std::fs::create_dir_all(&path).unwrap();config.host.env.insert(key.into(),path.to_string_lossy().into_owned());}config
}
async fn fixture(mode:&str)->(PathBuf,Arc<App>,Thread,Value) {
    let temp=tempfile::tempdir().unwrap();let root=temp.path().to_owned();let folder=root.join("plugins/extras_fixture");std::fs::create_dir_all(&folder).unwrap();let script=Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/message_extras_plugin.py");
    std::fs::write(folder.join("plugin.json"),json!({"id":"extras_fixture","name":"Synthetic message reads","version":"0.0.1","api_version":"1.0.0","entry":["python3","-B","-s",script,mode],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
    let app=Arc::new(App::open(config(&root),Some(temp)).await.unwrap());app.core.accounts().set_spec_defaults(SpecDefaults {ghost:true,..Default::default()});app.core.accounts().add(NewAccount::new("extras_fixture").id("owner")).await.unwrap();
    ready(&app,mode!="unknown-self").await;
    let thread=Thread {account_id:"owner".into(),chat_id:"chat".into(),topic_id:Some("topic".into())};let selection=seed(&app,&thread).await;(root,app,thread,selection)
}
async fn ready(app:&App,known_self:bool) {
    wait_for(||app.core.host().account("extras_fixture","owner").is_some_and(|info|info.state==ch_protocol::events::AccountState::Connected&&(!known_self||info.me.is_some()))).await;
    step("committed startup",async {loop {
        if app.read(move|db|Ok(ch_db::get_account(db.conn(),"owner")?.is_some_and(|row|row.state=="connected"&&row.me_user_id.as_deref()==if known_self {Some("self")}else{None}))).await.unwrap() {break;}
        tokio::task::yield_now().await;
    }}).await;
}
async fn seed(app:&App,thread:&Thread)->Value {
    let scope=thread.clone();let row=app.core.ingest().with_ingest(move|ingest|->ch_db::Result<i64> {
        let tx=ingest.db().transaction()?;
        let chat=ch_db::insert_conversation(&tx,&ConversationRow {account_id:scope.account_id,chat_id:scope.chat_id,kind:"group".into(),created_at:1,..Default::default()})?;
        ch_db::insert_topic(&tx,&TopicRow {conversation_id:chat,topic_id:"topic".into(),created_at:1,..Default::default()})?;
        let row=ch_db::insert_message(&tx,&ch_db::MessageRow {conversation_id:chat,message_id:"message".into(),topic_id:Some("topic".into()),direction:"in".into(),sender_id:Some("peer".into()),text:Some("😀 Source <text>".into()),entities:Some(vec![serde_json::from_value(json!({"type":"bold","offset":0,"length":2})).unwrap()]),sent_at:1,created_at:1,..Default::default()})?;
        tx.commit()?;Ok(row)
    }).await.unwrap().unwrap();let page=call(app,"history",json!({"thread":thread,"window":{"kind":"latest"},"limit":32})).await;assert_eq!(page["ok"],true,"{page}");json!({"messageId":"message","rowKey":row.to_string(),"ownerContext":page["value"]["ownerContext"]})
}
async fn call(app:&App,method:&str,params:Value)->Value {app.request(json!({"method":method,"params":params})).await}
async fn read(app:&App,thread:&Thread,selection:&Value,translate:bool)->Value {call(app,if translate {"translateMessage"}else{"listMessageReaders"},if translate {json!({"thread":thread,"selection":selection,"toLanguage":"ru"})}else{json!({"thread":thread,"selection":selection})}).await}
fn pending(app:Arc<App>,thread:Thread,selection:Value,translate:bool)->JoinHandle<Value> {tokio::spawn(async move{read(&app,&thread,&selection,translate).await})}
fn method(translate:bool)->&'static str {if translate {"messages.translate"}else{"messages.seen_by"}}
async fn control(app:&App,chat:&str) {let _:Value=app.core.host().call("extras_fixture","messages.fetch_recent",&json!({"account_id":"owner","chat_id":chat,"limit":1})).await.unwrap();}
fn trace(app:&App)->Vec<Value> {std::fs::read_to_string(app.core.data_dir().join("trace.jsonl")).unwrap_or_default().lines().map(|line|serde_json::from_str(line).unwrap()).collect()}
fn calls(app:&App,method:&str)->usize {trace(app).iter().filter(|row|row["method"]==method).count()}
async fn wait_for(mut condition:impl FnMut()->bool) {step("observation",async {while !condition() {tokio::task::yield_now().await;}}).await;}
async fn step<T>(name:&str,future:impl std::future::Future<Output=T>)->T {tokio::time::timeout(Duration::from_secs(5),future).await.unwrap_or_else(|_|panic!("message read step timed out: {name}"))}
#[derive(Default)] struct Gate {count:AtomicUsize,open:Mutex<bool>,wake:Condvar}
impl Gate {fn hold(&self) {self.count.fetch_add(1,Ordering::SeqCst);let mut open=lock(&self.open);while !*open {open=self.wake.wait(open).unwrap_or_else(std::sync::PoisonError::into_inner);}}fn release(&self) {*lock(&self.open)=true;self.wake.notify_all();}async fn reached(&self) {wait_for(||self.count.load(Ordering::SeqCst)>0).await;}}
struct Checkpoint {gate:Arc<Gate>}
impl std::ops::Deref for Checkpoint {type Target=Gate;fn deref(&self)->&Gate {&self.gate}}
impl Drop for Checkpoint {fn drop(&mut self) {self.gate.release();}}
fn checkpoint(app:&App,phase:&'static str,nth:usize)->Checkpoint {let gate=Arc::new(Gate::default());let actual=gate.clone();let seen=AtomicUsize::new(0);*app.pinned.checkpoint.lock().unwrap()=Some(Arc::new(move|at|if at==phase&&seen.fetch_add(1,Ordering::SeqCst)+1==nth {actual.hold();}));Checkpoint {gate}}
fn clear(app:&App) {*app.pinned.checkpoint.lock().unwrap()=None;}
fn failed(value:&Value) {assert_eq!(value["ok"],false,"{value}");assert_ne!(value["error"]["outcomeUnknown"],true);assert!(value.get("value").is_none());assert!(!value.to_string().contains("private-secret"));}
async fn snapshot(app:&App)->(Vec<ch_db::HandleRow>,ConversationRow,TopicRow,ch_db::MessageRow) {
    app.read(|db| {let parent=ch_db::get_conversation(db.conn(),"owner","chat")?.unwrap();let topic=ch_db::get_topic(db.conn(),parent.id,"topic")?.unwrap();let message=ch_db::get_message(db.conn(),parent.id,"message")?.unwrap();
        for table in ["outbox","message_version","message_reaction"] {let count:i64=db.conn().query_row(&format!("SELECT count(*) FROM {table}"),[],|row|row.get(0)).map_err(ch_db::Error::from)?;assert_eq!(count,0,"{table}");}
        assert_eq!(db.conn().query_row("SELECT count(*) FROM message",[],|row|row.get::<_,i64>(0)).map_err(ch_db::Error::from)?,1);
        assert_eq!(db.conn().query_row("SELECT count(*) FROM conversation",[],|row|row.get::<_,i64>(0)).map_err(ch_db::Error::from)?,1);Ok((ch_db::list_handles(db.conn(),"owner")?,parent,topic,message))
    }).await.unwrap()
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_two_reads_preserve_literal_nullable_fields_and_leave_all_cached_rows_unchanged() {
    let (_root,app,thread,selection)=fixture("good").await;let before=snapshot(&app).await;
    let readers=read(&app,&thread,&selection,false).await;assert_eq!(readers["ok"],true,"{readers}");let value=&readers["value"];assert_eq!(value.as_object().unwrap().len(),3);assert_eq!(value["source"],json!(thread));assert_eq!(value["sourceMessageId"],"message");assert_eq!(value["users"][0],json!({"userId":"9223372036854775807","name":"Literal <reader> & text","at":"-1"}));assert_eq!(value["users"][1],json!({"userId":"2","name":null,"at":null}));
    let translated=read(&app,&thread,&selection,true).await;assert_eq!(translated["ok"],true,"{translated}");let value=&translated["value"];assert_eq!(value.as_object().unwrap().len(),6);assert_eq!(value["source"],json!(thread));assert_eq!(value["sourceMessageId"],"message");assert_eq!(value["toLanguage"],"ru");assert_eq!(value["text"],"😀 Literal <translation> & text");assert_eq!(value["entities"],json!([{"type":"bold","offset":0,"length":2}]));assert!(value["fromLanguage"].is_null());assert!(!value.to_string().contains("private-secret"));
    let requests=trace(&app);assert_eq!(requests.len(),2);assert_eq!(requests[0]["params"],json!({"account_id":"owner","chat_id":"chat","message_id":"message"}));assert_eq!(requests[1]["params"],json!({"account_id":"owner","chat_id":"chat","message_id":"message","to_language":"ru"}));assert_eq!(snapshot(&app).await,before);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn observed_empty_results_zero_date_and_native_language_tags_stay_honest() {
    let (_root,app,thread,selection)=fixture("empty").await;let readers=read(&app,&thread,&selection,false).await;assert_eq!(readers["ok"],true);assert_eq!(readers["value"]["users"],json!([]));let translated=read(&app,&thread,&selection,true).await;assert_eq!(translated["ok"],true);assert_eq!(translated["value"]["text"],"");assert_eq!(translated["value"]["entities"],json!([]));app.shutdown().await;
    for (mode,language) in [("zero-date",None),("observed-language",Some("pt-BR")),("und-language",Some("und")),("empty-entities",None)] {let (_root,app,thread,selection)=fixture(mode).await;let value=read(&app,&thread,&selection,mode!="zero-date").await;assert_eq!(value["ok"],true,"{value}");if mode=="zero-date" {assert!(value["value"]["users"][0]["at"].is_null());}else{assert_eq!(value["value"]["fromLanguage"],json!(language));}app.shutdown().await;}
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn malformed_duplicate_noncanonical_or_excessive_readers_fail_the_entire_observation() {
    for mode in ["missing","null","duplicate","zero-id","negative-id","overflow-id","leading-id","foreign-id","bad-date","many-readers","large-name","large-projection","denied","unknown-marker"] {let (_root,app,thread,selection)=fixture(mode).await;failed(&read(&app,&thread,&selection,false).await);assert_eq!(calls(&app,"messages.seen_by"),1);app.shutdown().await;}
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn malformed_oversized_translation_and_unknown_or_split_utf16_spans_are_never_partially_projected() {
    for mode in ["missing","null","large-text","many-entities","split-surrogate","overflow-span","unknown-entity","large-extra","large-projection","bad-language","wide-language","denied","unknown-marker"] {let (_root,app,thread,selection)=fixture(mode).await;failed(&read(&app,&thread,&selection,true).await);assert_eq!(calls(&app,"messages.translate"),1);app.shutdown().await;}
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn exact_target_language_and_genuine_history_selection_are_required_before_dispatch() {
    let (_root,app,thread,selection)=fixture("good").await;
    for language in ["","RU"," ru","rus","ru-RU","r1","éé"] {let value=call(&app,"translateMessage",json!({"thread":thread,"selection":selection,"toLanguage":language})).await;assert_eq!(value["error"]["code"],"unsupported");}
    for params in [json!({"thread":thread,"selection":selection}),json!({"thread":thread,"selection":selection,"toLanguage":null}),json!({"thread":thread,"selection":selection,"toLanguage":"ru","unknown":true})] {assert_eq!(call(&app,"translateMessage",params).await["error"]["code"],"invalid_request");}
    for field in ["rowKey","ownerContext"] {let mut forged=selection.clone();forged[field]=if field=="rowKey" {json!("999")}else{json!({"accountId":"owner","sessionId":"foreign","contextToken":"foreign"})};for translate in [false,true] {failed(&read(&app,&thread,&forged,translate).await);}}
    assert!(trace(&app).is_empty());app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn missing_caps_or_self_and_unconfirmed_sources_do_not_dispatch_reads() {
    for mode in ["no-caps","unknown-self"] {let (_root,app,thread,selection)=fixture(mode).await;for translate in [false,true] {failed(&read(&app,&thread,&selection,translate).await);}assert!(trace(&app).is_empty());app.shutdown().await;}
    for sql in ["UPDATE message SET deleted_at=1","UPDATE message SET is_scheduled=1","UPDATE message SET delivery='sending'","UPDATE message SET delivery='failed'","UPDATE message SET direction='unknown'","UPDATE topic SET is_gone=1"] {let (_root,app,thread,selection)=fixture("good").await;app.read(move|db| {db.conn().execute(sql,[]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap();for translate in [false,true] {failed(&read(&app,&thread,&selection,translate).await);}assert!(trace(&app).is_empty());app.shutdown().await;}
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn source_translation_bytes_and_entities_are_bounded_before_any_native_dispatch() {
    for change in ["missing","empty","large","surrogate","unknown"] {let (_root,app,thread,selection)=fixture("good").await;app.read(move|db| {let parent=ch_db::get_conversation(db.conn(),"owner","chat")?.unwrap();let mut row=ch_db::get_message(db.conn(),parent.id,"message")?.unwrap();match change {"missing"=>row.text=None,"empty"=>row.text=Some(String::new()),"large"=>row.text=Some("x".repeat(TEXT_BYTES+1)),"surrogate"=>row.entities=Some(vec![serde_json::from_value(json!({"type":"bold","offset":1,"length":1})).unwrap()]),_=>row.entities=Some(vec![serde_json::from_value(json!({"type":"future","offset":0,"length":0})).unwrap()])}ch_db::update_message(db.conn(),&row)?;Ok(())}).await.unwrap();failed(&read(&app,&thread,&selection,true).await);assert_eq!(calls(&app,"messages.translate"),0);assert_eq!(read(&app,&thread,&selection,false).await["ok"],true,"readers do not depend on text representation");app.shutdown().await;}
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn senderless_confirmed_sources_and_actual_topics_from_whole_chat_work_without_sender_inference() {
    let (_root,app,thread,selection)=fixture("good").await;app.read(|db| {db.conn().execute("UPDATE message SET sender_id=NULL",[]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap();let whole=Thread {topic_id:None,..thread};for translate in [false,true] {assert_eq!(read(&app,&whole,&selection,translate).await["ok"],true);}
    let gate=checkpoint(&app,"message_extra_reply",1);let pending=pending(app.clone(),whole,selection,true);gate.reached().await;app.read(|db| {db.conn().execute("UPDATE topic SET created_at=created_at+1",[]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap();gate.release();failed(&pending.await.unwrap());clear(&app);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn original_parent_row_topic_and_message_identity_remain_bound_after_native_reply() {
    for translate in [false,true] {for sql in ["UPDATE conversation SET created_at=created_at+1","UPDATE message SET created_at=created_at+1","UPDATE topic SET created_at=created_at+1","UPDATE message SET sent_at=sent_at+1","UPDATE message SET sender_id='replacement'","UPDATE message SET direction='out'","UPDATE message SET topic_id=NULL"] {let (_root,app,thread,selection)=fixture("good").await;let gate=checkpoint(&app,"message_extra_reply",1);let pending=pending(app.clone(),thread,selection,translate);gate.reached().await;app.read(move|db| {db.conn().execute(sql,[]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap();gate.release();failed(&pending.await.unwrap());clear(&app);app.shutdown().await;}}
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn translation_rechecks_text_and_formatting_before_dispatch_and_after_reply_without_timestamps() {
    for phase in ["message_extra_projection","message_extra_reply"] {for sql in ["UPDATE message SET text='Newer literal body'","UPDATE message SET entities_json='[]'"] {let (_root,app,thread,selection)=fixture("good").await;let gate=checkpoint(&app,phase,1);let pending=pending(app.clone(),thread,selection,true);gate.reached().await;app.read(move|db| {db.conn().execute(sql,[]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap();gate.release();failed(&pending.await.unwrap());clear(&app);assert_eq!(calls(&app,"messages.translate"),usize::from(phase=="message_extra_reply"));app.shutdown().await;}}
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn original_run_capabilities_and_self_are_checked_even_after_an_actual_native_reply() {
    for change in ["run","caps","self","scope"] {let (_root,app,thread,selection)=fixture("good").await;let gate=checkpoint(&app,"message_extra_reply",1);let old_caps=app.core.host().plugin_state("extras_fixture").and_then(|state|state.capabilities().cloned()).unwrap();let pending=pending(app.clone(),thread,selection,true);gate.reached().await;
        match change {"run"=>{app.core.host().stop_account("extras_fixture","owner").await.unwrap();app.core.accounts().start("owner").await.unwrap();ready(&app,true).await;},"caps"=>{app.core.host().restart_plugin("extras_fixture").await.unwrap();wait_for(||app.core.host().plugin_state("extras_fixture").and_then(|state|state.capabilities().cloned()).is_some_and(|caps|!Arc::ptr_eq(&caps,&old_caps))).await;},"self"=>{control(&app,"fixture-new-self").await;wait_for(||app.core.host().account("extras_fixture","owner").and_then(|info|info.me).is_some_and(|me|me.id=="replacement-self")).await;},_=>lock(&app.pinned.user_controls).invalidate_account("owner")}
        gate.release();failed(&pending.await.unwrap());clear(&app);app.shutdown().await;
    }
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn held_reply_does_not_adopt_an_equal_birth_recreated_owner_with_a_real_fresh_target() {
    let (_root,app,thread,selection)=fixture("good").await;let old=app.core.accounts().storage_observation_for("owner").await.unwrap();let birth=old.owner().created_at;let gate=checkpoint(&app,"message_extra_reply",1);let pending=pending(app.clone(),thread.clone(),selection,true);gate.reached().await;
    step("remove original",app.core.accounts().remove("owner")).await.unwrap();step("add replacement",app.core.accounts().add(NewAccount::new("extras_fixture").id("owner"))).await.unwrap();ready(&app,true).await;
    app.read(move|db| {db.conn().execute("UPDATE account SET created_at=?1 WHERE account_id='owner'",[birth]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap();let fresh=step("replacement History",seed(&app,&thread)).await;let current=app.core.accounts().storage_observation_for("owner").await.unwrap();assert_eq!(old.owner().created_at,current.owner().created_at);assert_ne!(old,current);
    gate.release();failed(&pending.await.unwrap());clear(&app);assert_eq!(read(&app,&thread,&fresh,true).await["ok"],true);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn four_actual_readers_after_caller_loss_hold_the_shared_pool_until_native_settlement() {
    let (_root,app,thread,selection)=fixture("hold:messages.seen_by").await;let mut callers=Vec::new();for _ in 0..4 {callers.push(pending(app.clone(),thread.clone(),selection.clone(),false));}wait_for(||calls(&app,"messages.seen_by")==4).await;
    for caller in callers {caller.abort();let _=caller.await;}assert_eq!(app.pinned.slots.available_permits(),0);assert_eq!(read(&app,&thread,&selection,true).await["error"]["code"],"conflict");assert_eq!(calls(&app,"messages.translate"),0);
    control(&app,"fixture-release").await;wait_for(||app.pinned.slots.available_permits()==4).await;assert_eq!(read(&app,&thread,&selection,true).await["ok"],true);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn finite_whole_read_deadline_signals_cancel_but_keeps_its_actual_slot_until_reply() {
    let (_root,app,thread,selection)=fixture("hold:messages.translate").await;let selection:crate::replies::Selection=serde_json::from_value(selection).unwrap();let owner=app.text_admissions.replies.resolve("owner",&selection).unwrap();let original=app.pinned.bot_original(owner).unwrap();
    let job=Job {original,thread,selection,language:Some("ru".into()),deadline:Deadline::now()+Duration::from_secs(1)};let caller={let service=app.pinned.clone();tokio::spawn(async move{service.admit(crate::pinned::Job::MessageExtra(Box::new(job))).await})};wait_for(||calls(&app,"messages.translate")==1).await;wait_for(||trace(&app).iter().any(|row|row.get("cancel").is_some())).await;
    assert!(!caller.is_finished());assert_eq!(app.pinned.slots.available_permits(),3);control(&app,"fixture-release").await;let failure=step("timed read actual settlement",caller).await.unwrap().unwrap_err();failed(&failure.reply());wait_for(||app.pinned.slots.available_permits()==4).await;app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn final_projection_retains_real_owner_binding_after_lost_caller_and_remove_waits_for_it() {
    let (_root,app,thread,selection)=fixture("good").await;let owner=app.core.accounts().storage_observation_for("owner").await.unwrap();let gate=checkpoint(&app,"message_extra_projection",2);let caller=pending(app.clone(),thread,selection,true);gate.reached().await;caller.abort();let _=caller.await;
    let removing={let core=app.core.clone();tokio::spawn(async move{core.accounts().remove("owner").await})};step("original revoked",owner.revocation().cancelled()).await;assert!(!removing.is_finished());assert_eq!(app.pinned.slots.available_permits(),3);gate.release();step("actual binding drain",removing).await.unwrap().unwrap();clear(&app);wait_for(||app.pinned.slots.available_permits()==4).await;app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn projected_result_rechecks_live_original_run_after_callback_completion() {
    let (_root,app,thread,selection)=fixture("good").await;let gate=checkpoint(&app,"message_extra_projected",2);let caller=pending(app.clone(),thread,selection,false);gate.reached().await;app.core.host().stop_account("extras_fixture","owner").await.unwrap();app.core.accounts().start("owner").await.unwrap();ready(&app,true).await;gate.release();failed(&caller.await.unwrap());clear(&app);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn final_sql_failure_returns_no_partial_read_and_restores_test_storage_for_shutdown() {
    let (_root,app,thread,selection)=fixture("good").await;let gate=checkpoint(&app,"message_extra_reply",1);let caller=pending(app.clone(),thread,selection,true);gate.reached().await;app.read(|db| {db.conn().execute("ALTER TABLE topic RENAME TO unavailable_topic",[]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap();gate.release();failed(&caller.await.unwrap());clear(&app);app.read(|db| {db.conn().execute("ALTER TABLE unavailable_topic RENAME TO topic",[]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap();app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn shutdown_waiter_and_caller_loss_cannot_release_the_live_native_read_or_directory_early() {
    let (root,app,thread,selection)=fixture("hold:messages.translate").await;let demo=app._demo.clone();let caller=pending(app.clone(),thread,selection,true);wait_for(||calls(&app,"messages.translate")==1).await;caller.abort();let _=caller.await;
    let closing={let app=app.clone();tokio::spawn(async move{app.shutdown().await})};wait_for(||trace(&app).iter().any(|row|row.get("cancel").is_some())).await;assert!(!closing.is_finished());closing.abort();let _=closing.await;assert_eq!(app.pinned.slots.available_permits(),3);assert!(App::open(config(&root),None).await.is_err());
    control(&app,"fixture-release").await;step("actual shutdown drain",app.shutdown()).await;assert_eq!(app.pinned.slots.available_permits(),4);drop(app);let reopened=App::open(config(&root),None).await.unwrap();reopened.shutdown().await;drop(reopened);drop(demo);
}
