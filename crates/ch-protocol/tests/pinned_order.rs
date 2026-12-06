//! Synthetic syntax/correlation only; no runtime authority or server effects.
use ch_protocol::pinned_order::*;
use ch_protocol::{API_VERSION, Capabilities, Flag, METHODS};
use serde_json::{Value,json};
#[test]
fn shared_original_json_rejects_lossy_scalar_duplicates_and_incomplete_rosters() {
    let cases:Vec<Value>=serde_json::from_str(include_str!("../../../sdk/python/tests/fixtures/pinned_order_raw.json")).unwrap();
    for case in cases {
        let raw=case["raw"].as_str().unwrap();
        let decoded=match case["type"].as_str().unwrap() {
            "PinnedOrderReview"=>decode_review(raw).map(|v|serde_json::to_value(v).unwrap()),
            "PinnedOrderAck"=>decode_ack(raw).map(|v|serde_json::to_value(v).unwrap()),
            "PinnedOrderReadParams"=>decode_read_params(raw).map(|v|serde_json::to_value(v).unwrap()),
            "PinnedOrderProfileParams"=>decode_profile_params(raw).map(|v|serde_json::to_value(v).unwrap()),
            "PinnedItem"=>decode_item(raw).map(|v|serde_json::to_value(v).unwrap()),
            "PinnedOrderPreviewResult"=>decode_preview_result(raw).map(|v|serde_json::to_value(v).unwrap()),
            "PinnedOrderCapabilityParams"=>decode_capability(raw).map(|v|serde_json::to_value(v).unwrap()),
            "PinnedOrderProfileResult"=>decode_profile_result(raw).map(|v|serde_json::to_value(v).unwrap()),
            other=>panic!("unknown fixture {other}")
        };
        assert_eq!(decoded.is_ok(),case["valid"].as_bool().unwrap(),"{}",case["name"]);
        if let Ok(value)=decoded { assert_eq!(value,serde_json::from_str::<Value>(raw).unwrap()); }
    }
}
#[test]
fn original_envelope_ids_tuple_and_required_null_are_not_reconstructed() {
    let review=PinnedOrderReview {proof_id:"a".repeat(64),read_id:41};
    let params=json!({"account_id":"synthetic","folder_id":null,"chat_ids":["8","-7"],"review":review});
    let raw=json!({"jsonrpc":"2.0","id":42,"method":"chats.reorder_pinned","params":params}).to_string();
    assert!(decode_profile_request(&raw).is_ok());
    for bad in [raw.replace("\"params\":","\"params\":{},\"params\":"),raw.replace("\"review\":","\"review\":null,\"review\":"),raw.replace("\"id\":42","\"id\":42,\"\\u0069d\":42"),raw.replace("\"read_id\":41","\"read_id\":4.1e1")] {
        assert_ne!(bad,raw); assert!(profile_request_present(&bad));assert!(decode_profile_request(&bad).is_err());
    }
    let response=json!({"jsonrpc":"2.0","id":42,"result":{"pinned_order":{"version":1,"proof_id":"a".repeat(64),"read_id":41}}}).to_string();
    assert!(decode_matching_profile_response(&response,42,&review).is_ok());
    assert!(decode_matching_profile_response(&response,41,&review).is_err());
    let foreign=PinnedOrderReview {proof_id:"b".repeat(64),read_id:41};
    assert!(decode_matching_profile_response(&response,42,&foreign).is_err());
    assert!(decode_profile_response(&response.replace("\"pinned_order\":","\"pinned_order\":null,\"pinned_order\":")).is_err());
    let unavailable=json!({"version":1,"can_reorder":false,"items":[],"proof_id":null,"read_id":null});
    let result=decode_preview_result(&unavailable.to_string()).unwrap();assert_eq!(serde_json::to_value(result).unwrap(),unavailable);
    let read=json!({"jsonrpc":"2.0","id":41,"method":"chats.preview_pinned_order","params":{"account_id":"synthetic","folder_id":null}}).to_string();
    assert!(decode_read_request(&read).is_ok());assert!(decode_read_request(&format!("{}{}"," ".repeat(MAX_FRAME_BYTES+1),read)).is_err());
    assert!(decode_read_request(&read.replace("\"folder_id\":null", "\"folder_id\":0")).is_err());
}
#[test]
fn declaration_and_registry_are_syntax_facts_only() {
    assert_eq!(API_VERSION,"1.14.0");assert_eq!(METHODS.len(),131);
    let m=METHODS.iter().find(|m|m.name=="chats.preview_pinned_order").unwrap();
    assert_eq!(m.capability,Some("chat.reorder_pinned.preview"));assert_eq!(m.timeout_seconds,60);
    let methods=["chats.preview_pinned_order","chats.reorder_pinned"];
    let mut caps=Capabilities::new();caps.enable("chat.reorder_pinned.preview");
    caps.enable_with("chat.reorder_pinned", &json!({"review_profile":1,"folder":"inbox","force":false}));
    assert!(declarations_supported("1.14.0","1.14.0",&caps,&methods));
    for old in ["1.13.0","2.14.0","bad"] {assert!(!declarations_supported(old,"1.14.0",&caps,&methods));}
    assert!(!declarations_supported("1.14.0","1.14.0",&caps,&methods[..1]));
    caps.0.insert("chat.reorder_pinned".into(),Flag::Bool(true));assert!(!declarations_supported("1.14.0","1.14.0",&caps,&methods));
    caps.enable_with("chat.reorder_pinned.preview",&json!({}));assert!(!caps.has("chat.reorder_pinned.preview"));
}
#[test]
fn broad_setter_keeps_open_arrays_folder_null_omission_and_empty_default() {
    use ch_protocol::methods::{ChatsReorderPinnedParams,ChatsReorderPinnedResult};
    for folder in [None,Some(Value::Null),Some(json!("custom"))] {
        let mut params=json!({"account_id":"a","chat_ids":[],"future":true});
        if let Some(value)=folder {params["folder_id"]=value;}
        let typed:ChatsReorderPinnedParams=serde_json::from_value(params).unwrap();
        assert!(typed.chat_ids.is_empty());
        assert_eq!(serde_json::to_value(ChatsReorderPinnedResult::default()).unwrap(),json!({}));
    }
    for raw in ["{}",r#"{"pinned_order":null}"#] {assert!(validate_optional_result(raw).is_ok());}
    for raw in [r#"{"pinned_order":{}}"#,r#"{"pinned_order":null,"pinned_order":null}"#,r#"{"pinned_order":null,"pinned_\u006frder":null}"#] {assert!(validate_optional_result(raw).is_err());}
}
