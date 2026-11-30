use super::*;
use crate::{host::MemorySecretStore,runtime::{Core,CoreConfig,NewAccount}};
use serde_json::json;
use std::sync::{Arc,atomic::{AtomicUsize,Ordering}};

async fn fixture()->(tempfile::TempDir,Arc<Core>,AccountStorageObservation) {
    let dir=tempfile::tempdir().unwrap();let plugin=dir.path().join("plugins/folder_fixture");std::fs::create_dir_all(&plugin).unwrap();
    std::fs::write(plugin.join("plugin.json"),json!({"id":"folder_fixture","name":"Synthetic folders","version":"0.0.0","api_version":"1.3.0","entry":["false"],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
    let mut config=CoreConfig::new(dir.path(),Arc::new(MemorySecretStore::new()));config.autostart=false;
    let core=Arc::new(Core::open(config).await.unwrap());core.accounts().add(NewAccount::new("folder_fixture").id("owner").no_start()).await.unwrap();
    let owner=core.accounts().storage_observation_for("owner").await.unwrap();
    (dir,core,owner)
}
fn folder(title:&str)->Folder {serde_json::from_value(json!({"id":"kept","title":title,"kind":"chatlist","matching":"telegram","is_shared":null,"chat_ids":["explicit"],"rules":{"pinned_chat_ids":["pin"]}})).unwrap()}
async fn snapshot(core:&Core)->FolderSnapshot {core.ingest().with_ingest(|ing|folder_snapshot(ing.db().conn(),"owner").unwrap()).await.unwrap()}
async fn apply(core:&Core,owner:AccountStorageObservation,revision:[u8;32],folders:Vec<Folder>)->Result<(Applied,FolderSnapshot)> {
    core.ingest().with_ingest(move|ing|ing.apply_folders_snapshot_owned(&owner,&CancellationToken::new(),&revision,&folders,|_|Ok(()))).await.unwrap()
}
#[tokio::test]
async fn canonical_revision_tracks_semantics_and_only_folder_source_evidence() {
    let (_dir,core,owner)=fixture().await;let initial=snapshot(&core).await;
    apply(&core,owner,initial.revision,vec![folder("Literal")]).await.unwrap();let original=snapshot(&core).await;
    core.ingest().with_ingest(|ing| {
        let tx=ing.db().transaction().unwrap();tx.execute("UPDATE folder SET updated_at=updated_at+100",[]).unwrap();
        ch_db::set_chat_platform_folders(&tx,"owner","chat-evidence",&["kept".into()]).unwrap();
        ch_db::set_folder_chat(&tx,"owner","kept","owner","local-evidence",true).unwrap();
        ch_db::insert_conversation(&tx,&ConversationRow {account_id:"owner".into(),chat_id:"new-chat".into(),..Default::default()}).unwrap();tx.commit().unwrap();
    }).await.unwrap();assert_eq!(snapshot(&core).await.revision,original.revision);
    core.ingest().with_ingest(|ing|ch_db::set_folder_chats(ing.db().conn(),"owner","kept",&[("owner".into(),"changed".into())]).unwrap()).await.unwrap();
    assert_ne!(snapshot(&core).await.revision,original.revision);core.shutdown().await;
}
#[tokio::test]
async fn actual_writer_cas_precedes_wholesale_and_returns_new_snapshot_without_rechecking_old() {
    let (_dir,core,owner)=fixture().await;let initial=snapshot(&core).await;
    let (_,first)=apply(&core,owner.clone(),initial.revision,vec![folder("Before")]).await.unwrap();
    core.ingest().with_ingest(|ing| {ch_db::set_chat_platform_folders(ing.db().conn(),"owner","chat-only",&["kept".into()]).unwrap();ch_db::set_folder_chat(ing.db().conn(),"owner","kept","owner","local-only",true).unwrap();}).await.unwrap();
    let mut replacement=folder("After");replacement.chat_ids=None;replacement.rules=None;
    let (applied,new)=apply(&core,owner.clone(),first.revision,vec![replacement]).await.unwrap();assert!(!applied.is_noop());assert_ne!(new.revision,first.revision);assert!(new.explicit.is_empty());
    let union=core.ingest().with_ingest(|ing|ch_db::folder_members(ing.db().conn(),"owner","kept").unwrap()).await.unwrap();assert_eq!(union,[("owner".into(),"chat-only".into()),("owner".into(),"local-only".into())]);
    assert!(apply(&core,owner,first.revision,vec![folder("Late stale")]).await.is_err());assert_eq!(snapshot(&core).await.revision,new.revision);core.shutdown().await;
}
#[tokio::test]
async fn second_row_storage_failure_and_final_original_check_roll_back_actual_writer() {
    let (_dir,core,owner)=fixture().await;let initial=snapshot(&core).await;
    let (_,before)=apply(&core,owner.clone(),initial.revision,vec![folder("Before")]).await.unwrap();
    core.ingest().with_ingest(|ing|ing.db().conn().execute_batch("CREATE TRIGGER refuse_folder BEFORE INSERT ON folder WHEN NEW.folder_id='reject' BEGIN SELECT RAISE(ABORT,'synthetic refusal'); END;").unwrap()).await.unwrap();
    let mut reject=folder("Reject");reject.id="reject".into();assert!(apply(&core,owner.clone(),before.revision,vec![folder("Changed"),reject]).await.is_err());assert_eq!(snapshot(&core).await.revision,before.revision);
    let revision=before.revision;let checks=Arc::new(AtomicUsize::new(0));let seen=checks.clone();
    let result=core.ingest().with_ingest(move|ing|ing.apply_folders_snapshot_owned(&owner,&CancellationToken::new(),&revision,&[folder("Changed")],|_| {
        if seen.fetch_add(1,Ordering::SeqCst)>0 {return Err(invalid().into());}Ok(())
    })).await.unwrap();assert!(result.is_err());assert_eq!(checks.load(Ordering::SeqCst),2);assert_eq!(snapshot(&core).await.revision,before.revision);core.shutdown().await;
}
#[tokio::test]
async fn equal_birth_recreated_owner_cannot_replace_or_create_definitions() {
    let (_dir,core,original)=fixture().await;let old=snapshot(&core).await;let birth=original.owner().created_at;
    core.accounts().remove("owner").await.unwrap();core.accounts().add(NewAccount::new("folder_fixture").id("owner").no_start()).await.unwrap();
    core.ingest().with_ingest(move|ing|ing.db().conn().execute("UPDATE account SET created_at=?1 WHERE account_id='owner'",[birth]).unwrap()).await.unwrap();
    let replacement=core.accounts().storage_observation_for("owner").await.unwrap();assert_eq!(replacement.owner().created_at,original.owner().created_at);assert_ne!(replacement,original);
    assert!(apply(&core,original,old.revision,vec![folder("Late")]).await.is_err());assert!(snapshot(&core).await.rows.is_empty());
    assert!(apply(&core,replacement,old.revision,vec![folder("Fresh")]).await.is_ok());core.shutdown().await;
}
#[tokio::test]
async fn complete_payload_bounds_and_unknown_nullable_values_are_not_a_valid_prefix() {
    let (_dir,core,owner)=fixture().await;let before=snapshot(&core).await;let mut bad=folder("Suffix");bad.id="suffix".into();bad.chat_ids=Some(vec!["x".into();4097]);
    assert!(apply(&core,owner.clone(),before.revision,vec![folder("Valid prefix"),bad]).await.is_err());assert!(snapshot(&core).await.rows.is_empty());
    let mut future=folder("Literal future");future.kind=FolderKind::Unknown("future-kind".into());future.matching=FolderMatching::Unknown("future-rule".into());
    let (_,stored)=apply(&core,owner,before.revision,vec![future]).await.unwrap();assert_eq!(stored.rows[0].kind.as_str(),"future-kind");assert_eq!(stored.rows[0].matching.as_str(),"future-rule");assert_eq!(stored.rows[0].is_shared,None);core.shutdown().await;
}
#[tokio::test]
async fn impossible_known_telegram_default_and_raw_utf8_bytes_are_rejected_without_coercion() {
    for value in [json!({"id":"0","title":"custom","kind":"custom","matching":"telegram"}),json!({"id":"0","title":"","kind":"chatlist","matching":"telegram","is_shared":null}),json!({"id":"0","title":"wrong","kind":"default","matching":"telegram"}),json!({"id":"0","title":"","kind":"default","matching":"telegram","rules":{}}),json!({"id":"0","title":"","kind":"default","matching":"telegram","chat_ids":["peer"]}),json!({"id":"9","title":"","kind":"default","matching":"telegram"})] {
        let folder:Folder=serde_json::from_value(value).unwrap();assert!(validate_folder_definitions(&[folder]).is_err());
    }
    let generic:Folder=serde_json::from_value(json!({"id":"0","title":"Legacy generic"})).unwrap();assert!(validate_folder_definitions(&[generic]).is_ok());
    let (_dir,core,owner)=fixture().await;let before=snapshot(&core).await;apply(&core,owner,before.revision,vec![folder("Stored")]).await.unwrap();
    core.ingest().with_ingest(|ing| {
        let raw=format!("\"{}\"","猫".repeat(400000));ing.db().conn().execute("UPDATE folder SET rules_json=?1",[raw]).unwrap();
        assert!(matches!(folder_snapshot(ing.db().conn(),"owner"),Err(ch_db::Error::Invalid(_))),"UTF8 byte bound fires before the incompatible JSON value is decoded");
    }).await.unwrap();core.shutdown().await;
}
