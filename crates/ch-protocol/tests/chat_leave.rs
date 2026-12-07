//! Strict syntax only; original authority remains runtime-owned.
use ch_protocol::chat_leave::*;
use ch_protocol::{API_VERSION, Capabilities, Flag, METHODS};
use serde_json::{Value,json};
fn review()->Value {json!({"proof_id":"a".repeat(64),"read_id":41})}
fn params()->Value {json!({"account_id":"synthetic","chat_id":"-7","delete":false,"review":review()})}
fn meta(on:bool)->Value {
    if on {json!({"version":1,"can_leave":true,"kind":"basicGroup","peer_label":"Group <literal> & 😀","proof_id":"a".repeat(64),"read_id":41})}
    else {json!({"version":1,"can_leave":false,"kind":null,"peer_label":null,"proof_id":null,"read_id":null})}
}
fn conversation(metadata:Value)->Value {json!({"id":"-7","kind":"group","title":"Group <literal> & 😀","about":null,"ext":{"telegram":{"chat_leave":metadata}}})}
#[test]
fn shared_original_table_rejects_missing_null_duplicates_and_coercion() {
    let cases:Vec<Value>=serde_json::from_str(include_str!("../../../sdk/python/tests/fixtures/chat_leave_raw.json")).unwrap();
    for c in cases {
        let raw=c["raw"].as_str().unwrap();
        let valid=match c["type"].as_str().unwrap() {
            "ChatLeaveReview"=>decode_review(raw).is_ok(),"ChatLeaveAck"=>decode_ack(raw).is_ok(),
            "ChatLeaveReadParams"=>decode_read_params(raw).is_ok(),"ChatLeaveProfileParams"=>decode_profile_params(raw).is_ok(),
            "ChatLeaveMetadata"=>decode_metadata(raw).is_ok(),"ChatLeaveProfileResult"=>decode_profile_result(raw).is_ok(),
            "ChatLeaveCapabilityParams"=>decode_capability(raw).is_ok(),_=>panic!("unknown case")};
        assert_eq!(valid,c["valid"].as_bool().unwrap(),"{}",c["name"]);
    }
}
#[test]
fn original_request_reply_and_metadata_keep_exact_tuple_and_raw_members() {
    let request=json!({"jsonrpc":"2.0","id":42,"method":"chats.leave","params":params()}).to_string();
    assert!(decode_profile_request(&request).is_ok());
    for bad in [request.replace("\"params\":","\"params\":{},\"params\":"),request.replace("\"review\":","\"review\":null,\"review\":"),request.replace("\"id\":42","\"id\":42,\"\\u0069d\":42"),request.replace("\"read_id\":41","\"read_id\":4.1e1")] {
        assert_ne!(bad,request);assert!(profile_request_present(&bad));assert!(decode_profile_request(&bad).is_err());
    }
    let response=json!({"jsonrpc":"2.0","id":42,"result":{"chat_leave":{"version":1,"proof_id":"a".repeat(64),"read_id":41}}}).to_string();
    let r=decode_review(&review().to_string()).unwrap();assert!(decode_matching_profile_response(&response,42,&r).is_ok());
    assert!(decode_matching_profile_response(&response,41,&r).is_err());
    assert!(decode_matching_profile_response(&response.replace("\"read_id\":41","\"read_id\":42"),42,&r).is_err());
    for on in [true,false] {
        let raw=json!({"jsonrpc":"2.0","id":41,"result":{"conversation":conversation(meta(on))}}).to_string();
        assert_eq!(decode_read_response_metadata(&raw,41).unwrap().unwrap().can_leave,on);
        assert!(decode_read_response_metadata(&raw,42).is_err());
        assert!(decode_read_response_metadata(&raw.replace("\"chat_leave\":","\"chat_leave\":null,\"chat_leave\":"),41).is_err());
    }
    for (kind,ordinary) in [("basicGroup","group"),("supergroup","group"),("broadcast","channel")] {
        let mut c=conversation(meta(true));c["kind"]=json!(ordinary);c["ext"]["telegram"]["chat_leave"]["kind"]=json!(kind);
        assert_eq!(decode_read_result_metadata(&json!({"conversation":c}).to_string()).unwrap().unwrap().kind.as_deref(),Some(kind));
    }
    let mut c=conversation(meta(true));c["title"]=json!("other");assert!(decode_read_result_metadata(&json!({"conversation":c}).to_string()).is_err());
    let mut c=conversation(meta(true));c["kind"]=json!("channel");assert!(decode_read_result_metadata(&json!({"conversation":c}).to_string()).is_err());
    assert!(decode_read_result_metadata("{\"conversation\":{\"id\":\"-7\",\"kind\":\"group\"}}").unwrap().is_none());
    assert!(decode_read_request(&json!({"jsonrpc":"2.0","id":41,"method":"chats.get","params":{"account_id":"synthetic","chat_id":"-7"}}).to_string()).is_ok());
}
#[test]
fn frozen_delete_and_empty_policy_stays_separate_from_reviewed_contract() {
    for delete in [None,Some(Value::Null),Some(json!(false)),Some(json!(true))] {
        let mut p=json!({"account_id":"a","chat_id":"-7","future":"retained by older peers"});
        if let Some(v)=delete.clone() {p["delete"]=v;}
        let value:ch_protocol::methods::ChatsLeaveParams=serde_json::from_value(p).unwrap();
        let encoded=serde_json::to_value(value).unwrap();
        if let Some(v @ Value::Bool(_))=delete {assert_eq!(encoded["delete"],v);} else {assert!(encoded.get("delete").is_none());}
        assert!(encoded.get("review").is_none());
    }
    let legacy:ch_protocol::methods::ChatsLeaveResult=serde_json::from_value(json!({"future":1})).unwrap();
    assert_eq!(serde_json::to_value(legacy).unwrap(),json!({}));
    let off=decode_metadata(&meta(false).to_string()).unwrap();assert_eq!(serde_json::to_value(off).unwrap(),meta(false));
}
#[test]
fn exact_capability_original_version_and_inventory_are_additive_only() {
    assert_eq!(API_VERSION,"1.17.0");assert_eq!(METHODS.len(),133);
    let mut caps=Capabilities::new();caps.enable("chat.get");caps.enable_with("chat.leave",&json!({"review_profile":1,"delete":false,"kinds":KINDS}));
    let methods=["chats.get","chats.leave"];
    assert!(declarations_supported("1.13.0","1.13.0",&caps,&methods));
    for old in ["1.12.0","2.13.0","bad"] {assert!(!declarations_supported(old,"1.13.0",&caps,&methods));}
    assert!(!declarations_supported("1.13.0","1.13.0",&caps,&["chats.get"]));
    caps.0.insert("chat.leave".into(),Flag::Bool(true));assert!(!declarations_supported("1.13.0","1.13.0",&caps,&methods));
}
#[test]
fn max_profile_requires_its_version_namespace_and_supported_kind() {
    let mut caps=Capabilities::new();
    caps.enable("chat.get");
    caps.enable_with("chat.leave",&json!({"review_profile":2,"delete":false,"kinds":MAX_KINDS}));
    let methods=["chats.get","chats.leave"];
    assert!(declarations_supported_for("1.17.0","1.17.0",&caps,&methods,"max"));
    assert!(!declarations_supported_for("1.17.0","1.16.0",&caps,&methods,"max"));
    assert!(!declarations_supported_for("1.17.0","1.17.0",&caps,&methods,"telegram"));
    let mut c=conversation(meta(true));
    c["ext"]=json!({"max":{"chat_leave":meta(true)}});
    let response=|c| json!({"jsonrpc":"2.0","id":41,"result":{"conversation":c}}).to_string();
    assert!(decode_read_response_metadata_for(&response(c.clone()),41,"max").unwrap().unwrap().can_leave);
    assert!(decode_read_response_metadata_for(&response(c.clone()),41,"telegram").is_err());
    c["ext"]["max"]["chat_leave"]["kind"]=json!("supergroup");
    assert!(decode_read_response_metadata_for(&response(c),41,"max").is_err());
}
