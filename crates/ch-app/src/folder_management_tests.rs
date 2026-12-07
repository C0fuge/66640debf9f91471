//! Focused synthetic App/Host fixtures; cloud only, no messenger account.
use super::*;
use crate::{App,wire::Request};
use ch_core::{host::MemorySecretStore,runtime::{CoreConfig,NewAccount,SpecDefaults}};
use std::{path::Path};
async fn fixture(mode:&str)->Arc<App> {
    let plugin=if mode.starts_with("max-rules") {"max"}else{"manual_fixture"};
    let temp=tempfile::tempdir().unwrap();let root=temp.path();let folder=root.join("plugins").join(plugin);std::fs::create_dir_all(&folder).unwrap();
    let script=Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/folder_management_plugin.py");
    std::fs::write(folder.join("plugin.json"),json!({"id":plugin,"name":"Manual fixture","version":"0.0.0","api_version":"1.3.0","entry":["python3","-B","-s",script,mode],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
    let mut config=CoreConfig::new(root,Arc::new(MemorySecretStore::new()));config.host.env.insert("CH_FOLDER_TRACE".into(),root.join("trace.jsonl").to_string_lossy().into_owned());
    for key in ["CH_DATA_DIR","HOME","XDG_CONFIG_HOME","XDG_DATA_HOME","XDG_STATE_HOME","XDG_CACHE_HOME","XDG_RUNTIME_DIR"] {let path=root.join(key);std::fs::create_dir_all(&path).unwrap();config.host.env.insert(key.into(),path.to_string_lossy().into_owned());}
    let app=Arc::new(App::open(config,Some(temp)).await.unwrap());app.core.accounts().set_spec_defaults(SpecDefaults {ghost:true,..Default::default()});let mut changes=app.core.subscribe();
    app.core.accounts().add(NewAccount::new(plugin).id("owner")).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5),async {loop {if let ch_core::runtime::CoreChange::Ingested {applied,..}=changes.recv().await.unwrap()
        &&applied.changes.iter().any(|change|matches!(change,ch_core::ingest::Change::AccountStatus {state,me,..} if state=="connected"&&me.as_deref()==Some("self"))) {break;}}}).await.unwrap();
    app.read(|db| {for (id,name) in [("include","Included"),("pin","Pinned"),("exclude","Excluded"),("new","New choice")] {
        ch_db::insert_conversation(db.conn(),&ConversationRow {account_id:"owner".into(),chat_id:id.into(),kind:"dm".into(),title:Some(name.into()),created_at:1,..Default::default()})?;
    }Ok(())}).await.unwrap();app
}
async fn call(app:&App,method:&str,params:Value)->Value {app.request(json!({"method":method,"params":params})).await}
async fn view(app:&App,query:&str)->Value {let reply=call(app,"readFolderManagement",json!({"accountId":"owner","query":query})).await;assert_eq!(reply["ok"],true,"{reply}");reply["value"].clone()}
fn choice(view:&Value,title:&str)->Value {view["choices"].as_array().unwrap().iter().find(|row|row["title"]==title).unwrap()["choiceId"].clone()}
fn member(view:&Value,title:Value)->Value {view["manualFolders"][0]["members"].as_array().unwrap().iter().find(|row|row["title"]==title).unwrap()["memberId"].clone()}
async fn rename(app:&App,token:&Value)->Value {call(app,"renameChatFolder",json!({"accountId":"owner","folderId":"2","context":token,"title":"Changed"})).await}
fn calls(app:&App,method:&str)->Vec<Value> {std::fs::read_to_string(app.core.data_dir().join("trace.jsonl")).unwrap_or_default().lines().map(|line|serde_json::from_str::<Value>(line).unwrap()).filter(|row|row["method"]==method).collect()}
async fn control(app:&App,command:&str) {let _:Value=app.core.host().call("manual_fixture","messages.fetch_recent",&json!({"account_id":"owner","chat_id":command,"limit":1})).await.unwrap();}
fn refused(reply:&Value) {assert_eq!(reply["ok"],false,"{reply}");assert!(reply["error"].get("outcomeUnknown").is_none(),"{reply}");}
#[test]
fn exact_required_wire_and_bounded_plain_title() {
    for (method,params) in [
        ("readFolderManagement",json!({"accountId":"a","query":""})),
        ("createChatFolder",json!({"accountId":"a","context":"c","title":"t","chatChoiceIds":[]})),
        ("renameChatFolder",json!({"accountId":"a","folderId":"2","context":"c","title":"t"})),
        ("deleteChatFolder",json!({"accountId":"a","folderId":"2","context":"c"})),
        ("setChatFolderChats",json!({"accountId":"a","folderId":"2","context":"c","addChoiceIds":[],"removeMemberIds":[]})),
    ] {assert!(serde_json::from_value::<Request>(json!({"method":method,"params":params})).is_ok());for key in params.as_object().unwrap().keys() {let mut missing=params.clone();missing.as_object_mut().unwrap().remove(key);assert!(serde_json::from_value::<Request>(json!({"method":method,"params":missing})).is_err());}}
    assert!(title(&"😀".repeat(6)));assert!(!title(&"😀".repeat(7)));assert!(!title("  "));
    for id in ["0","1","02","-2","2147483648","local:2"] {assert!(!folder_id(id));}
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn max_folder_rules_consume_only_the_original_owned_definition() {
    const ID:&str="00000000-0000-4000-8000-000000000001";
    for mode in ["max-rules","max-rules-malformed"] {
        let app=fixture(mode).await;
        let page=view(&app,"").await;
        let rules=&page["maxRuleFolders"][0];
        assert_eq!(rules,&json!({"folderId":ID,"title":"Dynamic","rules":{"includeKinds":["groups"],"excludeMuted":false,"excludeRead":false}}));
        let params=json!({"accountId":"owner","folderId":ID,"context":page["context"],
            "rules":{"includeKinds":["contacts","groups"],"excludeMuted":true,"excludeRead":false}});
        let mut malformed=params.clone();malformed["rules"]["includeKinds"]=json!(["groups","contacts"]);
        refused(&call(&app,"setMaxChatFolderRules",malformed).await);
        let replacement=view(&app,"").await;
        refused(&call(&app,"setMaxChatFolderRules",params.clone()).await);
        assert!(calls(&app,"folders.set_rules").is_empty());
        let mut params=params;params["context"]=replacement["context"].clone();
        let reply=call(&app,"setMaxChatFolderRules",params.clone()).await;
        if mode=="max-rules" {assert_eq!(reply,json!({"ok":true,"value":null}));}
        else {assert_eq!(reply["error"]["outcomeUnknown"],true);assert_eq!(reply["error"]["retrySafe"],false);}
        refused(&call(&app,"setMaxChatFolderRules",params).await);
        let sent=calls(&app,"folders.set_rules");
        assert_eq!(sent.len(),1);
        assert_eq!(sent[0]["params"],json!({"account_id":"owner","folder_id":ID,"x-max-folder-proof":"a".repeat(64),
            "rules":{"include_kinds":["contacts","groups"],"exclude_muted":true,"exclude_read":false}}));
        app.shutdown().await;
    }
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn full_roster_unavailable_excluded_and_prefix_choices_never_replace_members() {
    let app=fixture("good").await;let before=app.read(|db|Ok(ch_core::ingest::folder_snapshot(db.conn(),"owner")?.revision)).await.unwrap();
    let page=view(&app,"New").await;assert_eq!(page["manualFolders"].as_array().unwrap().len(),1);assert_eq!(page["manualFolders"][0]["members"].as_array().unwrap().len(),4);
    assert_eq!(page["choices"].as_array().unwrap().len(),1);assert!(page["manualFolders"][0]["members"].as_array().unwrap().iter().any(|r|r["title"].is_null()));
    let excluded=page["manualFolders"][0]["members"].as_array().unwrap().iter().find(|r|r["excluded"]==true).unwrap();assert_eq!(excluded["title"],"Excluded");
    let excluded_id=excluded["memberId"].clone();
    let bad=call(&app,"setChatFolderChats",json!({"accountId":"owner","folderId":"2","context":page["context"],"addChoiceIds":[],"removeMemberIds":[excluded_id]})).await;refused(&bad);assert!(calls(&app,"folders.set_chats").is_empty());
    let reply=call(&app,"setChatFolderChats",json!({"accountId":"owner","folderId":"2","context":page["context"],"addChoiceIds":[choice(&page,"New choice")],"removeMemberIds":[member(&page,Value::Null)]})).await;assert_eq!(reply,json!({"ok":true,"value":null}));
    let sent=calls(&app,"folders.set_chats");assert_eq!(sent[0]["params"],json!({"account_id":"owner","folder_id":"2","add":["new"],"remove":["missing"]}));
    refused(&rename(&app,&page["context"]).await);assert!(calls(&app,"folders.rename").is_empty());
    assert_eq!(before,app.read(|db|Ok(ch_core::ingest::folder_snapshot(db.conn(),"owner")?.revision)).await.unwrap());app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn cached_proof_new_read_and_guarded_refresh_cannot_authorize_old_management() {
    let app=fixture("good").await;let cache=call(&app,"listChatFolders",json!({"accountId":"owner"})).await;refused(&rename(&app,&cache["value"]["context"]).await);
    let first=view(&app,"").await;let second=view(&app,"New").await;refused(&rename(&app,&first["context"]).await);
    let refresh=call(&app,"refreshChatFolders",json!({"accountId":"owner","context":cache["value"]["context"]})).await;assert_eq!(refresh["ok"],true,"{refresh}");
    refused(&rename(&app,&second["context"]).await);assert!(calls(&app,"folders.rename").is_empty());app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn choice_row_replacement_expiry_duplicate_and_original_self_refuse_before_dispatch() {
    let app=fixture("good").await;let page=view(&app,"").await;
    let create=|page:&Value,choices:Vec<Value>|json!({"accountId":"owner","context":page["context"],"title":"Fresh","chatChoiceIds":choices});
    refused(&call(&app,"createChatFolder",create(&page,vec![choice(&page,"New choice"),choice(&page,"New choice")])).await);
    app.read(|db| {db.conn().execute("UPDATE conversation SET created_at=created_at+1 WHERE chat_id='new'",[]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap();
    refused(&call(&app,"createChatFolder",create(&page,vec![choice(&page,"New choice")])).await);assert!(calls(&app,"folders.create").is_empty());
    let page=view(&app,"").await;lock(&app.pinned.folder_management).entries.get_mut(page["context"].as_str().unwrap()).unwrap().expires=Instant::now()-Duration::from_secs(1);refused(&rename(&app,&page["context"]).await);
    let page=view(&app,"").await;control(&app,"new-self").await;
    tokio::time::timeout(Duration::from_secs(5),async {while app.core.host().account("manual_fixture","owner").unwrap().me.as_ref().unwrap().id!="changed" {tokio::task::yield_now().await;}}).await.unwrap();
    refused(&rename(&app,&page["context"]).await);assert!(calls(&app,"folders.rename").is_empty());app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_read_lane_survives_caller_loss_and_rejects_competing_refresh_or_search() {
    let app=fixture("good").await;let cache=call(&app,"listChatFolders",json!({"accountId":"owner"})).await;control(&app,"hold").await;
    let original=app.clone();let caller=tokio::spawn(async move{call(&original,"readFolderManagement",json!({"accountId":"owner","query":""})).await});
    tokio::time::timeout(Duration::from_secs(5),async {while calls(&app,"folders.list").is_empty() {tokio::task::yield_now().await;}}).await.unwrap();caller.abort();
    refused(&call(&app,"readFolderManagement",json!({"accountId":"owner","query":"other"})).await);
    refused(&call(&app,"refreshChatFolders",json!({"accountId":"owner","context":cache["value"]["context"]})).await);assert_eq!(calls(&app,"folders.list").len(),1);
    control(&app,"release").await;tokio::time::timeout(Duration::from_secs(5),async {while !lock(&app.pinned.folder_management).busy.is_empty() {tokio::task::yield_now().await;}}).await.unwrap();
    let page=view(&app,"").await;assert_eq!(rename(&app,&page["context"]).await["ok"],true);app.shutdown().await;
}
#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn capacity_no_live_eviction_growth_ack_and_unknown_have_no_cache_side_effects() {
    let app=fixture("good").await;let page=view(&app,"").await;
    {let mut controls=lock(&app.pinned.folder_management);let proof=controls.entries[page["context"].as_str().unwrap()].clone();while controls.entries.len()<64 {assert!(controls.issue(proof.clone()).is_some());}assert!(controls.issue(proof).is_none());assert!(controls.entries.contains_key(page["context"].as_str().unwrap()));}
    let reply=call(&app,"createChatFolder",json!({"accountId":"owner","context":page["context"],"title":"Fresh","chatChoiceIds":[choice(&page,"New choice")]})).await;assert_eq!(reply["ok"],true,"{reply}");assert!(lock(&app.pinned.folder_management).entries.is_empty());
    assert!(call(&app,"listChatFolders",json!({"accountId":"owner"})).await["value"]["items"].as_array().unwrap().is_empty());app.shutdown().await;
    let app=fixture("malformed").await;let page=view(&app,"").await;let reply=rename(&app,&page["context"]).await;assert_eq!(reply["error"]["outcomeUnknown"],true);assert_eq!(reply["error"]["retrySafe"],false);refused(&rename(&app,&page["context"]).await);assert_eq!(calls(&app,"folders.rename").len(),1);app.shutdown().await;
    let app=fixture("old-api").await;refused(&call(&app,"readFolderManagement",json!({"accountId":"owner","query":""})).await);assert!(calls(&app,"folders.list").is_empty());app.shutdown().await;
}
