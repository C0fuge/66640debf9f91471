use super::*;
use crate::App;
use ch_core::{host::MemorySecretStore,runtime::{CoreConfig,NewAccount,SpecDefaults}};
use std::{path::Path,time::Duration};

async fn fixture(mode:&str)->(Arc<App>,Thread) {
    let temp=tempfile::tempdir().unwrap();let root=temp.path();let folder=root.join("plugins/member_fixture");
    std::fs::create_dir_all(&folder).unwrap();
    let script=Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/members_plugin.py");
    std::fs::write(folder.join("plugin.json"),json!({"id":"member_fixture","name":"Member fixture","version":"0.0.1","api_version":"1.0.0",
        "entry":["python3","-B","-s",script,mode],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
    let mut config=CoreConfig::new(root,Arc::new(MemorySecretStore::new()));
    config.host.env.insert("CH_PINNED_TRACE".into(),root.join("trace.jsonl").to_string_lossy().into_owned());
    config.host.env.insert("CH_DATA_DIR".into(),root.to_string_lossy().into_owned());
    for key in ["HOME","XDG_CONFIG_HOME","XDG_DATA_HOME","XDG_STATE_HOME","XDG_CACHE_HOME","XDG_RUNTIME_DIR"] {
        let path=root.join(key);std::fs::create_dir_all(&path).unwrap();config.host.env.insert(key.into(),path.to_string_lossy().into_owned());
    }
    let app=Arc::new(App::open(config,Some(temp)).await.unwrap());
    app.core.accounts().set_spec_defaults(SpecDefaults {ghost:true,..Default::default()});
    app.core.accounts().add(NewAccount::new("member_fixture").id("owner")).await.unwrap();
    let thread=Thread {account_id:"owner".into(),chat_id:"group".into(),topic_id:None};seed(&app,&thread).await;
    (app,thread)
}
async fn seed(app:&App,thread:&Thread) {
    let thread=thread.clone();app.read(move|db| {ch_db::insert_conversation(db.conn(),&ConversationRow {
        account_id:thread.account_id,chat_id:thread.chat_id,kind:"group".into(),created_at:1,can_post:Some(false),..Default::default()})?;Ok(())}).await.unwrap();
}
async fn request(app:&App,thread:&Thread,filter:&str,limit:u32)->Value {
    app.request(json!({"method":"listChatMembers","params":{"thread":thread,"filter":filter,"limit":limit,"cursor":null}})).await
}
fn trace(app:&App)->Vec<Value> {
    std::fs::read_to_string(app.core.data_dir().join("trace.jsonl")).unwrap_or_default().lines().map(|line|serde_json::from_str(line).unwrap()).collect()
}
fn calls(app:&App)->Vec<Value> {trace(app).into_iter().filter(|row|row.get("method").is_some()).collect()}
async fn wait_for(app:&App,predicate:impl Fn(&[Value])->bool) {
    tokio::time::timeout(Duration::from_secs(5),async {while !predicate(&trace(app)) {tokio::time::sleep(Duration::from_millis(5)).await;}}).await.unwrap();
}
async fn release(app:&App) {
    let _:Value=app.core.host().call("member_fixture","messages.fetch_recent",&json!({"account_id":"owner","chat_id":"fixture-release","limit":1})).await.unwrap();
}
async fn changes(app:&App)->i64 {
    app.read(|db|db.conn().query_row("SELECT total_changes()",[],|row|row.get(0)).map_err(ch_db::Error::from).map_err(Failure::from)).await.unwrap()
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn group_member_read_has_exact_scope_filters_null_query_and_safe_observations_without_writes() {
    let (app,thread)=fixture("good").await;let before=changes(&app).await;
    for filter in ["all","admins","banned","restricted","bots"] {
        let result=request(&app,&thread,filter,32).await;assert_eq!(result["ok"],true,"{result}");let page=&result["value"];
        assert_eq!(page["thread"],json!(thread));assert_eq!(page["filter"],filter);assert_eq!(page["total"],"18446744073709551615");
        assert_eq!(page["nextCursor"],"opaque-next");let member=&page["items"][0];
        assert_eq!(member.as_object().unwrap().len(),10);assert_eq!(member["userId"],"native-user");assert_eq!(member["role"],"admin");
        assert_eq!(member["joinedAt"],"-1");assert_eq!(member["isBot"],false);assert!(member["firstName"].is_null());
        assert_eq!(member["displayName"],"Literal <member> 😀");assert_eq!(member["rank"],"Literal <rank>");
        for secret in ["private","avatar","invited","rights","phone","access_hash"] {assert!(!page.to_string().contains(secret),"{secret}");}
        assert_eq!(calls(&app).last().unwrap()["params"],json!({"account_id":"owner","chat_id":"group","filter":filter,"limit":32,"query":null}));
    }
    assert!(trace(&app).iter().any(|row|row["ghost"]==true));assert_eq!(changes(&app).await,before);app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn unknown_member_observations_stay_null_and_empty_continuation_stays_visible() {
    let (app,thread)=fixture("minimal").await;let result=request(&app,&thread,"all",32).await;assert_eq!(result["ok"],true,"{result}");
    let page=&result["value"];assert!(page["total"].is_null());assert!(page["nextCursor"].is_null());
    let member=page["items"][0].as_object().unwrap();assert_eq!(member.len(),10);
    for (key,value) in member {if key!="userId" && key!="role" {assert!(value.is_null(),"{key}");}}
    app.shutdown().await;
    let (app,thread)=fixture("empty").await;let result=request(&app,&thread,"all",32).await;assert_eq!(result["ok"],true);
    assert!(result["value"]["items"].as_array().unwrap().is_empty());assert_eq!(result["value"]["nextCursor"],"empty-page-next");app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn unsupported_scope_and_invalid_member_request_never_dispatch() {
    let (app,thread)=fixture("unsupported").await;assert_eq!(request(&app,&thread,"all",32).await["error"]["code"],"unsupported");assert!(calls(&app).is_empty());app.shutdown().await;
    let (app,thread)=fixture("good").await;
    for (filter,limit) in [("unknown",32),("all",0),("all",101)] {assert_eq!(request(&app,&thread,filter,limit).await["ok"],false);}
    let topic=Thread {topic_id:Some("topic".into()),..thread.clone()};assert_eq!(request(&app,&topic,"all",32).await["ok"],false);
    let missing=Thread {chat_id:"missing".into(),..thread.clone()};assert_eq!(request(&app,&missing,"all",32).await["ok"],false);
    for params in [json!({"thread":thread,"filter":"all","limit":32}),json!({"thread":thread,"filter":"all","limit":32,"cursor":null,"query":"forbidden"}),json!({"thread":thread,"filter":"all","limit":32,"cursor":""})] {
        assert_eq!(app.request(json!({"method":"listChatMembers","params":params})).await["ok"],false);
    }
    app.read(|db| {db.conn().execute("UPDATE conversation SET kind='dm' WHERE chat_id='group'",[]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap();
    assert_eq!(request(&app,&thread,"all",32).await["error"]["code"],"unsupported");assert!(calls(&app).is_empty());app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn malformed_or_unavailable_member_pages_never_publish_empty_success_or_private_data() {
    for mode in ["unknown-role","local-user","duplicate","oversized","missing-members","null-members","invalid-total","empty-cursor","long-cursor","forbidden"] {
        let (app,thread)=fixture(mode).await;let before=changes(&app).await;let result=request(&app,&thread,"all",if mode=="oversized" {1} else {32}).await;
        assert_eq!(result["ok"],false,"{mode}: {result}");assert!(result.get("value").is_none());assert!(result["error"].get("outcomeUnknown").is_none());
        assert!(!result.to_string().contains("private"));assert_eq!(changes(&app).await,before);app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn member_read_cannot_adopt_changed_group_run_or_recreated_owner() {
    for changed in ["group","run","owner"] {
        let (app,thread)=fixture("hold").await;let task={let app=app.clone();let thread=thread.clone();tokio::spawn(async move{request(&app,&thread,"all",32).await})};
        wait_for(&app,|rows|rows.iter().any(|row|row["method"]=="members.list")).await;
        if changed=="group" {
            app.read(|db| {db.conn().execute("UPDATE conversation SET kind='dm' WHERE chat_id='group'",[]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap();
        } else if changed=="run" {
            app.core.host().stop_account("member_fixture","owner").await.unwrap();app.core.accounts().start("owner").await.unwrap();
        } else {
            let old=app.core.accounts().storage_observation_for("owner").await.unwrap();let birth=old.owner().created_at;
            tokio::time::timeout(Duration::from_secs(5),app.core.accounts().remove("owner")).await.unwrap().unwrap();
            app.core.accounts().add(NewAccount::new("member_fixture").id("owner")).await.unwrap();seed(&app,&thread).await;
            app.read(move|db| {db.conn().execute("UPDATE account SET created_at=?1 WHERE account_id='owner'",[birth]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap();
            assert_ne!(old,app.core.accounts().storage_observation_for("owner").await.unwrap());assert!(old.is_revoked());
        }
        release(&app).await;assert_eq!(task.await.unwrap()["ok"],false,"{changed}");app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn dropped_member_callers_share_real_pool_with_pins_profiles_and_shutdown_waits_for_actual_reply() {
    let (app,thread)=fixture("hold").await;let mut tasks=Vec::new();
    for method in ["listChatMembers","listPinnedMessages","getOwnProfile","getOwnProfile"] {
        let params=match method {"getOwnProfile"=>json!({"accountId":"owner"}),"listPinnedMessages"=>json!({"thread":thread,"limit":32,"cursor":null}),_=>json!({"thread":thread,"filter":"all","limit":32,"cursor":null})};
        let app=app.clone();tasks.push(tokio::spawn(async move{app.request(json!({"method":method,"params":params})).await}));
    }
    wait_for(&app,|rows|rows.iter().filter(|row|row.get("method").is_some()).count()==4).await;
    for task in tasks {task.abort();let _=task.await;}
    assert_eq!(app.pinned.slots.available_permits(),0);assert_eq!(request(&app,&thread,"all",32).await["error"]["code"],"conflict");assert_eq!(calls(&app).len(),4);
    let closing={let app=app.clone();tokio::spawn(async move{app.shutdown().await})};
    wait_for(&app,|rows|rows.iter().any(|row|row.get("cancel").is_some())).await;
    assert!(!closing.is_finished());assert_eq!(app.pinned.slots.available_permits(),0);
    release(&app).await;closing.await.unwrap();assert_eq!(app.pinned.slots.available_permits(),JOBS as usize);
}
