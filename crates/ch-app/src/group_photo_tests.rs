//! Synthetic NDJSON peer and temporary storage only; execute in the combined cloud gate.
use super::*;
use crate::wire::Request;
use ch_core::{host::MemorySecretStore, runtime::{CoreConfig, NewAccount, SpecDefaults}};
use std::path::Path;

async fn fixture(mode:&str) -> (Arc<App>, Thread) {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let plugin = root.join("plugins/group_fixture");
    std::fs::create_dir_all(&plugin).unwrap();
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/group_metadata_plugin.py");
    let api = if mode == "old-manifest" {"1.6.0"} else {"1.7.0"};
    std::fs::write(plugin.join("plugin.json"), json!({"id":"group_fixture","name":"Synthetic group photo","version":"0.0.0","api_version":api,"entry":["python3","-B","-s",script,format!("member-join-photo-{mode}")],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
    let mut config = CoreConfig::new(root, Arc::new(MemorySecretStore::new()));
    config.host.env.insert("CH_GROUP_TRACE".into(), root.join("trace.jsonl").to_string_lossy().into_owned());
    for key in ["CH_DATA_DIR", "HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME", "XDG_CACHE_HOME", "XDG_RUNTIME_DIR"] {
        let path = root.join(key);
        std::fs::create_dir_all(&path).unwrap();
        config.host.env.insert(key.into(), path.to_string_lossy().into_owned());
    }
    let app = Arc::new(App::open(config, Some(temp)).await.unwrap());
    app.core.accounts().set_spec_defaults(SpecDefaults {ghost:true, ..Default::default()});
    let mut changes = app.core.subscribe();
    app.core.accounts().add(NewAccount::new("group_fixture").id("owner")).await.unwrap();
    wait_step(async {
        loop {
            if let ch_core::runtime::CoreChange::Ingested {applied, ..} = changes.recv().await.unwrap()
                && applied.account_id == "owner"
                && applied.changes.iter().any(|change| matches!(change, ch_core::ingest::Change::AccountStatus {state,me,..} if state == "connected" && me.as_deref() == Some("100"))) {break;}
        }
    }).await;
    wait(|| app.core.host().account("group_fixture", "owner").is_some_and(|a|
        a.phase == ch_core::host::AccountPhase::Running && a.me.is_some())).await;
    app.core.ingest().with_ingest(|ingest| -> ch_db::Result<()> {
        let tx = ingest.db().transaction()?;
        for (chat,kind) in [("group","group"), ("other","group"), ("channel","channel"), ("dm","dm")] {
            ch_db::insert_conversation(&tx, &ConversationRow {account_id:"owner".into(), chat_id:chat.into(), kind:kind.into(), title:Some("Cached title".into()), about:Some("Cached about".into()), created_at:1, ..Default::default()})?;
        }
        tx.commit()?;
        Ok(())
    }).await.unwrap().unwrap();
    (app, Thread {account_id:"owner".into(), chat_id:"group".into(), topic_id:None})
}
async fn wait_step<T>(future:impl std::future::Future<Output=T>) -> T {tokio::time::timeout(Duration::from_secs(5), future).await.unwrap()}
async fn wait(mut condition:impl FnMut()->bool) {wait_step(async {while !condition() {tokio::task::yield_now().await;}}).await;}
async fn call(app:&App, method:&str, params:Value) -> Value {app.request(json!({"method":method, "params":params})).await}
async fn read(app:&App, thread:&Thread) -> Value {call(app,"readGroupPhoto",json!({"thread":thread})).await}
async fn remove(app:&App, thread:&Thread, context:&Value) -> Value {call(app,"removeGroupPhoto",json!({"thread":thread,"context":context})).await}
fn trace(app:&App) -> Vec<Value> {std::fs::read_to_string(app.core.data_dir().join("trace.jsonl")).unwrap_or_default().lines().map(|line|serde_json::from_str(line).unwrap()).collect()}
fn calls(app:&App, method:&str) -> usize {trace(app).iter().filter(|row|row["method"] == method).count()}
async fn control(app:&App, command:&str) {let _:Value = app.core.host().call("group_fixture","messages.fetch_recent",&json!({"account_id":"owner","chat_id":command,"limit":1})).await.unwrap();}
fn refused(reply:&Value) {assert_eq!(reply["ok"],false,"{reply}"); assert!(reply["error"].get("outcomeUnknown").is_none(),"{reply}");}
fn unknown(reply:&Value) {assert_eq!(reply["ok"],false,"{reply}"); assert_eq!(reply["error"]["outcomeUnknown"],true,"{reply}"); assert_eq!(reply["error"]["retrySafe"],false);}
async fn proof(app:&App, t:&Thread) -> Proof {
    let page = read(app,t).await;
    assert_eq!(page["ok"],true,"{page}");
    let key = page["value"]["context"].as_str().unwrap();
    app.chat_flags.state().photo[key].clone()
}
fn job(proof:&Proof) -> Job {Job {original:proof.original.clone(), support:Some(proof.support.clone()), write:false, expires:proof.expires, deadline:tokio::time::Instant::now()+TTL}}

#[test]
fn exact_wire_required_null_thread_and_canonical_native_seam() {
    let t = json!({"accountId":"a","chatId":"g","topicId":null});
    for (method,params) in [("readGroupPhoto",json!({"thread":t})), ("removeGroupPhoto",json!({"thread":t,"context":"c"}))] {
        assert!(serde_json::from_value::<Request>(json!({"method":method,"params":params})).is_ok());
        for key in params.as_object().unwrap().keys() {
            let mut missing = params.clone(); missing.as_object_mut().unwrap().remove(key);
            assert!(serde_json::from_value::<Request>(json!({"method":method,"params":missing})).is_err());
        }
        let mut missing = params.clone(); missing["thread"].as_object_mut().unwrap().remove("topicId");
        assert!(serde_json::from_value::<Request>(json!({"method":method,"params":missing})).is_err());
        for key in ["path","photo","hash","force","ext"] {
            let mut extra = params.clone(); extra[key] = Value::Null;
            assert!(serde_json::from_value::<Request>(json!({"method":method,"params":extra})).is_err());
        }
    }
    for context in [Value::Null,json!(true),json!(1),json!({})] {
        assert!(serde_json::from_value::<Request>(json!({"method":"removeGroupPhoto","params":{"thread":t,"context":context}})).is_err());
    }
    let metadata = json!({"kind":"supergroup","state":"present","can_remove":true});
    for key in metadata.as_object().unwrap().keys() {
        let mut missing = metadata.clone(); missing.as_object_mut().unwrap().remove(key);
        assert!(serde_json::from_value::<Metadata>(missing).is_err());
    }
    for value in [json!("true"),json!(1),Value::Null] {
        assert!(serde_json::from_value::<Capabilities>(json!({"chat.get":value,"group.photo":true})).is_err());
        let mut malformed = metadata.clone(); malformed["can_remove"] = value;
        assert!(serde_json::from_value::<Metadata>(malformed).is_err());
    }
    let native = ch_protocol::method("group.edit_photo").unwrap();
    assert_eq!(native.timeout_seconds,600); assert!(native.progress);
    assert_eq!(TTL,Duration::from_secs(60));
    for api in ["1.7.0","1.8.0"] {assert!(compatible(api));}
    for api in ["1.6.99","2.7.0","invalid"] {assert!(!compatible(api));}
    for title in ["Unsafe\0title","Unsafe\u{202e}title","Unsafe\u{2066}title"] {assert!(!safe_title(title));}
    assert!(safe_title("Literal <b>title</b> https://example.invalid"));
}

#[tokio::test]
async fn fresh_closed_view_one_use_canonical_removal_and_no_cached_label_or_avatar_writes() {
    let (app,t) = fixture("no-edit").await;
    let before = app.read(|db|Ok(ch_db::get_conversation(db.conn(),"owner","group")?.unwrap())).await.unwrap();
    let start = Instant::now();
    let page = read(&app,&t).await;
    assert_eq!(page["ok"],true,"{page}");
    let view = &page["value"];
    assert_eq!(view.as_object().unwrap().len(),6);
    assert_eq!(view["thread"]["topicId"],Value::Null);
    assert_eq!(view["title"],"Native title"); assert_eq!(view["kind"],"supergroup");
    assert_eq!(view["state"],"present"); assert_eq!(view["canRemove"],true);
    let retained = app.chat_flags.state().photo[view["context"].as_str().unwrap()].clone();
    assert!(retained.expires >= start + TTL && retained.expires <= Instant::now() + TTL);
    assert!(!view.to_string().contains("avatar")); assert!(!view.to_string().contains("file_reference"));
    assert_eq!(calls(&app,"group.edit_photo"),0);
    let init = trace(&app).into_iter().find(|r|r.get("initialize").is_some()).unwrap();
    assert_eq!(init["initialize"]["api_version"],ch_protocol::API_VERSION);
    assert_eq!(remove(&app,&t,&view["context"]).await,json!({"ok":true,"value":null}));
    refused(&remove(&app,&t,&view["context"]).await);
    let writes:Vec<_> = trace(&app).into_iter().filter(|r|r["method"] == "group.edit_photo").collect();
    assert_eq!(writes.len(),1);
    assert_eq!(writes[0]["params"],json!({"account_id":"owner","chat_id":"group"}));
    let empty = read(&app,&t).await;
    assert_eq!(empty["value"]["state"],"absent"); assert_eq!(empty["value"]["context"],Value::Null);
    assert_eq!(empty["value"]["canRemove"],false);
    let after = app.read(|db|Ok(ch_db::get_conversation(db.conn(),"owner","group")?.unwrap())).await.unwrap();
    assert_eq!(before,after);
    app.shutdown().await;
}

#[tokio::test]
async fn valid_readonly_keeps_only_safe_fresh_fields_and_missing_support_is_never_absence() {
    for (mode,expected,title) in [("readonly","present",Some("Native title")), ("absent","absent",Some("Native title")), ("unavailable","unavailable",Some("Native title")), ("blank-title","present",Some(" ")), ("missing-title","present",None), ("unsafe-title","present",None), ("oversized-title","present",None)] {
        let (app,t) = fixture(mode).await;
        let page = read(&app,&t).await;
        assert_eq!(page["ok"],true,"{mode}: {page}");
        let v = &page["value"];
        assert_eq!(v["state"],expected); assert_eq!(v["kind"],"supergroup"); assert_eq!(v["title"],json!(title));
        assert_eq!(v["context"],Value::Null); assert_eq!(v["canRemove"],false);
        assert!(app.chat_flags.state().photo.is_empty()); assert_eq!(calls(&app,"group.edit_photo"),0);
        app.shutdown().await;
    }
    for mode in ["old-api","old-manifest","no-chat.get","no-group.photo","false-chat.get","false-group.photo","object-chat.get","object-group.photo","missing-extension","extra-extension","missing-field","truthy-state","truthy-can-remove","wrong-kind","inconsistent"] {
        let (app,t) = fixture(mode).await;
        let page = read(&app,&t).await;
        assert_eq!(page,json!({"ok":true,"value":{"thread":t,"context":null,"title":null,"kind":null,"state":"unavailable","canRemove":false}}),"{mode}");
        assert!(app.chat_flags.state().photo.is_empty()); assert_eq!(calls(&app,"group.edit_photo"),0);
        if !mode.ends_with("extension") && !matches!(mode,"missing-field"|"truthy-state"|"truthy-can-remove"|"wrong-kind"|"inconsistent") {assert_eq!(calls(&app,"chats.get"),0,"{mode}");}
        app.shutdown().await;
    }
}

#[tokio::test]
async fn strict_native_empty_only_unknown_is_consumed_and_never_repaired_or_retried() {
    for mode in ["null-write","false-write","true-write","rich-write","lost-write","unknown","denied"] {
        let (app,t) = fixture(mode).await;
        let page = read(&app,&t).await;
        let reply = remove(&app,&t,&page["value"]["context"]).await;
        if mode == "denied" {refused(&reply);} else {unknown(&reply);}
        refused(&remove(&app,&t,&page["value"]["context"]).await);
        assert_eq!(calls(&app,"group.edit_photo"),1);
        assert_eq!(calls(&app,"chats.get"),1);
        assert!(app.chat_flags.state().photo.is_empty());
        app.shutdown().await;
    }
}

#[tokio::test]
async fn scope_row_original_self_storage_run_and_expiry_loss_prevent_dispatch() {
    let (app,t) = fixture("good").await;
    for invalid in [Thread {topic_id:Some("1".into()),..t.clone()},Thread {chat_id:"local:1".into(),..t.clone()},Thread {chat_id:"channel".into(),..t.clone()},Thread {chat_id:"dm".into(),..t.clone()}] {
        refused(&read(&app,&invalid).await);
    }
    assert_eq!(calls(&app,"chats.get"),0);
    let page = read(&app,&t).await;
    refused(&remove(&app,&Thread {chat_id:"other".into(),..t.clone()},&page["value"]["context"]).await);
    app.chat_flags.state().photo.get_mut(page["value"]["context"].as_str().unwrap()).unwrap().expires = Instant::now()-Duration::from_secs(1);
    refused(&remove(&app,&t,&page["value"]["context"]).await);
    assert_eq!(calls(&app,"group.edit_photo"),0);
    app.shutdown().await;
    for loss in ["row","account-label","self","self-hash","storage","run"] {
        let (app,t) = fixture("good").await;
        let page = read(&app,&t).await;
        let p = app.chat_flags.state().photo[page["value"]["context"].as_str().unwrap()].clone();
        match loss {
            "row" => {app.core.ingest().with_ingest(|i|i.db().conn().execute("UPDATE conversation SET created_at=created_at+1 WHERE chat_id='group'",[])).await.unwrap().unwrap();},
            "account-label" => {app.core.ingest().with_ingest(|i|i.db().conn().execute("UPDATE account SET label='Changed label' WHERE account_id='owner'",[])).await.unwrap().unwrap();},
            "self"|"self-hash" => {
                control(&app,if loss == "self" {"new-self"} else {"new-self-hash"}).await;
                wait(|| {let me = app.core.host().account("group_fixture","owner").unwrap().me.unwrap(); if loss == "self" {me.display_name.as_deref() == Some("Changed self, same ID")} else {me.ext.unwrap()["telegram"]["access_hash"] == "202"}}).await;
            },
            "storage" => p.original.target.original.revocation().cancel(),
            "run" => p.original.target.run.cancel(),
            _ => unreachable!(),
        }
        refused(&remove(&app,&t,&page["value"]["context"]).await);
        assert_eq!(calls(&app,"group.edit_photo"),0,"{loss}");
        app.shutdown().await;
    }
}

#[tokio::test]
async fn ninth_family_shares_capacity_with_live_join_cursors_selections_pairs_and_every_sibling() {
    let (app,t) = fixture("good").await;
    let metadata = call(&app,"readGroupMetadata",json!({"thread":t})).await;
    let metadata = app.chat_flags.state().metadata[metadata["value"]["context"].as_str().unwrap()].clone();
    let slow = call(&app,"readGroupSlowMode",json!({"thread":t})).await;
    let slow = app.chat_flags.state().slow_mode[slow["value"]["context"].as_str().unwrap()].clone();
    let invite = call(&app,"readGroupInviteLink",json!({"thread":t})).await;
    let invite = app.chat_flags.state().invite[invite["value"]["context"].as_str().unwrap()].clone();
    let permissions = call(&app,"readGroupPermissions",json!({"thread":t})).await;
    let permissions = app.chat_flags.state().permissions[permissions["value"]["context"].as_str().unwrap()].clone();
    let choices = call(&app,"readGroupInviteChoices",json!({"thread":t})).await;
    let choice = app.chat_flags.state().member_choices[choices["value"]["choiceContext"].as_str().unwrap()].clone();
    let member = call(&app,"readGroupMemberInvite",json!({"thread":t,"choiceContext":choices["value"]["choiceContext"],"userId":"200"})).await;
    let member = app.chat_flags.state().member_invites[member["value"]["context"].as_str().unwrap()].clone();
    let ban = call(&app,"readGroupMemberBan",json!({"thread":t,"userId":"200"})).await;
    let ban = app.chat_flags.state().member_bans[ban["value"]["context"].as_str().unwrap()].clone();
    let admin = call(&app,"readGroupMemberAdmin",json!({"thread":t,"userId":"200"})).await;
    let admin = app.chat_flags.state().member_admins[admin["value"]["context"].as_str().unwrap()].clone();
    let page = call(&app,"readGroupJoinRequests",json!({"thread":t,"limit":32,"cursor":null})).await;
    let cursor = app.chat_flags.state().join_requests[page["value"]["nextCursor"].as_str().unwrap()].clone();
    let selection = app.chat_flags.state().join_requests[page["value"]["selectionContext"].as_str().unwrap()].clone();
    let pair = call(&app,"checkGroupJoinRequest",json!({"thread":t,"userId":"200","selectionContext":page["value"]["selectionContext"]})).await;
    let pair = app.chat_flags.state().join_requests[pair["value"]["context"].as_str().unwrap()].clone();
    let photo = proof(&app,&t).await;
    // Opaque detached sibling proofs are retained, never reconstructed or refreshed.
    let seed = || {
        let mut s = app.chat_flags.state();
        s.metadata.insert("metadata".into(),metadata.clone());
        s.slow_mode.insert("slow".into(),slow.clone());
        s.invite.insert("invite".into(),invite.clone());
        s.permissions.insert("permissions".into(),permissions.clone());
        s.member_choices.insert("choices".into(),choice.clone());
        s.member_invites.insert("member".into(),member.clone());
        s.member_bans.insert("ban".into(),ban.clone());
        s.member_admins.insert("admin".into(),admin.clone());
        s.join_requests.insert("cursor".into(),cursor.clone());
        s.join_requests.insert("selection".into(),selection.clone());
        s.join_requests.insert("pair".into(),pair.clone());
    };
    seed();
    {
        let mut s = app.chat_flags.state();
        for n in 0..52 {s.photo.insert(format!("photo-{n}"),photo.clone());}
        assert_eq!(s.group_proof_count(),LIMIT);
        for key in ["metadata","slow","invite","permissions","choices","member","ban","admin","cursor","selection","pair","photo-0"] {assert!(s.group_token_exists(key));}
    }
    let view = app.chat_flags.photo_review(&app.core,&job(&photo),&CancellationToken::new(),Some(photo.observed.clone())).unwrap();
    assert_eq!(view["context"],Value::Null); assert_eq!(view["canRemove"],false); assert_eq!(view["title"],"Native title");
    assert_eq!(app.chat_flags.state().group_proof_count(),LIMIT);
    // An eighth-family selected pair clears the new ninth family too.
    assert_eq!(call(&app,"answerGroupJoinRequest",json!({"thread":t,"userId":"200","context":"pair","approve":false})).await["ok"],true);
    assert_eq!(app.chat_flags.state().group_proof_count(),0);
    seed();
    let view = read(&app,&t).await;
    assert_eq!(view["value"]["canRemove"],true);
    assert_eq!(app.chat_flags.state().group_proof_count(),1);
    seed();
    assert_eq!(remove(&app,&t,&view["value"]["context"]).await["ok"],true);
    assert_eq!(app.chat_flags.state().group_proof_count(),0);
    app.chat_flags.state().photo.insert("expired".into(),Proof {expires:Instant::now()-Duration::from_secs(1),..photo.clone()});
    app.chat_flags.state().prune_group_proofs();
    assert!(app.chat_flags.state().photo.is_empty());
    app.chat_flags.state().photo.insert("revoked".into(),photo.clone());
    photo.original.target.original.revocation().cancel();
    app.chat_flags.state().prune_group_proofs();
    assert!(app.chat_flags.state().photo.is_empty());
    app.chat_flags.close();
    assert_eq!(app.chat_flags.state().group_proof_count(),0);
    app.shutdown().await;
}

#[tokio::test]
async fn all_existing_admitted_readers_and_writers_invalidate_photo_before_replacement_even_failure() {
    let (app,t) = fixture("good").await;
    let seed = proof(&app,&t).await;
    for (reader,params) in [
        ("refreshChatFlags",json!({"thread":t})),
        ("readGroupMetadata",json!({"thread":t})),
        ("readGroupSlowMode",json!({"thread":t})),
        ("readGroupInviteLink",json!({"thread":t})),
        ("readGroupPermissions",json!({"thread":t})),
        ("readGroupInviteChoices",json!({"thread":t})),
        ("readGroupMemberBan",json!({"thread":t,"userId":"200"})),
        ("readGroupMemberAdmin",json!({"thread":t,"userId":"200"})),
        ("readGroupJoinRequests",json!({"thread":t,"limit":32,"cursor":null})),
    ] {
        app.chat_flags.state().photo.insert("photo-sibling".into(),seed.clone());
        assert_eq!(call(&app,reader,params).await["ok"],true,"{reader}");
        assert!(app.chat_flags.state().photo.is_empty(),"{reader}");
    }
    for (reader,writer,read_params,patch) in [
        ("readGroupMetadata","setGroupTitle",json!({}),json!({"title":"Changed title"})),
        ("readGroupMetadata","setGroupAbout",json!({}),json!({"about":"Changed about"})),
        ("readGroupSlowMode","setGroupSlowMode",json!({}),json!({"seconds":5})),
        ("readGroupInviteLink","useGroupInviteLink",json!({}),json!({"revoke":false})),
        ("readGroupPermissions","setGroupPermissions",json!({}),json!({"permissions":{"invite_users":false}})),
        ("readGroupMemberBan","setGroupMemberBan",json!({"userId":"200"}),json!({"userId":"200","banned":true})),
        ("readGroupMemberAdmin","setGroupMemberAdmin",json!({"userId":"200"}),json!({"userId":"200","admin":true,"rights":{"change_info":false,"delete_messages":false,"ban_users":false,"invite_users":false,"pin_messages":false,"add_admins":false,"manage_call":false,"manage_topics":false}})),
    ] {
        let mut rp = read_params; rp["thread"] = json!(t);
        let authority = call(&app,reader,rp).await;
        assert_eq!(authority["ok"],true,"{reader}");
        app.chat_flags.state().photo.insert("photo-sibling".into(),seed.clone());
        let mut params = patch; params["thread"] = json!(t); params["context"] = authority["value"]["context"].clone();
        assert_eq!(call(&app,writer,params).await["ok"],true,"{writer}");
        assert!(app.chat_flags.state().photo.is_empty(),"{writer}");
    }
    for (writer,patch) in [("setChatFlag",json!({"flag":"pinned","value":true})),("setChatAutoDelete",json!({"seconds":86400}))] {
        let flags = call(&app,"refreshChatFlags",json!({"thread":t})).await;
        let mut params = patch; params["thread"] = json!(t); params["sessionId"] = flags["value"]["sessionId"].clone(); params["contextToken"] = flags["value"]["contextToken"].clone();
        app.chat_flags.state().photo.insert("photo-sibling".into(),seed.clone());
        assert_eq!(call(&app,writer,params).await["ok"],true);
        assert!(app.chat_flags.state().photo.is_empty());
    }
    let choice = call(&app,"readGroupInviteChoices",json!({"thread":t})).await;
    app.chat_flags.state().photo.insert("photo-sibling".into(),seed.clone());
    let invite = call(&app,"readGroupMemberInvite",json!({"thread":t,"choiceContext":choice["value"]["choiceContext"],"userId":"200"})).await;
    assert!(app.chat_flags.state().photo.is_empty());
    app.chat_flags.state().photo.insert("photo-sibling".into(),seed.clone());
    assert_eq!(call(&app,"inviteGroupMember",json!({"thread":t,"context":invite["value"]["context"],"userId":"200"})).await["ok"],true);
    assert!(app.chat_flags.state().photo.is_empty());
    let page = call(&app,"readGroupJoinRequests",json!({"thread":t,"limit":32,"cursor":null})).await;
    app.chat_flags.state().photo.insert("photo-sibling".into(),seed.clone());
    let pair = call(&app,"checkGroupJoinRequest",json!({"thread":t,"userId":"200","selectionContext":page["value"]["selectionContext"]})).await;
    assert!(app.chat_flags.state().photo.is_empty());
    app.chat_flags.state().photo.insert("photo-sibling".into(),seed.clone());
    assert_eq!(call(&app,"answerGroupJoinRequest",json!({"thread":t,"userId":"200","context":pair["value"]["context"],"approve":true})).await["ok"],true);
    assert!(app.chat_flags.state().photo.is_empty());
    app.chat_flags.state().photo.insert("photo-sibling".into(),seed);
    let dm = Thread {chat_id:"dm".into(),..t};
    refused(&call(&app,"readGroupMetadata",json!({"thread":dm})).await);
    assert!(app.chat_flags.state().photo.is_empty());
    assert_eq!(calls(&app,"group.edit_photo"),0);
    app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn original_deadline_and_caller_loss_keep_actual_lane_thread_and_slot_until_settlement() {
    for lose_caller in [false,true] {
        let (app,t) = fixture("good").await;
        let page = read(&app,&t).await;
        let context = page["value"]["context"].clone();
        if !lose_caller {app.chat_flags.state().photo.get_mut(context.as_str().unwrap()).unwrap().expires = Instant::now()+Duration::from_millis(100);}
        control(&app,"hold").await;
        let caller = tokio::spawn({let app=app.clone();let t=t.clone();async move {remove(&app,&t,&context).await}});
        wait(||calls(&app,"group.edit_photo") == 1).await;
        if lose_caller {caller.abort();}
        wait(||trace(&app).iter().any(|r|r.get("cancel").is_some())).await;
        assert_eq!(app.chat_flags.slots.available_permits(),3);
        assert!(app.action_lock(&t).await.is_err());
        let other = Thread {chat_id:"other".into(),..t.clone()};
        refused(&read(&app,&other).await);
        refused(&call(&app,"readGroupMetadata",json!({"thread":other})).await);
        assert!(app.chat_flags.state().photo.is_empty());
        control(&app,"release").await;
        let result = wait_step(caller).await;
        if lose_caller {assert!(result.is_err());} else {unknown(&result.unwrap());}
        wait(||app.chat_flags.slots.available_permits() == 4).await;
        assert!(app.action_lock(&t).await.is_ok());
        assert_eq!(calls(&app,"group.edit_photo"),1);
        // A later absent observation never repeats or repairs the consumed attempt.
        assert_eq!(read(&app,&t).await["value"]["state"],"absent");
        assert_eq!(calls(&app,"group.edit_photo"),1);
        app.shutdown().await;
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn four_photo_jobs_use_the_same_actual_service_slots_after_all_callers_leave() {
    let (app,t) = fixture("good").await;
    let mut threads = vec![t.clone()];
    for account in ["second","third","fourth"] {
        app.core.accounts().add(NewAccount::new("group_fixture").id(account)).await.unwrap();
        wait(||app.core.host().account("group_fixture",account).is_some_and(|a|a.me.is_some())).await;
        let owner = account.to_owned();
        app.core.ingest().with_ingest(move |i| -> ch_db::Result<()> {
            let tx = i.db().transaction()?;
            ch_db::insert_conversation(&tx,&ConversationRow {account_id:owner,chat_id:"group".into(),kind:"group".into(),created_at:1,..Default::default()})?;
            tx.commit()?; Ok(())
        }).await.unwrap().unwrap();
        threads.push(Thread {account_id:account.into(),..t.clone()});
    }
    let mut contexts = Vec::new();
    for thread in &threads {let page=read(&app,thread).await;assert_eq!(page["ok"],true,"{page}");contexts.push(page["value"]["context"].clone());}
    control(&app,"hold").await;
    let mut callers = Vec::new();
    for (thread,context) in threads.iter().cloned().zip(contexts) {
        let app = app.clone();
        callers.push(tokio::spawn(async move {remove(&app,&thread,&context).await}));
    }
    wait(||calls(&app,"group.edit_photo") == 4).await;
    for caller in callers {caller.abort();let _ = caller.await;}
    wait(||trace(&app).iter().filter(|r|r.get("cancel").is_some()).count() == 4).await;
    assert_eq!(app.chat_flags.slots.available_permits(),0);
    for thread in &threads {assert!(app.action_lock(thread).await.is_err());}
    let fifth = Thread {account_id:"fifth".into(),..t};
    refused(&read(&app,&fifth).await);
    refused(&call(&app,"readGroupMetadata",json!({"thread":fifth})).await);
    control(&app,"release").await;
    wait(||app.chat_flags.slots.available_permits() == 4).await;
    assert_eq!(calls(&app,"group.edit_photo"),4);
    for thread in &threads {assert!(app.action_lock(thread).await.is_ok());}
    app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn shutdown_drains_real_photo_work_even_after_both_callers_are_lost() {
    let (app,t) = fixture("hold-shutdown").await;
    let page = read(&app,&t).await;
    control(&app,"hold").await;
    let caller = tokio::spawn({let app=app.clone();let t=t.clone();let c=page["value"]["context"].clone();async move {remove(&app,&t,&c).await}});
    wait(||calls(&app,"group.edit_photo") == 1).await;
    caller.abort(); let _ = caller.await;
    let closing = tokio::spawn({let app=app.clone();async move {app.shutdown().await}});
    wait(||trace(&app).iter().any(|r|r["shutdownWaiting"] == true)).await;
    assert!(!closing.is_finished());
    closing.abort(); let _ = closing.await;
    assert_eq!(app.chat_flags.slots.available_permits(),3);
    assert!(app.action_lock(&t).await.is_err());
    assert!(App::open(CoreConfig::new(app.core.data_dir(),Arc::new(MemorySecretStore::new())),None).await.is_err());
    std::fs::write(app.core.data_dir().join("release-group-shutdown"),b"release").unwrap();
    wait_step(app.shutdown()).await;
    assert_eq!(app.chat_flags.slots.available_permits(),4);
    assert_eq!(trace(&app).iter().filter(|r|r["settledMethod"] == "group.edit_photo").count(),1);
}

#[tokio::test]
async fn immutable_support_fingerprint_and_original_restarted_client_cannot_be_adopted() {
    let (app,t) = fixture("good").await;
    let p = proof(&app,&t).await;
    for changed in ["api","method","manifest"] {
        let mut stale = p.clone();
        match changed {
            "api" => stale.support.api = "1.8.0".into(),
            "method" => stale.support.methods[1].capability = Some("group.edit"),
            "manifest" => stale.support.manifest.version = "0.0.1".into(),
            _ => unreachable!(),
        }
        app.chat_flags.state().photo.insert("stale".into(),stale);
        refused(&remove(&app,&t,&json!("stale")).await);
    }
    assert_eq!(calls(&app,"group.edit_photo"),0);
    app.core.host().restart_plugin("group_fixture").await.unwrap();
    wait(||app.core.host().plugin_state("group_fixture").and_then(|s|s.capabilities().cloned()).is_some_and(|caps|!Arc::ptr_eq(&p.original.target.caps,&caps))).await;
    app.chat_flags.state().photo.insert("original-client".into(),p);
    refused(&remove(&app,&t,&json!("original-client")).await);
    assert_eq!(calls(&app,"group.edit_photo"),0);
    app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn ttl_starts_before_original_read_rpc_and_row_loss_after_dispatch_stays_unknown() {
    let (app,t) = fixture("good").await;
    control(&app,"hold").await;
    let caller = tokio::spawn({let app=app.clone();let t=t.clone();async move {read(&app,&t).await}});
    wait(||calls(&app,"chats.get") == 1).await;
    let admitted_before = Instant::now();
    control(&app,"release").await;
    let page = wait_step(caller).await.unwrap();
    let p = app.chat_flags.state().photo[page["value"]["context"].as_str().unwrap()].clone();
    assert!(p.expires <= admitted_before+TTL);
    control(&app,"hold").await;
    let context = page["value"]["context"].clone();
    let caller = tokio::spawn({let app=app.clone();let t=t.clone();async move {remove(&app,&t,&context).await}});
    wait(||calls(&app,"group.edit_photo") == 1).await;
    app.core.ingest().with_ingest(|i|i.db().conn().execute("UPDATE conversation SET created_at=created_at+1 WHERE chat_id='group'",[])).await.unwrap().unwrap();
    control(&app,"release").await;
    unknown(&wait_step(caller).await.unwrap());
    assert_eq!(calls(&app,"group.edit_photo"),1);
    assert!(app.chat_flags.state().photo.is_empty());
    let new_read = read(&app,&t).await;
    assert_eq!(new_read["value"]["state"],"absent");
    assert_eq!(new_read["value"]["context"],Value::Null);
    assert_eq!(calls(&app,"group.edit_photo"),1);
    app.shutdown().await;
}
