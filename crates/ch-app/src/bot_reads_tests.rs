//! Real isolated NDJSON Host jobs, source proofs and bounded final callbacks.
use super::*;
use crate::App;
use ch_core::{host::MemorySecretStore,runtime::{CoreConfig,NewAccount,SpecDefaults}};
use ch_protocol::events::AccountState;
use std::{path::{Path,PathBuf},sync::{Condvar,atomic::AtomicUsize}};
fn config(root:&Path)->CoreConfig {
    let mut config=CoreConfig::new(root,Arc::new(MemorySecretStore::new()));config.host.env.insert("CH_BOT_TRACE".into(),root.join("trace.jsonl").to_string_lossy().into_owned());
    for key in ["CH_DATA_DIR","HOME","XDG_CONFIG_HOME","XDG_DATA_HOME","XDG_STATE_HOME","XDG_CACHE_HOME","XDG_RUNTIME_DIR"] {let path=root.join(key);std::fs::create_dir_all(&path).unwrap();config.host.env.insert(key.into(),path.to_string_lossy().into_owned());}config
}
async fn fixture(mode:&str)->(PathBuf,Arc<App>,Thread,Value) {
    let temp=tempfile::tempdir().unwrap();let root=temp.path().to_owned();let folder=root.join("plugins/bot_fixture");std::fs::create_dir_all(&folder).unwrap();let script=Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/bot_reads_plugin.py");
    std::fs::write(folder.join("plugin.json"),json!({"id":"bot_fixture","name":"Synthetic bot reads","version":"0.0.1","api_version":"1.0.0","entry":["python3","-B","-s",script,mode],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
    let app=Arc::new(App::open(config(&root),Some(temp)).await.unwrap());app.core.accounts().set_spec_defaults(SpecDefaults {ghost:true,..Default::default()});app.core.accounts().add(NewAccount::new("bot_fixture").id("owner")).await.unwrap();
    wait_for(||app.core.host().account("bot_fixture","owner").is_some_and(|info|info.state==AccountState::Connected&&(mode=="unknown-self"||info.me.is_some()))).await;
    let thread=Thread {account_id:"owner".into(),chat_id:"chat".into(),topic_id:Some("topic".into())};let selection=seed(&app,&thread,mode=="senderless",mode=="broadcast").await;(root,app,thread,selection)
}
async fn seed(app:&App,thread:&Thread,senderless:bool,broadcast:bool)->Value {
    let scope=thread.clone();let row=app.core.ingest().with_ingest(move|ingest|->ch_db::Result<i64> {
        let tx=ingest.db().transaction()?;
        let chat=ch_db::insert_conversation(&tx,&ConversationRow {account_id:scope.account_id,chat_id:scope.chat_id,kind:if broadcast {"channel"}else{"group"}.into(),created_at:1,..Default::default()})?;
        ch_db::insert_topic(&tx,&TopicRow {conversation_id:chat,topic_id:"topic".into(),created_at:1,..Default::default()})?;
        let row=ch_db::insert_message(&tx,&ch_db::MessageRow {conversation_id:chat,message_id:"message".into(),topic_id:Some("topic".into()),direction:"in".into(),sender_id:if senderless {None}else{Some("bot".into())},sent_at:1,created_at:1,..Default::default()})?;
        tx.commit()?;Ok(row)
    }).await.unwrap().unwrap();let page=call(app,"history",json!({"thread":thread,"window":{"kind":"latest"},"limit":32})).await;assert_eq!(page["ok"],true,"{page}");json!({"messageId":"message","rowKey":row.to_string(),"ownerContext":page["value"]["ownerContext"]})
}
async fn call(app:&App,method:&str,params:Value)->Value {app.request(json!({"method":method,"params":params})).await}
async fn lookup(app:&App)->Value {call(app,"lookupUsername",json!({"accountId":"owner","username":"@private-query"})).await}
async fn commands(app:&App,thread:&Thread,selection:&Value,scope:&str)->Value {call(app,"listBotCommands",json!({"source":{"kind":"sender","thread":thread,"selection":selection,"scope":scope}})).await}
async fn lookup_commands(app:&App,context:&Value)->Value {call(app,"listBotCommands",json!({"source":{"kind":"lookup","accountId":"owner","botContext":context}})).await}
async fn replies(app:&App,thread:&Thread,selection:&Value,cursor:Value)->Value {call(app,"listMessageReplies",json!({"thread":thread,"selection":selection,"limit":32,"cursor":cursor})).await}
fn pending_commands(app:Arc<App>,thread:Thread,selection:Value)->JoinHandle<Value> {tokio::spawn(async move{commands(&app,&thread,&selection,"private").await})}
fn pending_replies(app:Arc<App>,thread:Thread,selection:Value,cursor:Value)->JoinHandle<Value> {tokio::spawn(async move{replies(&app,&thread,&selection,cursor).await})}
async fn control(app:&App,chat:&str) {let _:Value=app.core.host().call("bot_fixture","messages.fetch_recent",&json!({"account_id":"owner","chat_id":chat,"limit":1})).await.unwrap();}
fn trace(app:&App)->Vec<Value> {std::fs::read_to_string(app.core.data_dir().join("trace.jsonl")).unwrap_or_default().lines().map(|line|serde_json::from_str(line).unwrap()).collect()}
fn calls(app:&App,method:&str)->usize {trace(app).iter().filter(|row|row["method"]==method).count()}
async fn wait_for(mut condition:impl FnMut()->bool) {tokio::time::timeout(Duration::from_secs(5),async {while !condition() {tokio::time::sleep(Duration::from_millis(5)).await;}}).await.unwrap();}
#[derive(Default)] struct Gate {count:AtomicUsize,open:Mutex<bool>,wake:Condvar}
impl Gate {fn hold(&self) {self.count.fetch_add(1,Ordering::SeqCst);let mut open=lock(&self.open);while !*open {open=self.wake.wait(open).unwrap_or_else(std::sync::PoisonError::into_inner);}}fn release(&self) {*lock(&self.open)=true;self.wake.notify_all();}async fn reached(&self) {wait_for(||self.count.load(Ordering::SeqCst)>0).await;}}
struct Checkpoint {gate:Arc<Gate>}
impl std::ops::Deref for Checkpoint {type Target=Gate;fn deref(&self)->&Gate {&self.gate}}
impl Drop for Checkpoint {fn drop(&mut self) {self.gate.release();}}
fn checkpoint(app:&App,phase:&'static str,nth:usize)->Checkpoint {let gate=Arc::new(Gate::default());let held=gate.clone();let seen=AtomicUsize::new(0);*app.pinned.checkpoint.lock().unwrap()=Some(Arc::new(move|at|if at==phase&&seen.fetch_add(1,Ordering::SeqCst)+1==nth {held.hold();}));Checkpoint {gate}}
fn clear(app:&App) {*app.pinned.checkpoint.lock().unwrap()=None;}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_sender_commands_preserve_literals_and_use_only_the_bound_parent_for_scope() {
    let (_root,app,thread,selection)=fixture("good").await;
    for scope in ["private","conversation"] {let value=commands(&app,&thread,&selection,scope).await;assert_eq!(value["ok"],true,"{value}");let view=&value["value"];
        assert_eq!(view.as_object().unwrap().len(),4);assert_eq!(view["scope"],scope);assert_eq!(view["sourceChatId"],if scope=="private" {Value::Null}else{json!("chat")});
        assert_eq!(view["commands"][0]["command"],"literal_command");assert_eq!(view["commands"][0]["description"],"Literal <description> & text");}
    let requests:Vec<_>=trace(&app).into_iter().filter(|row|row["method"]=="bots.commands").collect();assert_eq!(requests.len(),2);assert_eq!(requests[0]["params"],json!({"account_id":"owner","bot_id":"bot"}));assert_eq!(requests[1]["params"],json!({"account_id":"owner","bot_id":"bot","chat_id":"chat"}));
    assert_eq!(calls(&app,"contacts.info"),0);assert_eq!(calls(&app,"lookup.username"),0);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn lookup_known_bot_proof_is_independent_of_unknown_membership_and_has_no_query_payload() {
    let (_root,app,_,_)=fixture("good").await;let found=lookup(&app).await;assert_eq!(found["ok"],true,"{found}");assert!(found["value"]["contactContext"].is_null());let context=&found["value"]["botContext"];assert!(context.is_string());
    assert_eq!(lookup_commands(&app,context).await["ok"],true);assert_eq!(lookup_commands(&app,context).await["ok"],true,"read proof may be reused");
    {let registry=lock(&app.pinned.bot_reads);let Some(Entry::Bot(proof))=registry.entries.get(context.as_str().unwrap()) else {panic!("actual bot proof missing")};assert_eq!(proof.user,"bot");assert_eq!(registry.entries.len(),1);}
    for private in ["private-query","private-secret","/private/"] {assert!(!found.to_string().contains(private));}
    assert_eq!(calls(&app,"bots.commands"),2);app.shutdown().await;
    for mode in ["nonbot","self-bot","deleted-bot","unknown-self","no-caps"] {let (_root,app,_,_)=fixture(mode).await;let found=lookup(&app).await;assert_eq!(found["ok"],true,"{mode}: {found}");assert!(found["value"]["botContext"].is_null(),"{mode}");assert_eq!(calls(&app,"bots.commands"),0);app.shutdown().await;}
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn genuine_empty_commands_differ_from_unavailable_malformed_or_excessive_observations() {
    let (_root,app,thread,selection)=fixture("empty-commands").await;let value=commands(&app,&thread,&selection,"private").await;assert_eq!(value["ok"],true);assert_eq!(value["value"]["commands"],json!([]));app.shutdown().await;
    for mode in ["missing-commands","duplicate-commands","wide-command","empty-command","many-commands","large-commands","denied","unknown-marker","no-caps"] {let (_root,app,thread,selection)=fixture(mode).await;let value=commands(&app,&thread,&selection,"private").await;assert_eq!(value["ok"],false,"{mode}: {value}");assert_ne!(value["error"]["outcomeUnknown"],true);assert!(!value.to_string().contains("private-secret"));app.shutdown().await;}
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn reply_previews_keep_actual_discussion_peer_nullable_literals_and_no_cache_authority_or_effects() {
    for mode in ["good","broadcast","senderless","root-in-page"] {let (_root,app,thread,selection)=fixture(mode).await;let value=replies(&app,&thread,&selection,Value::Null).await;assert_eq!(value["ok"],true,"{mode}: {value}");let view=&value["value"];
        assert_eq!(view["source"],json!(thread));assert_eq!(view["sourceMessageId"],"message");assert_eq!(view["threadChatId"],if mode=="broadcast" {"discussion"}else{"chat"});assert!(view["nextCursor"].is_string());assert!(!view["nextCursor"].as_str().unwrap().contains("native-private"));
        let item=&view["items"][0];assert_eq!(item.as_object().unwrap().len(),9);assert_eq!(item["sentAt"],"-1");assert_eq!(item["text"],"😀 literal <reply>");assert_eq!(item["attachment"]["hasSpoiler"],true);assert_eq!(item["entities"][0]["length"],2);
        for field in ["cachedContext","rowKey","ownerContext","senderId","replyTo"] {assert!(item.get(field).is_none());}
        for private in ["private-secret","private-sender-id","private-root-id","/private/"] {assert!(!value.to_string().contains(private));}
        app.read(|db| {assert_eq!(db.conn().query_row("SELECT count(*) FROM message",[],|row|row.get::<_,i64>(0)).map_err(ch_db::Error::from)?,1);assert_eq!(db.conn().query_row("SELECT count(*) FROM conversation",[],|row|row.get::<_,i64>(0)).map_err(ch_db::Error::from)?,1);assert_eq!(db.conn().query_row("SELECT count(*) FROM outbox",[],|row|row.get::<_,i64>(0)).map_err(ch_db::Error::from)?,0);Ok(())}).await.unwrap();
        if mode=="senderless" {assert_eq!(commands(&app,&thread,&selection,"private").await["ok"],false);assert_eq!(calls(&app,"bots.commands"),0);}
        app.shutdown().await;
    }
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn required_nullable_cursor_exact_limit_and_purpose_proofs_never_fall_back_to_raw_ids() {
    let (_root,app,thread,selection)=fixture("good").await;
    assert_eq!(call(&app,"listMessageReplies",json!({"thread":thread,"selection":selection,"limit":32})).await["error"]["code"],"invalid_request");
    for limit in [0,31,33,100] {assert_eq!(call(&app,"listMessageReplies",json!({"thread":thread,"selection":selection,"limit":limit,"cursor":null})).await["ok"],false);}
    for cursor in [json!("native-private-1"),json!("forged"),json!(123)] {assert_eq!(replies(&app,&thread,&selection,cursor).await["ok"],false);}
    let found=lookup(&app).await;let bot=&found["value"]["botContext"];assert_eq!(replies(&app,&thread,&selection,bot.clone()).await["ok"],false);
    let first=replies(&app,&thread,&selection,Value::Null).await;let cursor=&first["value"]["nextCursor"];let expires={let registry=lock(&app.pinned.bot_reads);registry.entries.get(cursor.as_str().unwrap()).unwrap().expires()};assert_eq!(lookup_commands(&app,cursor).await["ok"],false);
    let mut bad=selection.clone();bad["rowKey"]=json!("999");assert_eq!(replies(&app,&thread,&bad,cursor.clone()).await["ok"],false);assert_eq!(calls(&app,"replies.list"),1);
    let second=replies(&app,&thread,&selection,cursor.clone()).await;assert_eq!(second["ok"],true);{let registry=lock(&app.pinned.bot_reads);assert_eq!(registry.entries.get(second["value"]["nextCursor"].as_str().unwrap()).unwrap().expires(),expires,"continuation does not slide expiry");}
    assert_eq!(replies(&app,&thread,&selection,cursor.clone()).await["ok"],false);assert_eq!(calls(&app,"replies.list"),2);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn short_empty_pages_keep_continuations_and_native_peer_cycles_duplicates_and_bad_spans_refuse_wholly() {
    let (_root,app,thread,selection)=fixture("empty-more").await;let first=replies(&app,&thread,&selection,Value::Null).await;assert_eq!(first["ok"],true);assert_eq!(first["value"]["items"],json!([]));let second=replies(&app,&thread,&selection,first["value"]["nextCursor"].clone()).await;assert_eq!(second["ok"],true);let last=replies(&app,&thread,&selection,second["value"]["nextCursor"].clone()).await;assert_eq!(last["ok"],true);assert!(last["value"]["nextCursor"].is_null());app.shutdown().await;
    for mode in ["duplicate-page","peer-change","cursor-cycle","wrong-peer","missing-peer","bad-direction","numeric-date","bad-entity","wide-page","large-page"] {let (_root,app,thread,selection)=fixture(mode).await;let first=replies(&app,&thread,&selection,Value::Null).await;let failure=if matches!(mode,"duplicate-page"|"peer-change"|"cursor-cycle") {assert_eq!(first["ok"],true);replies(&app,&thread,&selection,first["value"]["nextCursor"].clone()).await}else{first};assert_eq!(failure["ok"],false,"{mode}: {failure}");assert_ne!(failure["error"]["outcomeUnknown"],true);if mode=="large-page" {assert!(lock(&app.pinned.bot_reads).entries.is_empty());}app.shutdown().await;}
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn eight_page_256_row_budget_keeps_truthful_next_cursor_and_refuses_additional_reads() {
    let (_root,app,thread,selection)=fixture("budget").await;let mut cursor=Value::Null;
    for _ in 0..8 {let page=replies(&app,&thread,&selection,cursor).await;assert_eq!(page["ok"],true,"{page}");assert_eq!(page["value"]["items"].as_array().unwrap().len(),32);cursor=page["value"]["nextCursor"].clone();assert!(cursor.is_string());}
    assert_eq!(replies(&app,&thread,&selection,cursor).await["error"]["code"],"conflict");assert_eq!(calls(&app,"replies.list"),8);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_four_lost_callers_still_occupy_jobs_and_busy_cursor_admission_does_not_consume() {
    let (_root,app,thread,selection)=fixture("hold:bots.commands").await;let first=replies(&app,&thread,&selection,Value::Null).await;let cursor=first["value"]["nextCursor"].clone();assert!(cursor.is_string());
    let mut pending=Vec::new();for _ in 0..4 {pending.push(pending_commands(app.clone(),thread.clone(),selection.clone()));}wait_for(||calls(&app,"bots.commands")==4).await;
    for caller in pending {caller.abort();let _=caller.await;}assert_eq!(app.pinned.slots.available_permits(),0);
    assert_eq!(replies(&app,&thread,&selection,cursor.clone()).await["error"]["code"],"conflict");
    {let registry=lock(&app.pinned.bot_reads);let Some(Entry::Replies(proof))=registry.entries.get(cursor.as_str().unwrap()) else {panic!("cursor disappeared")};assert!(!proof.used);}
    control(&app,"fixture-release").await;wait_for(||app.pinned.slots.available_permits()==4).await;assert_eq!(replies(&app,&thread,&selection,cursor).await["ok"],true);assert_eq!(calls(&app,"bots.commands"),4);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn one_shared_128_entry_registry_has_no_live_eviction_and_never_fakes_terminal_page() {
    let (_root,app,thread,selection)=fixture("good").await;let mut first=Value::Null;
    for i in 0..128 {let found=lookup(&app).await;let context=found["value"]["botContext"].clone();assert!(context.is_string(),"{i}: {found}");if i==0 {first=context;}}
    let found=lookup(&app).await;assert!(found["value"]["botContext"].is_null());assert_eq!(lookup_commands(&app,&first).await["ok"],true);
    let page=replies(&app,&thread,&selection,Value::Null).await;assert_eq!(page["ok"],false,"nonterminal page must fail instead of replacing cursor with null");assert_eq!(lock(&app.pinned.bot_reads).entries.len(),128);
    {let mut registry=lock(&app.pinned.bot_reads);let Some(Entry::Bot(proof))=registry.entries.get_mut(first.as_str().unwrap()) else {panic!("live entry evicted")};proof.expires=Instant::now()-Duration::from_secs(1);}
    let page=replies(&app,&thread,&selection,Value::Null).await;assert_eq!(page["ok"],true,"{page}");assert!(page["value"]["nextCursor"].is_string());assert_eq!(lock(&app.pinned.bot_reads).entries.len(),128);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn old_bot_and_reply_proofs_never_adopt_new_run_capability_self_or_lookup_epoch() {
    for change in ["run","caps","self","expired","scope"] {let (_root,app,thread,selection)=fixture("good").await;let found=lookup(&app).await;let bot=found["value"]["botContext"].clone();let page=replies(&app,&thread,&selection,Value::Null).await;let cursor=page["value"]["nextCursor"].clone();
        match change {
            "run"=>{app.core.host().stop_account("bot_fixture","owner").await.unwrap();app.core.accounts().start("owner").await.unwrap();},
            "caps"=>{let previous=lock(&app.pinned.bot_reads).entries.get(bot.as_str().unwrap()).unwrap().original().caps.clone();app.core.host().restart_plugin("bot_fixture").await.unwrap();wait_for(||app.core.host().plugin_state("bot_fixture").and_then(|state|state.capabilities().cloned()).is_some_and(|caps|!Arc::ptr_eq(&previous,&caps))).await;},
            "self"=>{control(&app,"fixture-new-self").await;wait_for(||app.core.host().account("bot_fixture","owner").and_then(|info|info.me).is_some_and(|me|me.id=="different-self")).await;},
            "scope"=>lock(&app.pinned.user_controls).invalidate_account("owner"),
            _=>{
                let mut registry=lock(&app.pinned.bot_reads);
                let expired=Instant::now()-Duration::from_secs(1);
                for entry in registry.entries.values_mut() {
                    match entry {
                        Entry::Bot(proof)=>proof.expires=expired,
                        Entry::Replies(proof)=>proof.expires=expired,
                        #[cfg(target_os = "linux")]
                        Entry::Comment(proof)=>proof.expires=expired,
                    }
                }
            },
        }
        assert_eq!(lookup_commands(&app,&bot).await["ok"],false,"{change}");assert_eq!(replies(&app,&thread,&selection,cursor).await["ok"],false,"{change}");assert_eq!(calls(&app,"bots.commands"),0);assert_eq!(calls(&app,"replies.list"),1);app.shutdown().await;
    }
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn held_lookup_cannot_mint_bot_proof_after_original_lookup_source_invalidation() {
    let (_root,app,_,_)=fixture("good").await;let gate=checkpoint(&app,"user_control_reply",1);let pending={let app=app.clone();tokio::spawn(async move{lookup(&app).await})};gate.reached().await;
    lock(&app.pinned.user_controls).invalidate_account("owner");gate.release();assert_eq!(pending.await.unwrap()["ok"],false);clear(&app);assert!(lock(&app.pinned.bot_reads).entries.is_empty());assert!(lookup(&app).await["value"]["botContext"].is_string());app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn original_source_parent_row_and_actual_whole_chat_topic_are_checked_after_native_reply() {
    for source in ["topic","row","parent","sender"] {for reply in [false,true] {let (_root,app,thread,selection)=fixture("good").await;let thread=Thread {topic_id:None,..thread};let gate=checkpoint(&app,"bot_read_reply",1);
        let pending=if reply {pending_replies(app.clone(),thread.clone(),selection.clone(),Value::Null)}else{pending_commands(app.clone(),thread.clone(),selection.clone())};gate.reached().await;
        app.read(move|db| {let sql=match source {"topic"=>"UPDATE topic SET created_at=created_at+1","parent"=>"UPDATE conversation SET created_at=created_at+1","sender"=>"UPDATE message SET sender_id='replacement'",_=>"UPDATE message SET created_at=created_at+1"};db.conn().execute(sql,[]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap();
        gate.release();let value=pending.await.unwrap();clear(&app);assert_eq!(value["ok"],false,"{source}, replies={reply}: {value}");assert_ne!(value["error"]["outcomeUnknown"],true);app.shutdown().await;
    }}
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn ineligible_or_forged_history_sources_never_dispatch_native_reads() {
    for field in ["deleted","scheduled","sending","failed","foreign-selection","unknown-self","no-caps","dm"] {let mode=if matches!(field,"unknown-self"|"no-caps") {field}else{"good"};let (_root,app,thread,mut selection)=fixture(mode).await;
        if field=="foreign-selection" {selection["ownerContext"]["contextToken"]=json!("foreign");}
        if matches!(field,"deleted"|"scheduled"|"sending"|"failed"|"dm") {app.read(move|db| {let sql=match field {"deleted"=>"UPDATE message SET deleted_at=1","scheduled"=>"UPDATE message SET is_scheduled=1","sending"=>"UPDATE message SET delivery='sending'","failed"=>"UPDATE message SET delivery='failed'",_=>"UPDATE conversation SET kind='dm'"};db.conn().execute(sql,[]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap();}
        assert_eq!(replies(&app,&thread,&selection,Value::Null).await["ok"],false,"{field}");if field!="dm" {assert_eq!(commands(&app,&thread,&selection,"private").await["ok"],false,"{field}");}
        assert_eq!(calls(&app,"bots.commands"),0);assert_eq!(calls(&app,"replies.list"),0);app.shutdown().await;
    }
}
async fn step<T>(name:&str,future:impl std::future::Future<Output=T>)->T {tokio::time::timeout(Duration::from_secs(5),future).await.unwrap_or_else(|_|panic!("bot read lifecycle step timed out: {name}"))}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn held_reply_cannot_adopt_equal_birth_recreated_owner_with_a_valid_replacement_target() {
    for reply in [false,true] {let (_root,app,thread,selection)=fixture("good").await;let old=app.core.accounts().storage_observation_for("owner").await.unwrap();let birth=old.owner().created_at;let gate=checkpoint(&app,"bot_read_reply",1);
        let pending=if reply {pending_replies(app.clone(),thread.clone(),selection.clone(),Value::Null)}else{pending_commands(app.clone(),thread.clone(),selection.clone())};gate.reached().await;
        step("remove original",app.core.accounts().remove("owner")).await.unwrap();step("add replacement",app.core.accounts().add(NewAccount::new("bot_fixture").id("owner"))).await.unwrap();
        wait_for(||app.core.host().account("bot_fixture","owner").is_some_and(|info|info.state==AccountState::Connected&&info.me.is_some())).await;
        step("equal birth",app.read(move|db| {db.conn().execute("UPDATE account SET created_at=?1 WHERE account_id='owner'",[birth]).map_err(ch_db::Error::from)?;Ok(())})).await.unwrap();
        let fresh=step("full replacement History",seed(&app,&thread,false,false)).await;let current=step("replacement owner",app.core.accounts().storage_observation_for("owner")).await.unwrap();assert_eq!(old.owner().created_at,current.owner().created_at);assert_ne!(old,current);assert_ne!(selection["ownerContext"],fresh["ownerContext"]);
        gate.release();assert_eq!(step("old refusal",pending).await.unwrap()["ok"],false);clear(&app);let value=if reply {replies(&app,&thread,&fresh,Value::Null).await}else{commands(&app,&thread,&fresh,"private").await};assert_eq!(value["ok"],true,"{value}");app.shutdown().await;
    }
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn final_metadata_callback_retains_actual_binding_and_job_after_caller_loss() {
    let (_root,app,thread,selection)=fixture("good").await;let owner=app.core.accounts().storage_observation_for("owner").await.unwrap();let gate=checkpoint(&app,"bot_read_projection",1);let pending=pending_replies(app.clone(),thread,selection,Value::Null);gate.reached().await;pending.abort();let _=pending.await;
    let removing={let core=app.core.clone();tokio::spawn(async move{core.accounts().remove("owner").await})};step("original revocation",owner.revocation().cancelled()).await;assert!(!removing.is_finished());assert_eq!(app.pinned.slots.available_permits(),3);
    gate.release();step("actual binding drain",removing).await.unwrap().unwrap();clear(&app);wait_for(||app.pinned.slots.available_permits()==4).await;app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn native_caller_and_shutdown_waiter_loss_retain_real_job_and_directory_until_settlement() {
    let (root,app,thread,selection)=fixture("hold:replies.list").await;let demo=app._demo.clone();let pending=pending_replies(app.clone(),thread,selection,Value::Null);wait_for(||calls(&app,"replies.list")==1).await;pending.abort();let _=pending.await;
    let closing={let app=app.clone();tokio::spawn(async move{app.shutdown().await})};wait_for(||trace(&app).iter().any(|row|row.get("cancel").is_some())).await;assert!(!closing.is_finished());closing.abort();let _=closing.await;assert_eq!(app.pinned.slots.available_permits(),3);assert!(App::open(config(&root),None).await.is_err());
    control(&app,"fixture-release").await;step("shutdown actual job",app.shutdown()).await;assert_eq!(app.pinned.slots.available_permits(),4);drop(app);let reopened=App::open(config(&root),None).await.unwrap();reopened.shutdown().await;drop(reopened);drop(demo);
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn final_command_callback_completion_rechecks_original_run_before_returning_observations() {
    let (_root,app,thread,selection)=fixture("good").await;let gate=checkpoint(&app,"bot_read_checked",2);let pending=pending_commands(app.clone(),thread,selection);gate.reached().await;
    assert_eq!(app.pinned.slots.available_permits(),3);app.core.host().stop_account("bot_fixture","owner").await.unwrap();app.core.accounts().start("owner").await.unwrap();gate.release();let value=pending.await.unwrap();clear(&app);assert_eq!(value["ok"],false);assert_ne!(value["error"]["outcomeUnknown"],true);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn genuine_failed_final_source_sql_never_issues_a_partial_reply_page_or_cursor() {
    let (_root,app,thread,selection)=fixture("good").await;let gate=checkpoint(&app,"bot_read_reply",1);let pending=pending_replies(app.clone(),thread,selection,Value::Null);gate.reached().await;
    app.read(|db| {db.conn().execute("ALTER TABLE topic RENAME TO unavailable_topic",[]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap();gate.release();let value=pending.await.unwrap();clear(&app);assert_eq!(value["ok"],false);assert_ne!(value["error"]["outcomeUnknown"],true);assert!(lock(&app.pinned.bot_reads).entries.is_empty());
    app.read(|db| {db.conn().execute("ALTER TABLE unavailable_topic RENAME TO topic",[]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap();app.shutdown().await;
}


#[test]
fn frozen_reply_timestamp_is_rfc3339_and_only_the_safe_app_preview_is_decimal_millis() {
    // Exercise the actual frozen DTO decoder; synthetic native peers must use
    // this wire shape rather than accidentally sending App presentation values.
    let wire=json!({"messages":[{"id":"reply","chat_id":"chat","direction":"in","sent_at":"1969-12-31T23:59:59.999Z"}],"thread_chat_id":"chat"});
    let page:RepliesListResult=serde_json::from_value(wire.clone()).unwrap();assert_eq!(page.messages[0].sent_at.unix_millis(),-1);
    let scope=Thread {account_id:"owner".into(),chat_id:"chat".into(),topic_id:None};
    let projected=previews(&scope,page.messages).unwrap();assert_eq!(projected[0]["sentAt"],"-1");
    let mut epoch=wire.clone();epoch["messages"][0]["sent_at"]=json!("1970-01-01T00:00:00.000Z");
    let page:RepliesListResult=serde_json::from_value(epoch).unwrap();assert_eq!(page.messages[0].sent_at.unix_millis(),0);
    for numeric in [-1,0] {let mut malformed=wire.clone();malformed["messages"][0]["sent_at"]=json!(numeric);assert!(serde_json::from_value::<RepliesListResult>(malformed).is_err());}
}
