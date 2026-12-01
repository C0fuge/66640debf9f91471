//! Actual synthetic process/Host requests in isolated storage; run in cloud only.
use super::*;
use crate::wire::Request;
use ch_core::{host::MemorySecretStore,runtime::{CoreConfig,NewAccount,SpecDefaults}};
use std::path::Path;
async fn fixture(mode:&str)->(Arc<App>,Thread) {
    let temp=tempfile::tempdir().unwrap();let root=temp.path();let plugin=root.join("plugins/group_fixture");std::fs::create_dir_all(&plugin).unwrap();
    let script=Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/group_metadata_plugin.py");
    std::fs::write(plugin.join("plugin.json"),json!({"id":"group_fixture","name":"Synthetic group metadata","version":"0.0.0","api_version":"1.3.0","entry":["python3","-B","-s",script,mode],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
    let mut config=CoreConfig::new(root,Arc::new(MemorySecretStore::new()));config.host.env.insert("CH_GROUP_TRACE".into(),root.join("trace.jsonl").to_string_lossy().into_owned());
    for key in ["CH_DATA_DIR","HOME","XDG_CONFIG_HOME","XDG_DATA_HOME","XDG_STATE_HOME","XDG_CACHE_HOME","XDG_RUNTIME_DIR"] {let path=root.join(key);std::fs::create_dir_all(&path).unwrap();config.host.env.insert(key.into(),path.to_string_lossy().into_owned());}
    let app=Arc::new(App::open(config,Some(temp)).await.unwrap());app.core.accounts().set_spec_defaults(SpecDefaults {ghost:true,..Default::default()});let mut changes=app.core.subscribe();
    app.core.accounts().add(NewAccount::new("group_fixture").id("owner")).await.unwrap();
    wait_step(async {loop {if let ch_core::runtime::CoreChange::Ingested {applied,..}=changes.recv().await.unwrap()
        &&applied.account_id=="owner"&&applied.changes.iter().any(|change|matches!(change,ch_core::ingest::Change::AccountStatus {state,me,..} if state=="connected"&&me.as_deref()==Some("self"))) {break;}}}).await;
    app.core.ingest().with_ingest(|ingest|->ch_db::Result<()> {let tx=ingest.db().transaction()?;
        for (chat,kind) in [("group","group"),("other","group"),("channel","channel"),("dm","dm")] {ch_db::insert_conversation(&tx,&ConversationRow {account_id:"owner".into(),chat_id:chat.into(),kind:kind.into(),title:Some("Cached title".into()),about:Some("Cached about".into()),created_at:1,..Default::default()})?;}
        tx.commit()?;Ok(())
    }).await.unwrap().unwrap();
    (app,Thread {account_id:"owner".into(),chat_id:"group".into(),topic_id:None})
}
async fn wait_step<T>(future:impl std::future::Future<Output=T>)->T {tokio::time::timeout(Duration::from_secs(5),future).await.unwrap()}
async fn wait(mut condition:impl FnMut()->bool) {wait_step(async {while !condition() {tokio::task::yield_now().await;}}).await;}
async fn call(app:&App,method:&str,params:Value)->Value {app.request(json!({"method":method,"params":params})).await}
async fn read(app:&App,thread:&Thread)->Value {call(app,"readGroupPermissions",json!({"thread":thread})).await}
async fn change(app:&App,thread:&Thread,context:&Value,permissions:Value)->Value {call(app,"setGroupPermissions",json!({"thread":thread,"context":context,"permissions":permissions})).await}
async fn flags(app:&App,thread:&Thread)->Value {call(app,"refreshChatFlags",json!({"thread":thread})).await}
fn trace(app:&App)->Vec<Value> {std::fs::read_to_string(app.core.data_dir().join("trace.jsonl")).unwrap_or_default().lines().map(|line|serde_json::from_str(line).unwrap()).collect()}
fn calls(app:&App,method:&str)->usize {trace(app).iter().filter(|row|row["method"]==method).count()}
async fn control(app:&App,command:&str) {let _:Value=app.core.host().call("group_fixture","messages.fetch_recent",&json!({"account_id":"owner","chat_id":command,"limit":1})).await.unwrap();}
async fn cached(app:&App,thread:&Thread)->ConversationRow {let thread=thread.clone();app.read(move|db|Ok(ch_db::get_conversation(db.conn(),&thread.account_id,&thread.chat_id)?.unwrap())).await.unwrap()}
fn refused(reply:&Value) {assert_eq!(reply["ok"],false,"{reply}");assert!(reply["error"].get("outcomeUnknown").is_none(),"{reply}");}

#[test]
fn exact_wire_boolean_patch_and_actual_capability_object() {
    let thread=json!({"accountId":"a","chatId":"g","topicId":null});
    for (method,params) in [("readGroupPermissions",json!({"thread":thread})),("setGroupPermissions",json!({"thread":thread,"context":"c","permissions":{"invite_users":false}}))] {
        assert!(serde_json::from_value::<Request>(json!({"method":method,"params":params})).is_ok());
        for field in params.as_object().unwrap().keys() {
            let mut missing=params.clone();missing.as_object_mut().unwrap().remove(field);
            assert!(serde_json::from_value::<Request>(json!({"method":method,"params":missing})).is_err());
        }
        let mut extra=params;extra["untilDate"]=json!(0);
        assert!(serde_json::from_value::<Request>(json!({"method":method,"params":extra})).is_err());
    }
    for permissions in [Value::Null,json!(true),json!([]),json!({"invite_users":null}),json!({"invite_users":1}),json!({"pin_messages":"false"})] {
        assert!(serde_json::from_value::<Request>(json!({"method":"setGroupPermissions","params":{"thread":thread,"context":"c","permissions":permissions}})).is_err());
    }
    for patch in [json!({}),json!({"send_messages":true}),json!({"invite_users":true,"until_date":false})] {
        assert!(!valid_patch(&serde_json::from_value(patch).unwrap()));
    }
    let mut caps=Capabilities::new();assert!(keys(&caps).is_none());caps.enable("group.permissions");assert!(keys(&caps).is_none());
    for invalid in [json!({}),json!({"keys":["invite_users","pin_messages"]}),json!({"keys":["invite_users","pin_messages","pin_messages"]}),json!({"keys":[true,"pin_messages","change_info"]}),json!({"keys":["invite_users","pin_messages","send_messages"]}),json!({"keys":KEYS,"extra":true})] {
        caps.enable_with("group.permissions",&invalid);assert!(keys(&caps).is_none());
    }
    caps.enable_with("group.permissions",&json!({"keys":["change_info","invite_users","pin_messages"]}));
    assert_eq!(keys(&caps).unwrap(),["change_info","invite_users","pin_messages"]);
    let mut expanded=SEND_KEYS.iter().map(|key|key.to_string()).collect::<Vec<_>>();expanded.reverse();
    caps.enable_with("group.permissions",&json!({"keys":expanded}));assert_eq!(keys(&caps).unwrap(),expanded);
    for invalid in [json!({"keys":SEND_KEYS[..13]}),json!({"keys":SEND_KEYS,"extra":false}),json!({"keys":["invite_users","pin_messages","change_info","send_plain"]})] {
        caps.enable_with("group.permissions",&invalid);assert!(keys(&caps).is_none());
    }

}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn fresh_three_defaults_partial_and_equal_patch_have_one_native_attempt_no_cache_write() {
    for mode in ["permissions-good","permissions-supergroup","permissions-independent"] {
        let (app,thread)=fixture(mode).await;let before=cached(&app,&thread).await;
        let view=read(&app,&thread).await["value"].clone();
        assert_eq!(view.as_object().unwrap().len(),8);assert_eq!(view["title"],"Native title");
        assert_eq!(view["kind"],if mode=="permissions-supergroup" {"supergroup"}else{"basicGroup"});
        assert_eq!(view["permissions"],json!({"invite_users":true,"pin_messages":false,"change_info":true}));
        assert_eq!(view["keys"],json!(KEYS));assert_eq!(view["writableKeys"],json!(KEYS));assert_eq!(view["canSet"],true);assert!(!view.to_string().contains("FAKE_fixture"));
        for patch in [json!({"invite_users":false}),json!({"pin_messages":true}),json!({"change_info":false}),json!({"change_info":false})] {
            let view=read(&app,&thread).await["value"].clone();let before_writes=calls(&app,"group.set_permissions");
            assert_eq!(change(&app,&thread,&view["context"],patch.clone()).await,json!({"ok":true,"value":null}));
            refused(&change(&app,&thread,&view["context"],patch.clone()).await);
            assert_eq!(calls(&app,"group.set_permissions"),before_writes+1);
            let write=trace(&app).into_iter().rev().find(|row|row["method"]=="group.set_permissions").unwrap();
            assert_eq!(write["params"],json!({"account_id":"owner","chat_id":"group","permissions":patch}));
            assert_eq!(cached(&app,&thread).await,before);
        }
        assert_eq!(read(&app,&thread).await["value"]["permissions"],json!({"invite_users":false,"pin_messages":true,"change_info":false}));
        assert_eq!(calls(&app,"group.edit_title"),0);assert_eq!(calls(&app,"group.set_slow_mode"),0);app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn unknown_and_known_readonly_never_borrow_cached_values_or_create_authority() {
    for mode in ["permissions-readonly","permissions-missing","permissions-missing-map","permissions-partial-map","permissions-extra-map","permissions-malformed","permissions-wrong-kind","permissions-missing-title","permissions-bool-cap","permissions-bad-keys"] {
        let (app,thread)=fixture(mode).await;let page=read(&app,&thread).await;assert_eq!(page["ok"],true,"{mode}: {page}");let view=&page["value"];
        assert!(view["context"].is_null());assert_eq!(view["canSet"],false);assert_eq!(view["writableKeys"],json!([]));assert!(app.chat_flags.state().permissions.is_empty());
        if matches!(mode,"permissions-readonly"|"permissions-missing-title") {
            assert_eq!(view["permissions"],json!({"invite_users":true,"pin_messages":false,"change_info":true}));
            assert_eq!(view["kind"],"basicGroup");assert_eq!(view["title"].is_null(),mode=="permissions-missing-title");
        }else {for field in ["title","kind","permissions"] {assert!(view[field].is_null(),"{mode}: {view}");}}
        if matches!(mode,"permissions-bool-cap"|"permissions-bad-keys") {assert_eq!(view["keys"],json!([]));}
        assert_eq!(cached(&app,&thread).await.title.as_deref(),Some("Cached title"));app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn all_shared_reads_and_setting_writes_revoke_permissions_before_replacement() {
    for mode in ["permissions-good","permissions-send-good"] {
        let (app,thread)=fixture(mode).await;
        for method in ["refreshChatFlags","readGroupMetadata","readGroupSlowMode","readGroupInviteLink","readGroupPermissions"] {
            let view=read(&app,&thread).await["value"].clone();assert_eq!(call(&app,method,json!({"thread":thread})).await["ok"],true);
            refused(&change(&app,&thread,&view["context"],json!({"invite_users":false})).await);
        }
        for setting in ["flag","mute","timer"] {
            let flags=flags(&app,&thread).await["value"].clone();let view=read(&app,&thread).await["value"].clone();
            let result=if setting=="timer" {call(&app,"setChatAutoDelete",json!({"thread":thread,"sessionId":flags["sessionId"],"contextToken":flags["contextToken"],"seconds":0})).await}
            else {call(&app,"setChatFlag",if setting=="mute" {json!({"thread":thread,"sessionId":flags["sessionId"],"contextToken":flags["contextToken"],"flag":"muted","value":false,"muteUntil":null})}
                else {json!({"thread":thread,"sessionId":flags["sessionId"],"contextToken":flags["contextToken"],"flag":"pinned","value":true})}).await};
            assert_eq!(result["ok"],true,"{result}");refused(&change(&app,&thread,&view["context"],json!({"invite_users":false})).await);
        }
        for (read_method,write_method,field,value) in [("readGroupMetadata","setGroupTitle","title",json!("Changed")),("readGroupMetadata","setGroupAbout","about",json!("Changed")),("readGroupSlowMode","setGroupSlowMode","seconds",json!(5)),("readGroupInviteLink","useGroupInviteLink","revoke",json!(false))] {
            let view=read(&app,&thread).await["value"].clone();let proof=app.chat_flags.state().permissions[view["context"].as_str().unwrap()].clone();
            let current=call(&app,read_method,json!({"thread":thread})).await;
            app.chat_flags.state().permissions.insert("sibling".into(),proof);
            let mut params=json!({"thread":thread,"context":current["value"]["context"]});params[field]=value;
            assert_eq!(call(&app,write_method,params).await["ok"],true);assert!(app.chat_flags.state().permissions.is_empty());
            refused(&change(&app,&thread,&json!("sibling"),json!({"invite_users":false})).await);
        }
        let view=read(&app,&thread).await["value"].clone();let dm=Thread {chat_id:"dm".into(),..thread.clone()};refused(&read(&app,&dm).await);
        refused(&change(&app,&thread,&view["context"],json!({"invite_users":false})).await);assert_eq!(calls(&app,"group.set_permissions"),0);app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn four_families_share_capacity_and_permissions_write_consumes_only_its_original_proof() {
    for mode in ["permissions-good","permissions-send-good"] {
        let (app,thread)=fixture(mode).await;
        let view=call(&app,"readGroupMetadata",json!({"thread":thread})).await["value"].clone();let metadata=app.chat_flags.state().metadata[view["context"].as_str().unwrap()].clone();
        let view=call(&app,"readGroupSlowMode",json!({"thread":thread})).await["value"].clone();let slow=app.chat_flags.state().slow_mode[view["context"].as_str().unwrap()].clone();
        let view=call(&app,"readGroupInviteLink",json!({"thread":thread})).await["value"].clone();let invite=app.chat_flags.state().invite[view["context"].as_str().unwrap()].clone();
        let started=Instant::now();let view=read(&app,&thread).await["value"].clone();let proof=app.chat_flags.state().permissions[view["context"].as_str().unwrap()].clone();
        assert!(proof.expires>=started+TTL&&proof.expires<=Instant::now()+TTL);
        {
            let mut state=app.chat_flags.state();state.metadata.insert("metadata".into(),metadata);state.slow_mode.insert("slow".into(),slow);state.invite.insert("invite".into(),invite);
            for index in 4..LIMIT {state.permissions.insert(format!("synthetic-{index}"),proof.clone());}
            assert_eq!(state.group_proof_count(),LIMIT);
        }
        let job=Job {original:proof.original.clone(),write:None,expires:proof.expires,deadline:tokio::time::Instant::now()+TTL};
        let full=app.chat_flags.permissions_review(&job,Some(proof.observed)).unwrap();assert!(full["context"].is_null());assert_eq!(full["canSet"],false);assert_eq!(full["writableKeys"],json!([]));assert!(full["permissions"].is_object());assert_eq!(app.chat_flags.state().group_proof_count(),LIMIT);
        for context in ["metadata","slow","invite"] {refused(&change(&app,&thread,&json!(context),json!({"invite_users":false})).await);}
        assert_eq!(change(&app,&thread,&view["context"],json!({"invite_users":false})).await["ok"],true);
        {let state=app.chat_flags.state();assert_eq!(state.group_proof_count(),0);}
        assert_eq!(calls(&app,"group.set_permissions"),1);app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn original_scope_row_expiry_and_self_hash_cannot_be_replaced() {
    for mode in ["permissions-good","permissions-send-good"] {
        let (app,thread)=fixture(mode).await;
        for invalid in [Thread {topic_id:Some("2".into()),..thread.clone()},Thread {chat_id:"local:1".into(),..thread.clone()},Thread {chat_id:"channel".into(),..thread.clone()},Thread {chat_id:"dm".into(),..thread.clone()}] {refused(&read(&app,&invalid).await);}
        assert_eq!(calls(&app,"chats.get"),0);
        let view=read(&app,&thread).await["value"].clone();let other=Thread {chat_id:"other".into(),..thread.clone()};refused(&change(&app,&other,&view["context"],json!({"invite_users":false})).await);
        for patch in [json!({}),json!({"send_messages":true}),json!({"invite_users":null})] {refused(&change(&app,&thread,&view["context"],patch).await);}
        app.core.ingest().with_ingest(|ingest|ingest.db().conn().execute("UPDATE conversation SET created_at=created_at+1 WHERE chat_id='group'",[])).await.unwrap().unwrap();
        refused(&change(&app,&thread,&view["context"],json!({"invite_users":false})).await);
        let view=read(&app,&thread).await["value"].clone();app.chat_flags.state().permissions.get_mut(view["context"].as_str().unwrap()).unwrap().expires=Instant::now()-Duration::from_secs(1);
        refused(&change(&app,&thread,&view["context"],json!({"invite_users":false})).await);
        let view=read(&app,&thread).await["value"].clone();control(&app,"new-self-hash").await;
        wait(||app.core.host().account("group_fixture","owner").unwrap().me.unwrap().ext.unwrap()["telegram"]["access_hash"]=="202").await;
        refused(&change(&app,&thread,&view["context"],json!({"invite_users":false})).await);assert_eq!(calls(&app,"group.set_permissions"),0);app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn strict_native_empty_and_native_readback_uncertainty_never_retry_or_update_cache() {
    for mode in ["permissions-denied","permissions-null-write","permissions-bool-write","permissions-rich-write","permissions-readback-unknown"] {
        let (app,thread)=fixture(mode).await;let before=cached(&app,&thread).await;let view=read(&app,&thread).await["value"].clone();
        let result=change(&app,&thread,&view["context"],json!({"invite_users":false})).await;
        if mode=="permissions-denied" {refused(&result);}else {assert_eq!(result["error"]["outcomeUnknown"],true,"{mode}: {result}");assert_eq!(result["error"]["retrySafe"],false);}
        refused(&change(&app,&thread,&view["context"],json!({"invite_users":false})).await);assert_eq!(calls(&app,"group.set_permissions"),1);
        assert_eq!(cached(&app,&thread).await,before);app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn abandoned_permissions_action_keeps_actual_account_lane_slot_storage_and_thread() {
    for mode in ["permissions-good","permissions-send-good"] {
        let (app,thread)=fixture(mode).await;let view=read(&app,&thread).await;control(&app,"hold").await;
        let owner=app.clone();let original=thread.clone();let context=view["value"]["context"].clone();
        let caller=tokio::spawn(async move{change(&owner,&original,&context,json!({"invite_users":false})).await});wait(||calls(&app,"group.set_permissions")==1).await;caller.abort();let _=caller.await;
        assert_eq!(app.chat_flags.slots.available_permits(),3);assert!(app.action_lock(&thread).await.is_err());assert!(app.chat_flags.state().permissions.is_empty());
        let other=Thread {chat_id:"other".into(),..thread.clone()};
        for method in ["refreshChatFlags","readGroupMetadata","readGroupSlowMode","readGroupInviteLink","readGroupPermissions"] {refused(&call(&app,method,json!({"thread":other})).await);}
        control(&app,"release").await;wait(||app.chat_flags.slots.available_permits()==4).await;
        assert_eq!(read(&app,&thread).await["value"]["permissions"]["invite_users"],false);assert_eq!(calls(&app,"group.set_permissions"),1);app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn four_abandoned_accounts_keep_all_actual_slots_until_each_native_call_settles() {
    for mode in ["permissions-good","permissions-send-good"] {
        let (app,thread)=fixture(mode).await;let mut targets=vec![thread];
        for account in ["second","third","fourth"] {
            app.core.accounts().add(NewAccount::new("group_fixture").id(account)).await.unwrap();
            wait(||app.core.host().account("group_fixture",account).is_some_and(|row|row.state==ch_protocol::events::AccountState::Connected&&row.me.is_some())).await;
            let account=account.to_owned();let row_account=account.clone();
            app.core.ingest().with_ingest(move|ingest|->ch_db::Result<()> {
                let tx=ingest.db().transaction()?;
                ch_db::insert_conversation(&tx,&ConversationRow {account_id:row_account,chat_id:"group".into(),kind:"group".into(),title:Some("Cached title".into()),created_at:1,..Default::default()})?;
                tx.commit()?;Ok(())
            }).await.unwrap().unwrap();
            targets.push(Thread {account_id:account,chat_id:"group".into(),topic_id:None});
        }
        let mut contexts=Vec::new();for target in &targets {contexts.push(read(&app,target).await["value"]["context"].clone());}
        control(&app,"hold").await;let mut callers=Vec::new();
        for (target,context) in targets.iter().cloned().zip(contexts) {
            let owner=app.clone();callers.push(tokio::spawn(async move{change(&owner,&target,&context,json!({"pin_messages":true})).await}));
        }
        wait(||calls(&app,"group.set_permissions")==4).await;
        for caller in callers {caller.abort();let _=caller.await;}
        assert_eq!(app.chat_flags.slots.available_permits(),0);
        for target in &targets {assert!(app.action_lock(target).await.is_err());refused(&read(&app,target).await);}
        control(&app,"release").await;wait(||app.chat_flags.slots.available_permits()==4).await;
        assert_eq!(calls(&app,"group.set_permissions"),4);assert_eq!(read(&app,&targets[0]).await["value"]["permissions"]["pin_messages"],true);app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn proof_ttl_starts_before_delayed_native_read_projection() {
    for mode in ["permissions-good","permissions-send-good"] {
        let (app,thread)=fixture(mode).await;control(&app,"hold").await;
        let admitted=Instant::now();let owner=app.clone();let original=thread.clone();let caller=tokio::spawn(async move{read(&owner,&original).await});
        wait(||calls(&app,"chats.get")==1).await;let before_projection=Instant::now();control(&app,"release").await;
        let view=wait_step(caller).await.unwrap()["value"].clone();
        let expires=app.chat_flags.state().permissions[view["context"].as_str().unwrap()].expires;
        assert!(expires>=admitted+TTL&&expires<=before_projection+TTL);app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn shutdown_drains_real_permissions_write_after_losing_both_callers() {
    for mode in ["permissions-hold-shutdown","permissions-send-hold-shutdown"] {
        let (app,thread)=fixture(mode).await;let view=read(&app,&thread).await;control(&app,"hold").await;
        let owner=app.clone();let original=thread.clone();let context=view["value"]["context"].clone();
        let caller=tokio::spawn(async move{change(&owner,&original,&context,json!({"invite_users":false})).await});wait(||calls(&app,"group.set_permissions")==1).await;caller.abort();let _=caller.await;
        let closing={let app=app.clone();tokio::spawn(async move{app.shutdown().await})};wait(||trace(&app).iter().any(|row|row["shutdownWaiting"]==true)).await;
        assert!(!closing.is_finished());closing.abort();let _=closing.await;assert_eq!(app.chat_flags.slots.available_permits(),3);assert!(app.action_lock(&thread).await.is_err());
        assert!(App::open(CoreConfig::new(app.core.data_dir(),Arc::new(MemorySecretStore::new())),None).await.is_err());
        std::fs::write(app.core.data_dir().join("release-group-shutdown"),b"release").unwrap();wait_step(app.shutdown()).await;
        assert_eq!(app.chat_flags.slots.available_permits(),4);assert_eq!(calls(&app,"group.set_permissions"),1);assert_eq!(trace(&app).iter().filter(|row|row["settledMethod"]=="group.set_permissions").count(),1);
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn sending_profiles_preserve_actual_order_and_reject_malformed_downgrades() {
    for mode in ["permissions-send-good","permissions-send-reordered","permissions-send-unsupported","permissions-send-readonly"] {
        let (app,thread)=fixture(mode).await;let before=cached(&app,&thread).await;
        let reply=read(&app,&thread).await;assert_eq!(reply["ok"],true,"{mode}: {reply}");let view=&reply["value"];
        let mut order=SEND_KEYS.iter().map(|key|key.to_string()).collect::<Vec<_>>();
        if mode=="permissions-send-reordered" {order.reverse();}
        let projected=if mode=="permissions-send-unsupported" {KEYS.as_slice()}else{SEND_KEYS.as_slice()};
        let writable=order.iter().filter(|key|projected.contains(&key.as_str())).cloned().collect::<Vec<_>>();
        assert_eq!(view.as_object().unwrap().len(),8);assert_eq!(view["keys"],json!(order));
        assert_eq!(view["permissions"].as_object().unwrap().len(),projected.len());
        assert_eq!(view["writableKeys"],if mode=="permissions-send-readonly" {json!([])}else{json!(writable)});
        assert_eq!(view["canSet"],mode!="permissions-send-readonly");
        assert_eq!(view["context"].is_null(),mode=="permissions-send-readonly");
        assert!(!view.to_string().contains("FAKE_fixture"));assert_eq!(cached(&app,&thread).await,before);
        if mode=="permissions-send-unsupported" {
            refused(&change(&app,&thread,&view["context"],json!({"send_photos":false})).await);
            assert_eq!(calls(&app,"group.set_permissions"),0);
            assert_eq!(change(&app,&thread,&view["context"],json!({"invite_users":false})).await,json!({"ok":true,"value":null}));
            assert_eq!(read(&app,&thread).await["value"]["permissions"].as_object().unwrap().len(),3);
        }
        app.shutdown().await;
    }
    for mode in ["permissions-send-old-namespace","permissions-send-partial-map","permissions-send-partial-writable",
        "permissions-send-reordered-writable","permissions-send-duplicate-writable","permissions-send-inconsistent-authority",
        "permissions-send-null-writable","permissions-send-extra-namespace","permissions-send-invalid-dependency"] {
        let (app,thread)=fixture(mode).await;let reply=read(&app,&thread).await;assert_eq!(reply["ok"],true,"{mode}: {reply}");let view=&reply["value"];
        for field in ["title","kind","permissions","context"] {assert!(view[field].is_null(),"{mode}: {view}");}
        assert_eq!(view["keys"],json!(SEND_KEYS));assert_eq!(view["writableKeys"],json!([]));assert_eq!(view["canSet"],false);
        assert!(app.chat_flags.state().permissions.is_empty());assert_eq!(calls(&app,"group.set_permissions"),0);app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn sending_patches_require_explicit_dependencies_and_forward_only_submitted_keys() {
    let (app,thread)=fixture("permissions-send-good").await;let before=cached(&app,&thread).await;
    let view=read(&app,&thread).await["value"].clone();
    for patch in [json!({"send_plain":false}),json!({"send_stickers":false}),json!({"send_gifs":false}),json!({"send_games":false}),json!({"send_inline":false}),json!({"send_text":true}),json!({"send_media":true})] {
        refused(&change(&app,&thread,&view["context"],patch).await);
    }
    assert_eq!(calls(&app,"group.set_permissions"),0);
    for patch in [json!({"send_plain":false,"embed_links":false}),
        json!({"send_photos":false,"send_videos":false,"send_roundvideos":false,"send_audios":false,"send_voices":false,"send_docs":false,"send_sticker_group":false,"send_polls":false,"send_reactions":false}),
        json!({"send_plain":true}),json!({"embed_links":true}),json!({"embed_links":true}),
        json!({"invite_users":true,"pin_messages":true,"change_info":true,"send_plain":true,"send_photos":true,"send_videos":true,"send_roundvideos":true,"send_audios":true,"send_voices":true,"send_docs":true,"send_sticker_group":true,"embed_links":true,"send_polls":true,"send_reactions":true})] {
        let view=read(&app,&thread).await["value"].clone();let before_writes=calls(&app,"group.set_permissions");
        if view["permissions"]["send_plain"]==false {
            refused(&change(&app,&thread,&view["context"],json!({"embed_links":true})).await);
            assert_eq!(calls(&app,"group.set_permissions"),before_writes);
        }
        assert_eq!(change(&app,&thread,&view["context"],patch.clone()).await,json!({"ok":true,"value":null}));
        assert_eq!(calls(&app,"group.set_permissions"),before_writes+1);
        let request=trace(&app).into_iter().rev().find(|row|row["method"]=="group.set_permissions").unwrap();
        assert_eq!(request["params"]["permissions"],patch);assert_eq!(cached(&app,&thread).await,before);
    }
    // K3 remains a valid old run, but cannot adopt a newly supported sending patch.
    app.shutdown().await;let (app,thread)=fixture("permissions-good").await;let view=read(&app,&thread).await["value"].clone();
    refused(&change(&app,&thread,&view["context"],json!({"send_plain":true})).await);assert_eq!(calls(&app,"group.set_permissions"),0);app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn original_profile_order_and_writable_list_are_bound_to_the_proof() {
    let (app,thread)=fixture("permissions-send-reordered").await;
    for counterpart in ["order","writable"] {
        let view=read(&app,&thread).await["value"].clone();
        {
            let mut state=app.chat_flags.state();let proof=state.permissions.get_mut(view["context"].as_str().unwrap()).unwrap();
            if counterpart=="order" {proof.keys.reverse();}else{proof.observed.writable_keys.pop();}
        }
        refused(&change(&app,&thread,&view["context"],json!({"send_photos":false})).await);
    }
    assert_eq!(calls(&app,"group.set_permissions"),0);app.shutdown().await;
}
