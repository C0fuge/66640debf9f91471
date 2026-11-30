use super::*;
use crate::{host::MemorySecretStore, runtime::{Core, CoreConfig, NewAccount}};
use serde_json::{Value, json};
use std::sync::{Arc, atomic::{AtomicUsize, Ordering}};

async fn fixture() -> (tempfile::TempDir, Arc<Core>, AccountStorageObservation, MessageActionTarget) {
    let temp=tempfile::tempdir().unwrap();let folder=temp.path().join("plugins/action_fixture");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("plugin.json"),json!({"id":"action_fixture","name":"Synthetic actions",
        "version":"0.0.1","api_version":"1.0.0","entry":["false"],"brand_color":"#123456",
        "multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
    let mut config=CoreConfig::new(temp.path(),Arc::new(MemorySecretStore::new()));config.autostart=false;
    let core=Arc::new(Core::open(config).await.unwrap());
    core.accounts().add(NewAccount::new("action_fixture").id("owner").no_start()).await.unwrap();
    let owner=core.accounts().storage_observation_for("owner").await.unwrap();
    let target=core.ingest().with_ingest(|ing| {
        let chat=ConversationRow {account_id:"owner".into(),chat_id:"chat".into(),kind:"group".into(),
            created_at:10,..Default::default()};
        let id=ch_db::insert_conversation(ing.db().conn(),&chat).unwrap();
        let chat=ch_db::get_conversation_by_id(ing.db().conn(),id).unwrap().unwrap();
        let messages=(1..=2).map(|key| {
            let row=MessageRow {conversation_id:id,message_id:key.to_string(),direction:"out".into(),sent_at:100,
                sender_id:Some("sender".into()),text:Some("Original".into()),created_at:20,..Default::default()};
            let id=ch_db::insert_message(ing.db().conn(),&row).unwrap();
            ch_db::get_message_by_id(ing.db().conn(),id).unwrap().unwrap()
        }).collect();
        MessageActionTarget {chat,topic:None,messages}
    }).await.unwrap();
    (temp,core,owner,target)
}

fn message(text: &str, fields: Value) -> Message {
    let mut value=json!({"id":"1","chat_id":"chat","direction":"out","sent_at":"1970-01-01T00:00:00.100Z","text":text});
    value.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());serde_json::from_value(value).unwrap()
}
enum Effect {Edit(Box<Message>), Delete, Pin(bool)}
async fn apply(core: &Core, owner: &AccountStorageObservation, target: MessageActionTarget, effect: Effect) -> Result<Applied> {
    let binding=core.accounts().storage_binding_for_observation(owner).await.unwrap();let owner=owner.clone();
    core.ingest().with_ingest(move|ing| {
        let effect=match &effect {Effect::Edit(value)=>MessageActionEffect::Edited(value),Effect::Delete=>MessageActionEffect::Deleted,Effect::Pin(value)=>MessageActionEffect::Pinned(*value)};
        ing.apply_message_action_owned(&owner,&binding,&CancellationToken::new(),&target,effect,|_|Ok(()))
    }).await.unwrap()
}
async fn row(core: &Core, id: &str) -> Option<MessageRow> {
    let id=id.to_owned();core.ingest().with_ingest(move|ing| {
        let chat=ch_db::conversation_rowid(ing.db().conn(),"owner","chat").unwrap()?;
        ch_db::get_message(ing.db().conn(),chat,&id).unwrap()
    }).await.unwrap()
}
async fn versions(core: &Core, id: i64) -> usize {
    core.ingest().with_ingest(move|ing|ch_db::list_message_versions(ing.db().conn(),id).unwrap().len()).await.unwrap()
}

#[tokio::test]
async fn confirmed_plain_edit_uses_one_version_and_keeps_unrelated_current_metadata() {
    let (_temp,core,owner,mut target)=fixture().await;target.messages.truncate(1);let id=target.messages[0].id;
    core.ingest().with_ingest(move|ing| {
        let mut row=ch_db::get_message_by_id(ing.db().conn(),id).unwrap().unwrap();
        row.sender_name=Some("Current label".into());row.read_by=Some(vec!["reader".into()]);row.views=Some(99);
        row.is_pinned=Some(true);row.delivery=Some("read".into());ch_db::update_message(ing.db().conn(),&row).unwrap();
        ch_db::set_reactions(ing.db().conn(),id,&[serde_json::from_value(json!({"key":{"emoji":"😀"},"count":8,"mine":false})).unwrap()]).unwrap();
    }).await.unwrap();
    let result=apply(&core,&owner,target,Effect::Edit(Box::new(message("Confirmed",json!({"edited":true,
        "sender_name":"Old label","read_by":[],"views":1,"is_pinned":false,"delivery":"sent",
        "reactions":[],"media":{"kind":"photo","path":"/synthetic/never-import"}}))))).await.unwrap();
    assert!(result.changes.iter().any(|change|matches!(change,Change::MessageEdited {snapshot:true,..})));
    let row=row(&core,"1").await.unwrap();assert_eq!(row.text.as_deref(),Some("Confirmed"));assert!(row.edited);
    assert_eq!(row.sender_name.as_deref(),Some("Current label"));assert_eq!(row.read_by,Some(vec!["reader".into()]));
    assert_eq!(row.views,Some(99));assert_eq!(row.is_pinned,Some(true));assert_eq!(row.delivery.as_deref(),Some("read"));
    assert!(row.media.is_none());assert_eq!(versions(&core,id).await,1);
    assert_eq!(core.ingest().with_ingest(move|ing|ch_db::list_reactions(ing.db().conn(),id).unwrap()[0].count).await.unwrap(),8);
    core.shutdown().await;
}

#[tokio::test]
async fn own_early_edit_echo_converges_once_but_newer_timestamp_free_content_refuses() {
    for early in [true,false] {
        let (_temp,core,owner,mut target)=fixture().await;target.messages.truncate(1);let id=target.messages[0].id;
        let reply=message("Confirmed",json!({"entities":[],"edited":true}));let echo=if early {reply.clone()} else {message("Newer canonical",json!({"entities":[],"edited":true}))};
        core.ingest().with_ingest(move|ing|ing.apply_edited("action_fixture","owner",&echo)).await.unwrap().unwrap();
        assert_eq!(versions(&core,id).await,1);
        let result=apply(&core,&owner,target,Effect::Edit(Box::new(reply))).await;
        if early {assert!(result.unwrap().is_noop());} else {assert!(result.is_err());}
        assert_eq!(row(&core,"1").await.unwrap().text.as_deref(),Some(if early {"Confirmed"} else {"Newer canonical"}));
        assert_eq!(versions(&core,id).await,1);core.shutdown().await;
    }
}

#[tokio::test]
async fn absent_entities_preserve_original_none_and_explicit_empty_is_a_real_version() {
    let (_temp,core,owner,mut target)=fixture().await;target.messages.truncate(1);let id=target.messages[0].id;
    assert!(apply(&core,&owner,target.clone(),Effect::Edit(Box::new(message("Original",json!({}))))).await.unwrap().is_noop());
    assert_eq!(versions(&core,id).await,0);assert!(row(&core,"1").await.unwrap().entities.is_none());
    apply(&core,&owner,target,Effect::Edit(Box::new(message("Original",json!({"entities":[]}))))).await.unwrap();
    assert_eq!(row(&core,"1").await.unwrap().entities,Some(vec![]));assert_eq!(versions(&core,id).await,1);core.shutdown().await;
}

#[tokio::test]
async fn known_newer_edit_timestamp_is_never_ignored_as_a_successful_effect() {
    for edited_at in [Value::Null,json!("1970-01-01T00:00:01.000Z")] {
        let (_temp,core,owner,mut target)=fixture().await;target.messages.truncate(1);let id=target.messages[0].id;
        core.ingest().with_ingest(move|ing| {
            let mut row=ch_db::get_message_by_id(ing.db().conn(),id).unwrap().unwrap();row.edited=true;row.edited_at=Some(2000);
            ch_db::update_message(ing.db().conn(),&row).unwrap();
        }).await.unwrap();target.messages[0]=row(&core,"1").await.unwrap();
        assert!(apply(&core,&owner,target,Effect::Edit(Box::new(message("Older response",json!({"edited":true,"edited_at":edited_at}))))).await.is_err());
        assert_eq!(row(&core,"1").await.unwrap().text.as_deref(),Some("Original"));assert_eq!(versions(&core,id).await,0);core.shutdown().await;
    }
}

#[tokio::test]
async fn edit_and_pin_refuse_missing_or_tombstoned_targets_while_delete_converges_to_absence() {
    for tombstone in [false,true] {
        let (_temp,core,owner,mut target)=fixture().await;let id=target.messages[0].id;
        core.ingest().with_ingest(move|ing| {
            if tombstone {
                let mut row=ch_db::get_message_by_id(ing.db().conn(),id).unwrap().unwrap();row.deleted_at=Some(1000);row.deleted_by=Some("other".into());
                ch_db::update_message(ing.db().conn(),&row).unwrap();
            } else {ch_db::delete_message(ing.db().conn(),id).unwrap();}
        }).await.unwrap();
        let batch=target.clone();target.messages.truncate(1);
        assert!(apply(&core,&owner,target.clone(),Effect::Edit(Box::new(message("Late",json!({"edited":true}))))).await.is_err());
        assert!(apply(&core,&owner,target,Effect::Pin(true)).await.is_err());
        apply(&core,&owner,batch,Effect::Delete).await.unwrap();assert!(row(&core,"1").await.is_none());assert!(row(&core,"2").await.is_none());core.shutdown().await;
    }
}

#[tokio::test]
async fn pin_updates_only_pin_and_allows_original_unknown_sender_to_be_enriched() {
    let (_temp,core,owner,mut target)=fixture().await;target.messages.truncate(1);let id=target.messages[0].id;
    target.messages[0]=core.ingest().with_ingest(move|ing| {
        let mut row=ch_db::get_message_by_id(ing.db().conn(),id).unwrap().unwrap();row.sender_id=None;
        ch_db::update_message(ing.db().conn(),&row).unwrap();row
    }).await.unwrap();
    core.ingest().with_ingest(move|ing| {
        let mut row=ch_db::get_message_by_id(ing.db().conn(),id).unwrap().unwrap();row.text=Some("Newer text".into());
        row.sender_id=Some("sender".into());row.read_by=Some(vec!["reader".into()]);row.is_scheduled=true;ch_db::update_message(ing.db().conn(),&row).unwrap();
    }).await.unwrap();let before=row(&core,"1").await.unwrap();
    apply(&core,&owner,target.clone(),Effect::Pin(true)).await.unwrap();
    let mut after=row(&core,"1").await.unwrap();assert_eq!(after.is_pinned,Some(true));after.is_pinned=before.is_pinned;after.updated_at=before.updated_at;
    assert_eq!(after,before);assert!(apply(&core,&owner,target,Effect::Pin(true)).await.unwrap().is_noop());assert_eq!(versions(&core,id).await,0);core.shutdown().await;
}

#[tokio::test]
async fn replaced_selected_incarnation_refuses_the_entire_delete_batch() {
    let (_temp,core,owner,target)=fixture().await;let id=target.messages[1].id;
    core.ingest().with_ingest(move|ing| {
        let mut replacement=ch_db::get_message_by_id(ing.db().conn(),id).unwrap().unwrap();
        ch_db::delete_message(ing.db().conn(),id).unwrap();replacement.created_at+=1;replacement.text=Some("Replacement".into());
        ch_db::insert_message(ing.db().conn(),&replacement).unwrap();
    }).await.unwrap();let before=row(&core,"1").await.unwrap();
    assert!(apply(&core,&owner,target,Effect::Delete).await.is_err());assert_eq!(row(&core,"1").await.unwrap(),before);
    assert_eq!(row(&core,"2").await.unwrap().text.as_deref(),Some("Replacement"));core.shutdown().await;
}

#[tokio::test]
async fn real_second_delete_sql_failure_rolls_back_first_row_and_callback_refusal_rolls_back_edit_version() {
    let (_temp,core,owner,mut target)=fixture().await;
    core.ingest().with_ingest(|ing|ing.db().conn().execute_batch("CREATE TRIGGER refuse_second_delete BEFORE DELETE ON message WHEN OLD.message_id='2' BEGIN SELECT RAISE(ABORT,'synthetic SQL refusal'); END;").unwrap()).await.unwrap();
    let result=apply(&core,&owner,target.clone(),Effect::Delete).await;assert!(matches!(result,Err(IngestError::Db(ch_db::Error::Sqlite(_)))));
    assert!(row(&core,"1").await.is_some());assert!(row(&core,"2").await.is_some());
    target.messages.truncate(1);let id=target.messages[0].id;let binding=core.accounts().storage_binding_for_observation(&owner).await.unwrap();
    let result=core.ingest().with_ingest(move|ing| {
        let calls=AtomicUsize::new(0);let reply=message("Must roll back",json!({"edited":true}));
        ing.apply_message_action_owned(&owner,&binding,&CancellationToken::new(),&target,MessageActionEffect::Edited(&reply),|_| {
            if calls.fetch_add(1,Ordering::SeqCst)==1 {return Err(refused());}Ok(())
        })
    }).await.unwrap();assert!(result.is_err());assert_eq!(row(&core,"1").await.unwrap().text.as_deref(),Some("Original"));
    assert_eq!(versions(&core,id).await,0);core.shutdown().await;
}

#[tokio::test]
async fn changed_parent_topic_or_sender_identity_cannot_adopt_an_old_pin() {
    for changed in ["parent","topic","sender"] {
        let (_temp,core,owner,mut target)=fixture().await;target.messages.truncate(1);
        if changed=="topic" {
            let (topic,message)=core.ingest().with_ingest(|ing| {
                let conn=ing.db().conn();let chat=ch_db::conversation_rowid(conn,"owner","chat").unwrap().unwrap();
                let topic=TopicRow {conversation_id:chat,topic_id:"topic".into(),title:"Topic".into(),created_at:30,..Default::default()};
                ch_db::insert_topic(conn,&topic).unwrap();let mut row=ch_db::get_message(conn,chat,"1").unwrap().unwrap();row.topic_id=Some("topic".into());
                ch_db::update_message(conn,&row).unwrap();(ch_db::get_topic(conn,chat,"topic").unwrap().unwrap(),row)
            }).await.unwrap();target.topic=Some(topic);target.messages[0]=message;
        }
        let changed=changed.to_owned();core.ingest().with_ingest(move|ing| {
            let sql=match changed.as_str() {
                "parent"=>"UPDATE conversation SET created_at=created_at+1 WHERE chat_id='chat'",
                "topic"=>"UPDATE topic SET created_at=created_at+1 WHERE topic_id='topic'",
                _=>"UPDATE message SET sender_id='different-sender' WHERE message_id='1'",
            };ing.db().conn().execute(sql,[]).unwrap();
        }).await.unwrap();let before=row(&core,"1").await.unwrap();
        assert!(apply(&core,&owner,target,Effect::Pin(true)).await.is_err());assert_eq!(row(&core,"1").await.unwrap(),before);core.shutdown().await;
    }
}

#[tokio::test]
async fn original_observation_cannot_borrow_a_recreated_equal_birth_owners_genuine_binding() {
    let (_temp,core,owner,mut target)=fixture().await;target.messages.truncate(1);let birth=owner.owner().created_at;
    core.accounts().remove("owner").await.unwrap();core.accounts().add(NewAccount::new("action_fixture").id("owner").no_start()).await.unwrap();
    let replacement=target.clone();core.ingest().with_ingest(move|ing| {
        let conn=ing.db().conn();conn.execute("UPDATE account SET created_at=?1 WHERE account_id='owner'",[birth]).unwrap();
        let chat=ch_db::insert_conversation(conn,&replacement.chat).unwrap();
        let mut row=replacement.messages[0].clone();row.conversation_id=chat;row.text=Some("Replacement owner data".into());
        ch_db::insert_message(conn,&row).unwrap();
    }).await.unwrap();let current=core.accounts().storage_observation_for("owner").await.unwrap();
    assert_ne!(owner,current);assert_eq!(owner.owner().created_at,current.owner().created_at);
    let binding=core.accounts().storage_binding_for_observation(&current).await.unwrap();let before=row(&core,"1").await.unwrap();
    let result=core.ingest().with_ingest(move|ing|ing.apply_message_action_owned(&owner,&binding,&CancellationToken::new(),&target,
        MessageActionEffect::Pinned(true),|_|Ok(()))).await.unwrap();
    assert!(result.is_err());assert_eq!(row(&core,"1").await.unwrap(),before);core.shutdown().await;
}

#[tokio::test]
async fn enriched_current_sender_refuses_a_contradictory_edit_identity_without_replaying_or_clearing_it() {
    for sender in [Some("different"),None] {
        let (_temp,core,owner,mut target)=fixture().await;target.messages.truncate(1);let id=target.messages[0].id;
        target.messages[0]=core.ingest().with_ingest(move|ing| {
            let mut row=ch_db::get_message_by_id(ing.db().conn(),id).unwrap().unwrap();row.sender_id=None;
            ch_db::update_message(ing.db().conn(),&row).unwrap();row
        }).await.unwrap();
        core.ingest().with_ingest(move|ing| {
            let mut row=ch_db::get_message_by_id(ing.db().conn(),id).unwrap().unwrap();row.sender_id=Some("sender".into());
            ch_db::update_message(ing.db().conn(),&row).unwrap();
        }).await.unwrap();
        let reply=message("Confirmed",json!({"sender_id":sender,"edited":true}));
        let result=apply(&core,&owner,target,Effect::Edit(Box::new(reply))).await;
        assert_eq!(result.is_ok(),sender.is_none());let current=row(&core,"1").await.unwrap();assert_eq!(current.sender_id.as_deref(),Some("sender"));
        assert_eq!(current.text.as_deref(),Some(if sender.is_none() {"Confirmed"} else {"Original"}));core.shutdown().await;
    }
}

#[tokio::test]
async fn returned_edit_scope_direction_and_sent_identity_are_checked_without_creating_any_stub() {
    for fields in [json!({"id":"foreign"}),json!({"chat_id":"foreign"}),json!({"topic_id":"foreign"}),
        json!({"direction":"in"}),json!({"sent_at":"1970-01-01T00:00:00.101Z"})] {
        let (_temp,core,owner,mut target)=fixture().await;target.messages.truncate(1);let id=target.messages[0].id;
        assert!(apply(&core,&owner,target,Effect::Edit(Box::new(message("Foreign reply",fields)))).await.is_err());
        assert_eq!(row(&core,"1").await.unwrap().text.as_deref(),Some("Original"));assert_eq!(versions(&core,id).await,0);
        assert_eq!(core.ingest().with_ingest(|ing|ing.db().conn().query_row("SELECT count(*) FROM conversation",[],|row|row.get::<_,i64>(0)).unwrap()).await.unwrap(),1);
        core.shutdown().await;
    }
}

#[derive(Default)]
struct Gate {
    reached:AtomicUsize, open:std::sync::Mutex<bool>, released:std::sync::Condvar,
}
impl Gate {
    fn hold(&self) {
        self.reached.fetch_add(1,Ordering::SeqCst);let mut open=self.open.lock().unwrap();
        while !*open {open=self.released.wait(open).unwrap();}
    }
    fn release(&self) {*self.open.lock().unwrap()=true;self.released.notify_all();}
    async fn reached(&self) {
        tokio::time::timeout(std::time::Duration::from_secs(5),async {
            while self.reached.load(Ordering::SeqCst)==0 {tokio::time::sleep(std::time::Duration::from_millis(5)).await;}
        }).await.unwrap();
    }
}
// The blocking callback retains only the inner Arc; test-owner unwind releases it.
struct Release(Arc<Gate>);
impl Drop for Release {fn drop(&mut self) {self.0.release();}}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn actual_owned_writer_retains_original_binding_after_caller_loss_until_revoked_removal_drains() {
    let (_temp,core,owner,mut target)=fixture().await;target.messages.truncate(1);
    let binding=core.accounts().storage_binding_for_observation(&owner).await.unwrap();
    let gate=Arc::new(Gate::default());let release=Release(gate.clone());let held=gate.clone();let original=owner.clone();
    let (send,receive)=tokio::sync::oneshot::channel();
    let caller={let core=core.clone();tokio::spawn(async move {core.ingest().with_ingest(move|ing| {
        let calls=AtomicUsize::new(0);let reply=message("Uncommitted",json!({"edited":true}));
        let result=ing.apply_message_action_owned(&original,&binding,&CancellationToken::new(),&target,MessageActionEffect::Edited(&reply),|_| {
            if calls.fetch_add(1,Ordering::SeqCst)==1 {held.hold();}Ok(())
        });let _=send.send(result.is_err());
    }).await})};
    gate.reached().await;caller.abort();let _=caller.await;
    let removing={let core=core.clone();tokio::spawn(async move {core.accounts().remove("owner").await})};
    tokio::time::timeout(std::time::Duration::from_secs(5),owner.revocation().cancelled()).await.unwrap();
    assert!(!removing.is_finished(),"the actual writer binding still holds removal");
    release.0.release();assert!(tokio::time::timeout(std::time::Duration::from_secs(5),receive).await.unwrap().unwrap());
    tokio::time::timeout(std::time::Duration::from_secs(5),removing).await.unwrap().unwrap().unwrap();
    assert!(row(&core,"1").await.is_none());core.shutdown().await;
}
