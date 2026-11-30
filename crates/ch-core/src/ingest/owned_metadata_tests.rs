use super::*;
use crate::{host::MemorySecretStore,runtime::{Core,CoreConfig,NewAccount}};
use ch_db::ConversationRow;
use serde_json::json;
use std::sync::{Arc,atomic::{AtomicUsize,Ordering}};

async fn fixture() -> (tempfile::TempDir, Arc<Core>, AccountStorageObservation, MessageActionTarget) {
    let temp=tempfile::tempdir().unwrap();let folder=temp.path().join("plugins/metadata_fixture");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("plugin.json"),json!({"id":"metadata_fixture","name":"Synthetic metadata",
        "version":"0.0.1","api_version":"1.0.0","entry":["false"],"brand_color":"#123456",
        "multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
    let mut config=CoreConfig::new(temp.path(),Arc::new(MemorySecretStore::new()));config.autostart=false;
    let core=Arc::new(Core::open(config).await.unwrap());
    core.accounts().add(NewAccount::new("metadata_fixture").id("owner").no_start()).await.unwrap();
    let owner=core.accounts().storage_observation_for("owner").await.unwrap();
    let target=core.ingest().with_ingest(|ing| {
        let chat=ConversationRow {account_id:"owner".into(),chat_id:"chat".into(),kind:"group".into(),
            created_at:10,..Default::default()};
        let id=ch_db::insert_conversation(ing.db().conn(),&chat).unwrap();
        let chat=ch_db::get_conversation_by_id(ing.db().conn(),id).unwrap().unwrap();
        let messages=(1..=1).map(|key| {
            let row=MessageRow {conversation_id:id,message_id:key.to_string(),direction:"out".into(),sent_at:100,
                sender_id:Some("sender".into()),text:Some("Original".into()),created_at:20,..Default::default()};
            let id=ch_db::insert_message(ing.db().conn(),&row).unwrap();
            ch_db::get_message_by_id(ing.db().conn(),id).unwrap().unwrap()
        }).collect();
        MessageActionTarget {chat,topic:None,messages}
    }).await.unwrap();
    (temp,core,owner,target)
}


fn poll(id:&str,question:&str)->Poll {serde_json::from_value(json!({"id":id,"question":question,"options":[{"id":"a","text":"A","chosen":false}]})).unwrap()}
fn reaction(emoji:&str,count:u64)->Reaction {Reaction {key:ReactionKey::emoji(emoji),count,mine:false,my_count:None}}
enum Effect {Poll(Poll),Reactions(Vec<Reaction>)}
async fn seeded()->(tempfile::TempDir,Arc<Core>,AccountStorageObservation,MessageMetadataTarget) {
    let (temp,core,owner,mut message)=fixture().await;let id=message.messages[0].id;
    let row=core.ingest().with_ingest(move|ing| {
        let mut row=ch_db::get_message_by_id(ing.db().conn(),id).unwrap().unwrap();row.poll=Some(poll("poll","Original question"));
        ch_db::update_message(ing.db().conn(),&row).unwrap();row
    }).await.unwrap();message.messages[0]=row;
    (temp,core,owner,MessageMetadataTarget {message,reactions:None})
}
async fn row(core:&Core,id:i64)->MessageRow {
    core.ingest().with_ingest(move|ing|ch_db::get_message_by_id(ing.db().conn(),id).unwrap().unwrap()).await.unwrap()
}
async fn reactions(core:&Core,id:i64)->Vec<ReactionRow> {
    core.ingest().with_ingest(move|ing|ch_db::list_reactions(ing.db().conn(),id).unwrap()).await.unwrap()
}
async fn apply(core:&Core,owner:&AccountStorageObservation,target:MessageMetadataTarget,effect:Effect)->Result<MessageMetadataApplied> {
    let binding=core.accounts().storage_binding_for_observation(owner).await.unwrap();let owner=owner.clone();
    core.ingest().with_ingest(move|ing| {
        let effect=match &effect {Effect::Poll(value)=>MessageMetadataEffect::Poll(value),Effect::Reactions(value)=>MessageMetadataEffect::Reactions(value)};
        ing.apply_message_metadata_owned(&owner,&binding,&CancellationToken::new(),&target,effect,|_|Ok(()))
    }).await.unwrap()
}

#[tokio::test]
async fn poll_only_effect_keeps_current_content_reactions_and_versions_untouched() {
    let (_temp,core,owner,target)=seeded().await;let id=target.message.messages[0].id;
    core.ingest().with_ingest(move|ing| {
        let mut row=ch_db::get_message_by_id(ing.db().conn(),id).unwrap().unwrap();
        row.text=Some("Newer unrelated content".into());row.sender_name=Some("Current label".into());
        row.read_by=Some(vec!["reader".into()]);row.is_pinned=Some(true);row.edited=true;row.edited_at=Some(2000);
        ch_db::update_message(ing.db().conn(),&row).unwrap();ch_db::set_reactions(ing.db().conn(),id,&[reaction("😀",9)]).unwrap();
    }).await.unwrap();
    let before=row(&core,id).await;let actual=poll("poll","Actual new question");
    let result=apply(&core,&owner,target,Effect::Poll(actual.clone())).await.unwrap();
    assert_eq!(result.message.poll,Some(actual));assert!(result.reactions.is_none());
    let mut after=result.message;after.poll=before.poll.clone();after.updated_at=before.updated_at;assert_eq!(after,before);
    assert_eq!(reactions(&core,id).await[0].count,9);assert!(!result.applied.is_noop());
    assert_eq!(core.ingest().with_ingest(move|ing|ch_db::list_message_versions(ing.db().conn(),id).unwrap().len()).await.unwrap(),0);
    core.shutdown().await;
}

#[tokio::test]
async fn reaction_effect_keeps_actual_unsigned_observation_storage_and_unrelated_fields() {
    let (_temp,core,owner,mut target)=seeded().await;let id=target.message.messages[0].id;target.reactions=Some(vec![]);
    core.ingest().with_ingest(move|ing| {
        let mut row=ch_db::get_message_by_id(ing.db().conn(),id).unwrap().unwrap();row.text=Some("Current text".into());row.read_by=Some(vec!["reader".into()]);
        ch_db::update_message(ing.db().conn(),&row).unwrap();
    }).await.unwrap();let before=row(&core,id).await;
    let actual=vec![Reaction {key:ReactionKey::paid(),count:u64::MAX,mine:false,my_count:Some(0)},reaction("😀",9007199254740993)];
    let result=apply(&core,&owner,target,Effect::Reactions(actual)).await.unwrap();assert_eq!(result.message,before);
    let rows=result.reactions.unwrap();assert_eq!(rows[0].count,-1);assert_eq!(rows[0].my_count,Some(0));assert!(!rows[0].mine);
    assert_eq!(rows[1].count,9007199254740993i64);assert_eq!(rows[1].my_count,None);
    assert!(result.applied.changes.iter().any(|change|matches!(change,Change::ReactionsChanged {..})));
    assert_eq!(core.ingest().with_ingest(move|ing|ch_db::list_message_versions(ing.db().conn(),id).unwrap().len()).await.unwrap(),0);
    core.shutdown().await;
}

#[tokio::test]
async fn own_early_metadata_echo_converges_but_a_third_observation_is_never_overwritten() {
    for is_poll in [true,false] {for same in [true,false] {
        let (_temp,core,owner,mut target)=seeded().await;let id=target.message.messages[0].id;
        if !is_poll {target.reactions=Some(vec![]);}
        core.ingest().with_ingest(move|ing| {
            if is_poll {let mut row=ch_db::get_message_by_id(ing.db().conn(),id).unwrap().unwrap();
                row.poll=Some(poll("poll",if same {"Confirmed"} else {"Third"}));ch_db::update_message(ing.db().conn(),&row).unwrap();
            } else {ch_db::set_reactions(ing.db().conn(),id,&[reaction("😀",if same {8} else {9})]).unwrap();}
        }).await.unwrap();
        let result=apply(&core,&owner,target,if is_poll {Effect::Poll(poll("poll","Confirmed"))} else {Effect::Reactions(vec![reaction("😀",8)])}).await;
        if same {assert!(result.unwrap().applied.is_noop());} else {assert!(result.is_err());}
        if is_poll {assert_eq!(row(&core,id).await.poll.unwrap().question,if same {"Confirmed"} else {"Third"});}
        else {assert_eq!(reactions(&core,id).await[0].count,if same {8} else {9});}
        core.shutdown().await;
    }}
}

#[tokio::test]
async fn canonical_reaction_set_ignores_position_but_preserves_none_zero_and_explicit_false() {
    let (_temp,core,owner,mut target)=seeded().await;let id=target.message.messages[0].id;
    core.ingest().with_ingest(move|ing|ch_db::set_reactions(ing.db().conn(),id,&[reaction("😀",2),reaction("❤️",3)]).unwrap()).await.unwrap();
    target.reactions=Some(reactions(&core,id).await);
    core.ingest().with_ingest(move|ing|ch_db::set_reactions(ing.db().conn(),id,&[reaction("❤️",3),reaction("😀",2)]).unwrap()).await.unwrap();
    let mut confirmed=reaction("😀",2);confirmed.my_count=Some(0);
    apply(&core,&owner,target.clone(),Effect::Reactions(vec![confirmed.clone(),reaction("❤️",3)])).await.unwrap();
    let now=reactions(&core,id).await;assert_eq!(now[0].my_count,Some(0));assert!(!now[0].mine);
    // A third mine/metadata observation must not be hidden by key-only equality.
    core.ingest().with_ingest(move|ing| {confirmed.mine=true;ch_db::set_reactions(ing.db().conn(),id,&[confirmed,reaction("❤️",3)]).unwrap();}).await.unwrap();
    assert!(apply(&core,&owner,target,Effect::Reactions(vec![reaction("😀",7)])).await.is_err());core.shutdown().await;
}

#[tokio::test]
async fn known_original_or_enriched_poll_identity_cannot_be_replaced_or_omitted() {
    for missing in [true,false] {
        let (_temp,core,owner,target)=seeded().await;let id=target.message.messages[0].id;
        let mut foreign=poll("foreign","Other");if missing {foreign.id=None;}
        assert!(apply(&core,&owner,target,Effect::Poll(foreign)).await.is_err());assert_eq!(row(&core,id).await.poll.unwrap().id.as_deref(),Some("poll"));core.shutdown().await;
    }
}

#[tokio::test]
async fn sql_limit_detects_overflow_and_poll_path_has_no_new_reaction_limit() {
    let (_temp,core,owner,target)=seeded().await;let id=target.message.messages[0].id;
    core.ingest().with_ingest(move|ing|ch_db::set_reactions(ing.db().conn(),id,&(0..130).map(|i|reaction(&format!("synthetic-{i}"),1)).collect::<Vec<_>>()).unwrap()).await.unwrap();
    assert_eq!(core.ingest().with_ingest(move|ing|ch_db::list_reactions_bounded(ing.db().conn(),id,129).unwrap().len()).await.unwrap(),129);
    let mut reaction_target=target.clone();reaction_target.reactions=Some(vec![]);
    assert!(apply(&core,&owner,reaction_target,Effect::Reactions(vec![])).await.is_err());
    apply(&core,&owner,target,Effect::Poll(poll("poll","Updated"))).await.unwrap();assert_eq!(reactions(&core,id).await.len(),130);core.shutdown().await;
}

#[tokio::test]
async fn actual_reaction_sql_failure_and_late_control_refusal_roll_back_the_whole_effect() {
    for trigger in [true,false] {
        let (_temp,core,owner,mut target)=seeded().await;let id=target.message.messages[0].id;target.reactions=Some(vec![]);
        if trigger {core.ingest().with_ingest(move|ing|ing.db().conn().execute_batch("CREATE TRIGGER refuse_metadata_reaction BEFORE INSERT ON message_reaction BEGIN SELECT RAISE(ABORT,'synthetic refusal'); END;").unwrap()).await.unwrap();}
        let binding=core.accounts().storage_binding_for_observation(&owner).await.unwrap();let old=owner.clone();
        let result=core.ingest().with_ingest(move|ing| {
            let count=std::cell::Cell::new(0);
            ing.apply_message_metadata_owned(&old,&binding,&CancellationToken::new(),&target,MessageMetadataEffect::Reactions(&[reaction("😀",4)]),|_| {
                count.set(count.get()+1);if !trigger && count.get()>1 {Err(refused())} else {Ok(())}
            })
        }).await.unwrap();assert!(result.is_err());assert!(reactions(&core,id).await.is_empty());core.shutdown().await;
    }
}

#[tokio::test]
async fn stopped_control_replaced_row_parent_topic_and_sender_are_never_adopted() {
    for mutation in ["row","parent","topic","sender","deleted","scheduled","stop"] {
        let (_temp,core,owner,target)=seeded().await;let id=target.message.messages[0].id;let conv=target.message.chat.id;
        let mutation=mutation.to_owned();let stopped=CancellationToken::new();if mutation=="stop" {stopped.cancel();}
        core.ingest().with_ingest(move|ing| {
            let sql=match mutation.as_str() {
                "row"=>"UPDATE message SET created_at=created_at+1 WHERE id=?1",
                "parent"=>"UPDATE conversation SET created_at=created_at+1 WHERE id=?1",
                "topic"=>"UPDATE message SET topic_id='foreign' WHERE id=?1",
                "sender"=>"UPDATE message SET sender_id='foreign' WHERE id=?1",
                "deleted"=>"UPDATE message SET deleted_at=123 WHERE id=?1",
                "scheduled"=>"UPDATE message SET is_scheduled=1 WHERE id=?1",
                _=>"UPDATE message SET id=id WHERE id=?1",
            };ing.db().conn().execute(sql,[if mutation=="parent" {conv} else {id}]).unwrap();
        }).await.unwrap();
        let binding=core.accounts().storage_binding_for_observation(&owner).await.unwrap();
        let result=core.ingest().with_ingest(move|ing|ing.apply_message_metadata_owned(&owner,&binding,&stopped,&target,MessageMetadataEffect::Poll(&poll("poll","New")),|_|Ok(()))).await.unwrap();
        assert!(result.is_err());assert_eq!(row(&core,id).await.poll.unwrap().question,"Original question");core.shutdown().await;
    }
}

#[tokio::test]
async fn revoked_equal_birth_owner_cannot_borrow_a_new_genuine_binding() {
    let (_temp,core,owner,target)=seeded().await;let birth=owner.owner().created_at;
    core.accounts().remove("owner").await.unwrap();core.accounts().add(NewAccount::new("metadata_fixture").id("owner").no_start()).await.unwrap();
    let replacement=target.message.clone();
    let target=core.ingest().with_ingest(move|ing| {
        let conn=ing.db().conn();conn.execute("UPDATE account SET created_at=?1 WHERE account_id='owner'",[birth]).unwrap();
        let conv=ch_db::insert_conversation(conn,&replacement.chat).unwrap();
        let mut message=replacement.messages[0].clone();message.conversation_id=conv;message.text=Some("Replacement owner data".into());
        let rowid=ch_db::insert_message(conn,&message).unwrap();
        MessageMetadataTarget {message:MessageActionTarget {
            chat:ch_db::get_conversation_by_id(conn,conv).unwrap().unwrap(),topic:None,
            messages:vec![ch_db::get_message_by_id(conn,rowid).unwrap().unwrap()],
        },reactions:None}
    }).await.unwrap();
    let fresh=core.accounts().storage_observation_for("owner").await.unwrap();
    assert_ne!(owner,fresh);assert_eq!(owner.owner().created_at,fresh.owner().created_at);
    // Even valid replacement rows and a genuine new binding cannot lend authority
    // to the revoked observation. Missing targets cannot mask this refusal.
    let binding=core.accounts().storage_binding_for_observation(&fresh).await.unwrap();
    let result=core.ingest().with_ingest(move|ing|ing.apply_message_metadata_owned(&owner,&binding,&CancellationToken::new(),&target,MessageMetadataEffect::Poll(&poll("poll","New")),|_|Ok(()))).await.unwrap();
    assert!(result.is_err());core.shutdown().await;
}

#[tokio::test]
async fn invalid_metadata_shapes_refuse_without_writes_or_new_message_stubs() {
    let (_temp,core,owner,target)=seeded().await;let id=target.message.messages[0].id;
    for bad in [vec![reaction("😀",1),reaction("😀",2)],
        vec![Reaction {key:ReactionKey::Paid {paid:false},count:1,mine:false,my_count:None}],
        vec![reaction("",1)],(0..129).map(|i|reaction(&format!("synthetic-{i}"),1)).collect()] {
        let mut captured=target.clone();captured.reactions=Some(vec![]);
        assert!(apply(&core,&owner,captured,Effect::Reactions(bad)).await.is_err());
    }
    let mut wrong=target.clone();wrong.reactions=Some(vec![]);
    assert!(apply(&core,&owner,wrong,Effect::Poll(poll("poll","New"))).await.is_err());
    assert!(apply(&core,&owner,target,Effect::Reactions(vec![])).await.is_err());
    assert!(reactions(&core,id).await.is_empty());assert_eq!(row(&core,id).await.poll.unwrap().question,"Original question");core.shutdown().await;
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
    let (_temp,core,owner,target)=seeded().await;
    let binding=core.accounts().storage_binding_for_observation(&owner).await.unwrap();
    let gate=Arc::new(Gate::default());let release=Release(gate.clone());let held=gate.clone();let original=owner.clone();
    let (send,receive)=tokio::sync::oneshot::channel();
    let caller={let core=core.clone();tokio::spawn(async move {core.ingest().with_ingest(move|ing| {
        let calls=AtomicUsize::new(0);let reply=poll("poll","Uncommitted");
        let result=ing.apply_message_metadata_owned(&original,&binding,&CancellationToken::new(),&target,MessageMetadataEffect::Poll(&reply),|_| {
            if calls.fetch_add(1,Ordering::SeqCst)==1 {held.hold();}Ok(())
        });let _=send.send(result.is_err());
    }).await})};
    gate.reached().await;caller.abort();let _=caller.await;
    let removing={let core=core.clone();tokio::spawn(async move {core.accounts().remove("owner").await})};
    tokio::time::timeout(std::time::Duration::from_secs(5),owner.revocation().cancelled()).await.unwrap();
    assert!(!removing.is_finished(),"the actual writer binding still holds removal");
    release.0.release();assert!(tokio::time::timeout(std::time::Duration::from_secs(5),receive).await.unwrap().unwrap());
    tokio::time::timeout(std::time::Duration::from_secs(5),removing).await.unwrap().unwrap().unwrap();
    assert!(core.ingest().with_ingest(|ing|ch_db::conversation_rowid(ing.db().conn(),"owner","chat").unwrap()).await.unwrap().is_none());core.shutdown().await;
}
