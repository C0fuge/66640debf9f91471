use super::*;
use crate::App;
use ch_core::{host::MemorySecretStore,runtime::{CoreConfig,NewAccount,SpecDefaults}};
use std::{path::{Path,PathBuf},sync::{Condvar,atomic::{AtomicUsize,Ordering}},time::Duration};
use tokio::sync::Notify;

fn config(root:&Path)->CoreConfig {
    let mut config=CoreConfig::new(root,Arc::new(MemorySecretStore::new()));
    config.host.env.insert("CH_PINNED_TRACE".into(),root.join("trace.jsonl").to_string_lossy().into_owned());
    config.host.env.insert("CH_DATA_DIR".into(),root.to_string_lossy().into_owned());
    for key in ["HOME","XDG_CONFIG_HOME","XDG_DATA_HOME","XDG_STATE_HOME","XDG_CACHE_HOME","XDG_RUNTIME_DIR"] {
        let path=root.join(key);std::fs::create_dir_all(&path).unwrap();config.host.env.insert(key.into(),path.to_string_lossy().into_owned());
    }config
}
async fn fixture(mode:&str)->(PathBuf,Arc<App>,Thread,Value) {
    profile_fixture("profile_fixture", mode).await
}
async fn profile_fixture(plugin:&str,mode:&str)->(PathBuf,Arc<App>,Thread,Value) {
    let temp=tempfile::tempdir().unwrap();let root=temp.path().to_owned();let folder=root.join("plugins").join(plugin);
    std::fs::create_dir_all(&folder).unwrap();
    let script=Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/profile_plugin.py");
    std::fs::write(folder.join("plugin.json"),json!({"id":plugin,"name":"Profile fixture","version":"0.0.1","api_version":"1.0.0",
        "entry":["python3","-B","-s",script,mode],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
    let app=Arc::new(App::open(config(&root),Some(temp)).await.unwrap());
    app.core.accounts().set_spec_defaults(SpecDefaults {ghost:true,..Default::default()});
    app.core.accounts().add(NewAccount::new(plugin).id("owner")).await.unwrap();
    let thread=Thread {account_id:"owner".into(),chat_id:"chat".into(),topic_id:Some("topic".into())};
    let selection=seed(&app,&thread).await;(root,app,thread,selection)
}
async fn seed(app:&App,thread:&Thread)->Value {
    let scope=thread.clone();let row=app.read(move|db| {
        let chat=ch_db::insert_conversation(db.conn(),&ConversationRow {account_id:scope.account_id,chat_id:scope.chat_id,
            kind:"group".into(),created_at:1,can_post:Some(false),..Default::default()})?;
        ch_db::insert_topic(db.conn(),&TopicRow {conversation_id:chat,topic_id:"topic".into(),title:"Closed topic".into(),closed:true,created_at:1,..Default::default()})?;
        Ok(ch_db::insert_message(db.conn(),&MessageRow {conversation_id:chat,message_id:"message".into(),topic_id:Some("topic".into()),
            direction:"in".into(),sender_id:Some("native-sender".into()),sent_at:1,created_at:1,updated_at:1,..Default::default()})?)
    }).await.unwrap();
    let page=app.request(json!({"method":"history","params":{"thread":thread,"window":{"kind":"latest"},"limit":32}})).await;
    assert_eq!(page["ok"],true,"{page}");assert!(page["value"]["ownerContext"].is_object());
    json!({"messageId":"message","rowKey":row.to_string(),"ownerContext":page["value"]["ownerContext"]})
}
async fn own(app:&App)->Value {app.request(json!({"method":"getOwnProfile","params":{"accountId":"owner"}})).await}
async fn sender(app:&App,thread:&Thread,selection:&Value)->Value {
    app.request(json!({"method":"getSenderProfile","params":{"thread":thread,"selection":selection}})).await
}
fn pending_own(app:Arc<App>)->JoinHandle<Value> {tokio::spawn(async move{own(&app).await})}
fn pending_sender(app:Arc<App>,thread:Thread,selection:Value)->JoinHandle<Value> {tokio::spawn(async move{sender(&app,&thread,&selection).await})}
fn trace(app:&App)->Vec<Value> {
    std::fs::read_to_string(app.core.data_dir().join("trace.jsonl")).unwrap_or_default().lines().map(|line|serde_json::from_str(line).unwrap()).collect()
}
fn calls(app:&App)->Vec<Value> {trace(app).into_iter().filter(|row|matches!(row["method"].as_str(),Some("profile.get"|"contacts.info"))).collect()}
async fn wait_calls(app:&App,count:usize) {
    tokio::time::timeout(Duration::from_secs(5),async {while calls(app).len()<count {tokio::time::sleep(Duration::from_millis(5)).await;}}).await.unwrap();
}
async fn release(app:&App) {
    let _:Value=app.core.host().call("profile_fixture","messages.fetch_recent",&json!({"account_id":"owner","chat_id":"fixture-release","limit":1})).await.unwrap();
}
async fn footprint(app:&App)->Vec<i64> {
    app.read(|db| {let mut result=Vec::new();
        for table in ["message","outbox","media_file","message_version"] {
            result.push(db.conn().query_row(&format!("SELECT count(*) FROM {table}"),[],|row|row.get(0)).map_err(ch_db::Error::from)?);
        }
        result.push(db.conn().query_row("SELECT total_changes()",[],|row|row.get(0)).map_err(ch_db::Error::from)?);Ok(result)
    }).await.unwrap()
}
#[derive(Default)]
struct Gate {reached:Notify,count:AtomicUsize,open:Mutex<bool>,release:Condvar}
impl Gate {
    fn hold(&self) {self.count.fetch_add(1,Ordering::SeqCst);self.reached.notify_waiters();let mut open=self.open.lock().unwrap();while !*open {open=self.release.wait(open).unwrap();}}
    async fn reached(&self) {
        tokio::time::timeout(Duration::from_secs(5),async {loop {let notify=self.reached.notified();if self.count.load(Ordering::SeqCst)>0 {break;}notify.await;}}).await.unwrap();
    }
    fn release(&self) {*self.open.lock().unwrap_or_else(|error|error.into_inner())=true;self.release.notify_all();}
}
// The callback and worker retain Gate Arcs. Releasing only Gate::drop would
// never unblock them: the TEST owns this separate guard and releases on unwind.
struct Checkpoint {gate:Arc<Gate>}
impl std::ops::Deref for Checkpoint {
    type Target=Gate;
    fn deref(&self)->&Gate {&self.gate}
}
impl Drop for Checkpoint {fn drop(&mut self) {self.gate.release();}}
fn checkpoint(app:&App,phase:&'static str)->Checkpoint {
    let gate=Arc::new(Gate::default());let captured=gate.clone();
    *app.pinned.checkpoint.lock().unwrap()=Some(Arc::new(move|at|if at==phase {captured.hold();}));Checkpoint {gate}
}
fn clear(app:&App) {*app.pinned.checkpoint.lock().unwrap()=None;}

const MENTION_USER: &str = "9007199254740993";

fn mention_request(thread: &Thread, selection: &Value, offset: u64, length: u64, user: &str) -> Value {
    json!({"method":"getMentionProfile","params":{"thread":thread,"selection":selection,
        "mention":{"offset":offset,"length":length,"userId":user}}})
}

async fn store_mention(app: &App, kind: &str, offset: u64, length: u64, user: &str) {
    let spans = json!([{"type":kind,"offset":offset,"length":length,"user_id":user}]).to_string();
    app.read(move |db| {
        db.conn().execute("UPDATE message SET text='😀 Linked 😀', entities_json=?1 WHERE message_id='message'", [spans])
            .map_err(ch_db::Error::from)?;
        Ok(())
    }).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn exact_telegram_mention_reads_the_named_user_without_issuing_sender_authority() {
    let (_root, app, thread, selection) = profile_fixture("telegram", "good").await;
    store_mention(&app, "mention_name", 3, 9, MENTION_USER).await;
    let before = footprint(&app).await;
    let value = app.request_raw(mention_request(&thread, &selection, 3, 9, MENTION_USER).to_string()).await;
    assert_eq!(value["ok"], true, "{value}");
    assert_eq!(value["value"]["accountId"], "owner");
    assert_eq!(value["value"]["profile"]["userId"], MENTION_USER);
    for key in ["userContext", "contactContext", "photoContext"] {
        assert_eq!(value["value"].get(key), Some(&Value::Null));
    }
    let calls = calls(&app);
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0]["method"], "contacts.info");
    assert_eq!(calls[0]["params"], json!({"account_id":"owner","user_id":MENTION_USER}));
    assert_eq!(footprint(&app).await, before);
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn forged_malformed_and_foreign_mentions_never_reach_contacts_info() {
    let (_root, app, thread, selection) = profile_fixture("telegram", "good").await;
    store_mention(&app, "mention_name", 3, 9, MENTION_USER).await;
    for user in ["12", "0", "-1", "+12", "012", "9223372036854775808", "１２"] {
        let value = app.request(mention_request(&thread, &selection, 3, 9, user)).await;
        assert_eq!(value["ok"], false, "{user}: {value}");
    }
    for field in ["rowKey", "messageId", "ownerContext"] {
        let mut forged = selection.clone();
        if field == "ownerContext" {
            forged[field]["contextToken"] = json!("foreign");
        } else {
            forged[field] = json!("999");
        }
        assert_eq!(app.request(mention_request(&thread, &forged, 3, 9, MENTION_USER)).await["ok"], false);
    }
    for foreign in [
        Thread { account_id: "foreign".into(), ..thread.clone() },
        Thread { chat_id: "foreign".into(), ..thread.clone() },
        Thread { topic_id: Some("foreign".into()), ..thread.clone() },
    ] {
        assert_eq!(app.request(mention_request(&foreign, &selection, 3, 9, MENTION_USER)).await["ok"], false);
    }
    for (kind, offset, length) in [
        ("mention", 3, 9),
        ("mention_name", 1, 2),
        ("mention_name", 3, 8),
        ("mention_name", 3, 10),
        ("mention_name", 3, 0),
        ("mention_name", u64::MAX, 1),
    ] {
        store_mention(&app, kind, offset, length, MENTION_USER).await;
        let value = app.request(mention_request(&thread, &selection, offset, length, MENTION_USER)).await;
        assert_eq!(value["ok"], false, "{kind} {offset}+{length}: {value}");
    }
    assert!(calls(&app).is_empty());
    app.shutdown().await;

    for (plugin, mode) in [("profile_fixture", "good"), ("telegram", "unsupported")] {
        let (_root, app, thread, selection) = profile_fixture(plugin, mode).await;
        store_mention(&app, "mention_name", 3, 9, MENTION_USER).await;
        let value = app.request(mention_request(&thread, &selection, 3, 9, MENTION_USER)).await;
        assert_eq!(value["error"]["code"], "unsupported", "{plugin}/{mode}: {value}");
        assert!(calls(&app).is_empty());
        app.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn mention_profile_cannot_adopt_an_edited_span_or_a_foreign_native_reply() {
    let (_root, app, thread, selection) = profile_fixture("telegram", "foreign-profile").await;
    store_mention(&app, "mention_name", 3, 9, MENTION_USER).await;
    let value = app.request(mention_request(&thread, &selection, 3, 9, MENTION_USER)).await;
    assert_eq!(value["ok"], false, "{value}");
    assert_eq!(calls(&app).len(), 1);
    app.shutdown().await;

    let (root, app, thread, selection) = profile_fixture("telegram", "good").await;
    let writer = ch_db::rusqlite::Connection::open(root.join(ch_core::runtime::DB_FILE)).unwrap();
    writer.busy_timeout(Duration::from_secs(5)).unwrap();
    for phase in ["profile_reply", "profile_projected"] {
        store_mention(&app, "mention_name", 3, 9, MENTION_USER).await;
        let gate = checkpoint(&app, phase);
        let request = mention_request(&thread, &selection, 3, 9, MENTION_USER);
        let clone = app.clone();
        let pending = tokio::spawn(async move { clone.request(request).await });
        gate.reached().await;
        writer.execute("UPDATE message SET entities_json='[]' WHERE message_id='message'", []).unwrap();
        gate.release();
        let value = lifecycle_step("reject edited mention", pending).await.unwrap();
        assert_eq!(value["ok"], false, "{phase}: {value}");
        clear(&app);
    }
    assert_eq!(calls(&app).len(), 2);

    store_mention(&app, "mention_name", 3, 9, MENTION_USER).await;
    let gate = checkpoint(&app, "profile_reply");
    let request = mention_request(&thread, &selection, 3, 9, MENTION_USER);
    let clone = app.clone();
    let pending = tokio::spawn(async move { clone.request(request).await });
    gate.reached().await;
    lifecycle_step("stop original mention run", app.core.host().stop_account("telegram", "owner")).await.unwrap();
    lifecycle_step("restart mention account", app.core.accounts().start("owner")).await.unwrap();
    gate.release();
    let value = lifecycle_step("reject original mention run reply", pending).await.unwrap();
    assert_eq!(value["ok"], false, "{value}");
    clear(&app);
    let fresh = app.request(mention_request(&thread, &selection, 3, 9, MENTION_USER)).await;
    assert_eq!(fresh["ok"], true, "{fresh}");

    app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn own_and_actual_sender_profiles_project_only_observed_safe_fields_without_writes() {
    let (_root,app,thread,selection)=fixture("good").await;let before=footprint(&app).await;
    for (result,expected) in [(own(&app).await,"native-self"),(sender(&app,&thread,&selection).await,"native-sender")] {
        assert_eq!(result["ok"],true,"{result}");assert_eq!(result["value"]["accountId"],"owner");let card=&result["value"]["profile"];
        assert_eq!(card["userId"],expected);assert_eq!(card["displayName"],"");assert_eq!(card["firstName"],"Literal <user> 😀");
        assert_eq!(card["bio"],"<script>not markup</script>");assert_eq!(card["birthday"],"--02-03");assert_eq!(card["commonChatsCount"],"18446744073709551615");
        assert_eq!(card["status"]["state"],"future-state");assert_eq!(card["status"]["lastSeenAt"],"-1");assert!(card["status"]["until"].is_null());
        for key in ["lastName","username","phone","isBlocked","isContact","isPremium"] {assert!(card.get(key).unwrap().is_null());}
        assert_eq!(card.as_object().unwrap().len(),13);assert!(result["value"].get("ownerContext").is_none());
        for secret in ["/fixture/private","private-secret","access_hash","avatar"] {assert!(!result.to_string().contains(secret));}
    }
    assert_eq!(calls(&app)[0]["params"],json!({"account_id":"owner"}));
    assert_eq!(calls(&app)[1]["params"],json!({"account_id":"owner","user_id":"native-sender"}));
    let whole=Thread {topic_id:None,..thread.clone()};assert_eq!(sender(&app,&whole,&selection).await["ok"],true);
    assert!(trace(&app).iter().any(|row|row["ghost"]==true));assert_eq!(footprint(&app).await,before);app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn optional_private_fields_remain_required_null_and_unavailable_is_failure() {
    let (_root,app,_thread,_selection)=fixture("minimal").await;let result=own(&app).await;
    assert_eq!(result["ok"],true,"{result}");let card=result["value"]["profile"].as_object().unwrap();
    assert_eq!(card.len(),13);for (key,value) in card {if key!="userId" && key!="displayName" {assert!(value.is_null(),"{key}");}}
    app.shutdown().await;
    for mode in ["foreign-profile","invalid-id","malformed","missing-profile","null-profile","invalid-birthday","unavailable"] {
        let (_root,app,thread,selection)=fixture(mode).await;let before=footprint(&app).await;let result=sender(&app,&thread,&selection).await;
        assert_eq!(result["ok"],false,"{mode}: {result}");assert!(result.get("value").is_none());assert!(result["error"].get("outcomeUnknown").is_none());
        assert_eq!(footprint(&app).await,before);app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn strict_foreign_selection_and_missing_capabilities_never_reach_a_profile_rpc() {
    let (_root,app,thread,selection)=fixture("unsupported").await;
    assert_eq!(own(&app).await["error"]["code"],"unsupported");assert_eq!(sender(&app,&thread,&selection).await["error"]["code"],"unsupported");
    assert!(calls(&app).is_empty());app.shutdown().await;
    let (_root,app,thread,selection)=fixture("good").await;
    for key in ["rowKey","messageId","ownerContext","userId"] {
        let mut bad=selection.clone();if key=="ownerContext" {bad[key]["contextToken"]=json!("foreign");}else {bad[key]=json!("999");}
        assert_eq!(sender(&app,&thread,&bad).await["ok"],false,"{key}");
    }
    app.read(|db| {let chat=ch_db::conversation_rowid(db.conn(),"owner","chat")?.unwrap();
        ch_db::insert_topic(db.conn(),&TopicRow {conversation_id:chat,topic_id:"other-topic".into(),created_at:1,..Default::default()})?;Ok(())}).await.unwrap();
    let other_topic=Thread {topic_id:Some("other-topic".into()),..thread.clone()};assert_eq!(sender(&app,&other_topic,&selection).await["ok"],false);
    let foreign=Thread {chat_id:"foreign".into(),..thread.clone()};assert_eq!(sender(&app,&foreign,&selection).await["ok"],false);
    let foreign=Thread {account_id:"foreign".into(),..thread};assert_eq!(sender(&app,&foreign,&selection).await["ok"],false);
    assert_eq!(app.request(json!({"method":"getOwnProfile","params":{"accountId":"owner","userId":"native-sender"}})).await["ok"],false);
    assert_eq!(app.request(json!({"method":"getOwnProfile","params":{"accountId":""}})).await["ok"],false);
    assert!(calls(&app).is_empty());
    app.core.host().stop_account("profile_fixture","owner").await.unwrap();
    assert_eq!(own(&app).await["ok"],false);assert!(calls(&app).is_empty());app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn deleted_scheduled_provisional_and_anonymous_rows_never_supply_a_native_target() {
    for (column,value) in [("deleted_at",json!(1)),("is_scheduled",json!(1)),("delivery",json!("sending")),("delivery",json!("failed")),("sender_id",Value::Null),("direction",json!("unknown")),("message_id",json!("local:pending"))] {
        let (_root,app,thread,selection)=fixture("good").await;
        app.read(move|db| {let value=match value {Value::String(value)=>ch_db::rusqlite::types::Value::Text(value),Value::Number(value)=>ch_db::rusqlite::types::Value::Integer(value.as_i64().unwrap()),_=>ch_db::rusqlite::types::Value::Null};
            db.conn().execute(&format!("UPDATE message SET {column}=?1 WHERE message_id='message'"),[value]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap();
        assert_eq!(sender(&app,&thread,&selection).await["ok"],false,"{column}");assert!(calls(&app).is_empty());app.shutdown().await;
    }
}

async fn lifecycle_step<T>(label:&str,operation:impl std::future::Future<Output=T>)->T {
    tokio::time::timeout(Duration::from_secs(5),operation).await
        .unwrap_or_else(|_|panic!("profile lifecycle step timed out: {label}"))
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn original_context_cannot_adopt_equal_timestamp_replacement() {
    let (_root,app,thread,selection)=fixture("good").await;
    let old=app.core.accounts().storage_observation_for("owner").await.unwrap();let created=old.owner().created_at;
    let gate=checkpoint(&app,"profile_reply");let request=pending_sender(app.clone(),thread.clone(),selection.clone());gate.reached().await;
    // Keep the already-received old reply held until the replacement has the
    // exact same persisted metadata but a distinct genuine Accounts generation.
    lifecycle_step("remove original owner",app.core.accounts().remove("owner")).await.unwrap();
    lifecycle_step("add replacement owner",app.core.accounts().add(NewAccount::new("profile_fixture").id("owner"))).await.unwrap();
    lifecycle_step("restore equal birth",app.read(move|db| {
        db.conn().execute("UPDATE account SET created_at=?1 WHERE account_id='owner'",[created]).map_err(ch_db::Error::from)?;Ok(())
    })).await.unwrap();
    let new=lifecycle_step("observe replacement owner",app.core.accounts().storage_observation_for("owner")).await.unwrap();
    assert_eq!(old.owner().created_at,new.owner().created_at);assert_ne!(old,new);assert!(old.is_revoked());
    // Recreate the full valid target before the old reply is checked: absence
    // must not explain its refusal if original-owner protection ever regresses.
    let fresh=lifecycle_step("seed replacement History context",seed(&app,&thread)).await;
    assert_ne!(selection["ownerContext"],fresh["ownerContext"]);
    gate.release();assert_eq!(lifecycle_step("reject original reply",request).await.unwrap()["ok"],false);clear(&app);
    let count=calls(&app).len();assert_eq!(lifecycle_step("refuse old History selection",sender(&app,&thread,&selection)).await["ok"],false);
    assert_eq!(calls(&app).len(),count);
    let result=lifecycle_step("read replacement sender",sender(&app,&thread,&fresh)).await;assert_eq!(result["ok"],true,"{result}");
    lifecycle_step("shutdown replacement fixture",app.shutdown()).await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn received_profile_reply_cannot_adopt_a_stopped_and_restarted_run() {
    let (_root,app,_thread,_selection)=fixture("good").await;
    let gate=checkpoint(&app,"profile_reply");let request=pending_own(app.clone());gate.reached().await;
    lifecycle_step("stop original run",app.core.host().stop_account("profile_fixture","owner")).await.unwrap();
    lifecycle_step("restart account",app.core.accounts().start("owner")).await.unwrap();
    gate.release();assert_eq!(lifecycle_step("reject original run reply",request).await.unwrap()["ok"],false);clear(&app);
    let result=lifecycle_step("read fresh run",own(&app)).await;assert_eq!(result["ok"],true,"{result}");
    lifecycle_step("shutdown restarted fixture",app.shutdown()).await;
}

#[test]
fn checkpoint_owner_unwind_releases_actual_blocked_callback_even_with_other_gate_references() {
    let gate=Arc::new(Gate::default());let observed=gate.clone();let callback=gate.clone();
    let checkpoint=Checkpoint {gate};let (send,receive)=std::sync::mpsc::channel();
    let worker=std::thread::spawn(move|| {callback.hold();let _=send.send(());});
    let deadline=std::time::Instant::now()+Duration::from_secs(5);
    while observed.count.load(Ordering::SeqCst)==0 && std::time::Instant::now()<deadline {std::thread::sleep(Duration::from_millis(1));}
    assert_eq!(observed.count.load(Ordering::SeqCst),1,"actual callback must enter before the synthetic failure");
    assert!(matches!(receive.try_recv(),Err(std::sync::mpsc::TryRecvError::Empty)));
    let result=std::panic::catch_unwind(std::panic::AssertUnwindSafe(move|| {
        let _checkpoint=checkpoint;panic!("synthetic failure while the real checkpoint callback is held");
    }));
    assert!(result.is_err());receive.recv_timeout(Duration::from_secs(5)).expect("checkpoint guard must release the actual callback on unwind");
    worker.join().unwrap();assert!(*observed.open.lock().unwrap());
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn received_profile_must_revalidate_changed_sender_and_row_before_projection() {
    for change in ["row-replacement","sender_id='replacement'","created_at=2","topic_id=NULL","deleted_at=2","is_scheduled=1"] {
        let (_root,app,thread,selection)=fixture("good").await;let gate=checkpoint(&app,"profile_reply");
        let request=pending_sender(app.clone(),thread,selection);gate.reached().await;
        app.read(move|db| {
            if change=="row-replacement" {
                let chat=ch_db::conversation_rowid(db.conn(),"owner","chat")?.unwrap();
                let mut row=ch_db::get_message(db.conn(),chat,"message")?.unwrap();let original=row.id;
                ch_db::delete_message(db.conn(),original)?;
                let mut spacer=row.clone();spacer.id=0;spacer.message_id="spacer".into();
                ch_db::insert_message(db.conn(),&spacer)?;
                row.id=0;let replaced=ch_db::insert_message(db.conn(),&row)?;assert_ne!(original,replaced);
            } else {db.conn().execute(&format!("UPDATE message SET {change} WHERE message_id='message'"),[]).map_err(ch_db::Error::from)?;}
            Ok(())
        }).await.unwrap();
        gate.release();assert_eq!(request.await.unwrap()["ok"],false,"{change}");clear(&app);app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn four_real_profile_jobs_share_pinned_capacity_after_caller_loss_until_settlement() {
    let (_root,app,thread,selection)=fixture("hold").await;let before=footprint(&app).await;
    let mut requests=vec![pending_sender(app.clone(),thread.clone(),selection)];for _ in 1..JOBS {requests.push(pending_own(app.clone()));}
    wait_calls(&app,JOBS as usize).await;for request in requests {request.abort();let _=request.await;}
    assert_eq!(app.pinned.slots.available_permits(),0);assert_eq!(own(&app).await["error"]["code"],"conflict");
    assert_eq!(app.request(json!({"method":"listPinnedMessages","params":{"thread":thread,"limit":32,"cursor":null}})).await["error"]["code"],"conflict");
    release(&app).await;tokio::time::timeout(Duration::from_secs(5),async {while app.pinned.slots.available_permits()!=JOBS as usize {tokio::time::sleep(Duration::from_millis(5)).await;}}).await.unwrap();
    assert_eq!(footprint(&app).await,before);app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn real_projection_holds_original_lease_and_cancelled_shutdown_cannot_skip_its_drain() {
    let (root,app,_thread,_selection)=fixture("good").await;let gate=checkpoint(&app,"profile_projected");
    let request=pending_own(app.clone());gate.reached().await;
    let closing={let app=app.clone();tokio::spawn(async move{app.shutdown().await})};
    tokio::time::timeout(Duration::from_secs(5),app.pinned.stop.cancelled()).await.unwrap();assert!(!closing.is_finished());
    assert_eq!(app.pinned.slots.available_permits(),JOBS as usize-1);closing.abort();let _=closing.await;assert!(App::open(config(&root),None).await.is_err());
    let second={let app=app.clone();tokio::spawn(async move{app.shutdown().await})};assert!(!second.is_finished());gate.release();
    assert_eq!(request.await.unwrap()["ok"],false);second.await.unwrap();assert_eq!(app.pinned.slots.available_permits(),JOBS as usize);
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn profile_shutdown_waits_for_original_native_reply_despite_ignored_cancellation() {
    let (_root,app,_thread,_selection)=fixture("hold-ignore-cancel").await;let request=pending_own(app.clone());wait_calls(&app,1).await;
    let closing={let app=app.clone();tokio::spawn(async move{app.shutdown().await})};
    tokio::time::timeout(Duration::from_secs(5),async {while !trace(&app).iter().any(|row|row.get("cancel").is_some()) {tokio::time::sleep(Duration::from_millis(5)).await;}}).await.unwrap();
    assert!(!closing.is_finished());assert!(!request.is_finished());assert_eq!(app.pinned.slots.available_permits(),JOBS as usize-1);
    release(&app).await;assert_eq!(request.await.unwrap()["ok"],false);closing.await.unwrap();assert_eq!(app.pinned.slots.available_permits(),JOBS as usize);
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn revoked_original_owner_waits_for_actual_profile_projection_lease() {
    let (_root,app,thread,selection)=fixture("good").await;
    let old=app.core.accounts().storage_observation_for("owner").await.unwrap();
    let gate=checkpoint(&app,"profile_projected");let request=pending_sender(app.clone(),thread,selection);gate.reached().await;
    let removing={let app=app.clone();tokio::spawn(async move{app.core.accounts().remove("owner").await})};
    tokio::time::timeout(Duration::from_secs(5),old.revocation().cancelled()).await.unwrap();
    assert!(!removing.is_finished(),"actual projection still owns the original storage lease");
    gate.release();assert_eq!(request.await.unwrap()["ok"],false);removing.await.unwrap().unwrap();clear(&app);app.shutdown().await;
}
