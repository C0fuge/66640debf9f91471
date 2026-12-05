//! Exact semantic-null/default behavior; these checks never strip null values.
use ch_protocol::{API_VERSION,Capabilities,dto::{Folder,FolderKind,FolderMatching},events::FoldersSyncedEvent,methods::{FoldersCreateResult,FoldersListResult},versions_compatible};
use serde_json::{Value,json};
#[test]
fn omitted_folder_fields_keep_legacy_defaults_and_explicit_null_is_distinct() {
    let old=json!({"id":"f","title":"Literal <folder>"});
    let folder:Folder=serde_json::from_value(old.clone()).unwrap();assert_eq!(folder.kind,FolderKind::Custom);assert_eq!(folder.matching,FolderMatching::Generic);assert_eq!(folder.is_shared,Some(false));assert_eq!(Folder::default().is_shared,Some(false));
    assert_eq!(serde_json::to_value(folder).unwrap(),json!({"id":"f","title":"Literal <folder>","is_shared":false}));
    for shared in [Value::Null,json!(false),json!(true)] {
        let mut wire=old.clone();wire["is_shared"]=shared.clone();let folder:Folder=serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(folder.is_shared,shared.as_bool());assert_eq!(serde_json::to_value(&folder).unwrap(),wire);
        let again:Folder=serde_json::from_value(serde_json::to_value(&folder).unwrap()).unwrap();assert_eq!(again,folder);
    }
    for bad in [json!(0),json!(1),json!("false"),json!([]),json!({})] {let mut wire=old.clone();wire["is_shared"]=bad;assert!(serde_json::from_value::<Folder>(wire).is_err());}
    for missing in [json!({}),json!({"id":"f"}),json!({"title":"title"})] {assert!(serde_json::from_value::<Folder>(missing).is_err());}
}
#[test]
fn native_kinds_matching_and_future_enums_are_never_coerced_into_legacy_defaults() {
    for (kind,matching) in [("default","telegram"),("chatlist","telegram"),("future-kind","future-matching")] {
        let wire=json!({"id":"f","title":"","kind":kind,"matching":matching,"is_shared":null});let folder:Folder=serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(folder.kind.as_str(),kind);assert_eq!(folder.matching.as_str(),matching);assert_eq!(serde_json::to_value(&folder).unwrap(),wire);
    }
    let empty:Folder=serde_json::from_value(json!({"id":"f","title":"","rules":{}})).unwrap();assert_eq!(empty.kind,FolderKind::Custom);assert!(empty.rules.unwrap().include_kinds.is_none());
}
#[test]
fn real_existing_result_and_event_wrappers_keep_unknown_share_state() {
    let folder=json!({"id":"f","title":"Literal","kind":"chatlist","matching":"telegram","is_shared":null});
    let list=json!({"folders":[folder.clone()]});let typed:FoldersListResult=serde_json::from_value(list.clone()).unwrap();assert_eq!(serde_json::to_value(typed).unwrap(),list);
    let created=json!({"folder":folder.clone()});let typed:FoldersCreateResult=serde_json::from_value(created.clone()).unwrap();assert_eq!(serde_json::to_value(typed).unwrap(),created);
    let event=json!({"account_id":"owner","folders":[folder]});let typed:FoldersSyncedEvent=serde_json::from_value(event.clone()).unwrap();assert_eq!(serde_json::to_value(typed).unwrap(),event);
}
#[test]
fn additive_minor_keeps_major_compatibility_and_a_separate_matching_promise() {
    assert_eq!(API_VERSION,"1.12.0");for old in ["1.0.0","1.1.0","1.2.0","1.3.0"] {assert!(versions_compatible(API_VERSION,old));assert!(versions_compatible(old,API_VERSION));}assert!(!versions_compatible(API_VERSION,"2.0.0"));
    let mut caps=Capabilities::new();caps.enable("folders");assert!(!caps.has("folders.matching"));caps.enable("folders.matching");assert!(caps.has("folders.matching"));assert!(caps.unknown_keys().next().is_none());
}
