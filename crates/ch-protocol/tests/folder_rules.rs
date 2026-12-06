//! Shared raw source cases, syntax only; these tests grant no native authority.
use ch_protocol::{API_VERSION, Capabilities, Flag, METHODS, methods};
use ch_protocol::folder_rules::*;
use serde_json::{Value,json};

#[test]
fn shared_raw_contracts_are_strict_before_any_map_or_default() {
    let cases:Vec<Value>=serde_json::from_str(include_str!("../../../sdk/python/tests/fixtures/folder_rules_raw.json")).unwrap();
    for case in cases {
        let raw=case["raw"].as_str().unwrap();
        macro_rules! decode {($f:ident)=>{$f(raw).map(|v|serde_json::to_value(v).unwrap())};}
        let result=match case["type"].as_str().unwrap() {
            "FolderRulesReview"=>decode!(decode_review),"FolderRulesAck"=>decode!(decode_ack),
            "FolderRulesReadParams"=>decode!(decode_read_params),"ReferenceCounts"=>decode!(decode_reference_counts),
            "EditableRules"=>decode!(decode_editable_rules),"EditableFolder"=>decode!(decode_editable_folder),
            "RuleChanges"=>decode!(decode_rule_changes),"FolderRulesProfileParams"=>decode!(decode_profile_params),
            "FolderRulesPreviewResult"=>decode!(decode_preview_result),"FolderRulesCapabilityParams"=>decode!(decode_capability),
            "FolderRulesProfileResult"=>decode!(decode_profile_result), _=>panic!("unknown case")
        };
        assert_eq!(result.is_ok(),case["valid"].as_bool().unwrap(),"{}",case["name"]);
        if let Ok(value)=result {assert_eq!(value,serde_json::from_str::<Value>(raw).unwrap(),"required null/absent fields survive reencoding");}
    }
}

#[test]
fn original_envelopes_ids_and_required_null_survive_serde() {
    let params=json!({"account_id":"synthetic","folder_id":"2","rules":{"exclude_read":false},"review":{"proof_id":"a".repeat(64),"read_id":41}});
    let request=json!({"jsonrpc":"2.0","id":42,"method":"folders.set_rules","params":params}).to_string();
    assert!(decode_profile_request(&request).is_ok());
    for bad in [request.replace("\"params\":","\"params\":{},\"params\":"),request.replace("\"method\":","\"method\":\"ping\",\"method\":"),request.replace("\"id\":42","\"id\":4.2e1"),request.replace("\"read_id\":41","\"read_id\":41,\"read_\\u0069d\":41")] {
        assert_ne!(bad,request);assert!(decode_profile_request(&bad).is_err());
    }
    let review=FolderRulesReview {proof_id:"a".repeat(64),read_id:41};
    let response=json!({"jsonrpc":"2.0","id":42,"result":{"folder_rules":{"version":1,"proof_id":"a".repeat(64),"read_id":41}}}).to_string();
    assert!(decode_matching_profile_response(&response,42,&review).is_ok());
    assert!(decode_matching_profile_response(&response,41,&review).is_err());
    assert!(decode_matching_profile_response(&response.replace("\"read_id\":41","\"read_id\":42"),42,&review).is_err());
    let off=json!({"version":1,"can_edit":false,"folder":null,"proof_id":null,"read_id":null});
    let mut value:FolderRulesPreviewResult=serde_json::from_value(off.clone()).unwrap();
    for _ in 0..3 {let wire=serde_json::to_value(value).unwrap();assert_eq!(wire,off);value=serde_json::from_value(wire).unwrap();}
    assert!(decode_read_response(&json!({"jsonrpc":"2.0","id":41,"result":off}).to_string(),41).is_ok());
    for raw in ["{}",r#"{"folder_rules":null}"#] {assert!(validate_optional_result(raw).is_ok());}
    for raw in [r#"{"folder_rules":{}}"#,r#"{"folder_rules":null,"folder_\u0072ules":null}"#] {assert!(validate_optional_result(raw).is_err());}
    assert_eq!(serde_json::to_value(methods::FoldersSetRulesResult::default()).unwrap(),json!({}));
    let broad:methods::FoldersSetRulesParams=serde_json::from_value(json!({"account_id":"a","folder_id":"local:old","rules":{"include_kinds":null,"exclude_chat_ids":null,"pinned_chat_ids":null,"future":true},"future":true})).unwrap();
    assert!(broad.review.is_none());
}

#[test]
fn exact_support_and_registry_are_additive_candidate_syntax() {
    assert_eq!(API_VERSION,"1.15.0");assert_eq!(METHODS.len(),132);
    assert_eq!(METHODS.iter().filter(|m|m.direction==ch_protocol::CallDirection::CoreToPlugin).count(),129);
    let row=ch_protocol::method("folders.preview_rules").unwrap();assert_eq!(row.capability,Some("folders.rules.preview"));assert_eq!(row.timeout_seconds,60);
    let methods=["folders.preview_rules","folders.set_rules"];
    let mut caps=Capabilities::new();for key in ["folders","folders.matching","folders.rules.preview"] {caps.enable(key);}
    caps.enable_with("folders.rules",&json!({"review_profile":1,"fields":FIELDS}));
    assert!(declarations_supported("1.15.0","1.15.0",&caps,&methods));
    for old in ["1.14.0","2.15.0","01.15.0","bad"] {assert!(!declarations_supported(old,"1.15.0",&caps,&methods));}
    assert!(!declarations_supported("1.15.0","1.15.0",&caps,&methods[..1]));
    for key in ["folders","folders.matching","folders.rules.preview"] {let mut missing=caps.clone();missing.0.remove(key);assert!(!declarations_supported("1.15.0","1.15.0",&missing,&methods));}
    caps.0.insert("folders.rules".into(),Flag::Bool(true));assert!(!declarations_supported("1.15.0","1.15.0",&caps,&methods));
    caps.enable_with("folders.rules.preview",&json!({}));assert!(!caps.has("folders.rules.preview"));
}
