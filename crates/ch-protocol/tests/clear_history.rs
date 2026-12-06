//! Synthetic syntax fixtures only; no runtime proof or remote authority.
use ch_protocol::clear_history::*;
use ch_protocol::{API_VERSION, Capabilities, Flag, METHODS};
use serde_json::{Value, json};
fn review() -> Value {
    json!({"proof_id":"a".repeat(64),"read_id":41,"boundary_id":"2147483647"})
}
fn params() -> Value {
    json!({"account_id":"synthetic","chat_id":"42","revoke":false,"topic_id":null,"review":review()})
}
fn metadata() -> Value {
    json!({"version":1,"can_clear":true,"kind":"dm","boundary_id":"2147483647","peer_label":"Synthetic peer","proof_id":"a".repeat(64),"read_id":41})
}
fn unavailable() -> Value {
    json!({"version":1,"can_clear":false,"kind":null,"boundary_id":null,"peer_label":null,"proof_id":null,"read_id":null})
}
fn result() -> Value {
    let mut ack = review();
    ack["version"] = json!(1);
    json!({"clear_history":ack})
}
#[test]
fn exact_keys_null_matrix_and_typed_serialization() {
    for value in [metadata(), unavailable()] {
        let typed: ClearHistoryMetadata = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(serde_json::to_value(&typed).unwrap(), value);
        for key in value.as_object().unwrap().keys() {
            let mut bad = value.clone();
            bad.as_object_mut().unwrap().remove(key);
            assert!(decode_metadata(&bad.to_string()).is_err());
        }
        let mut bad = value.clone();
        bad["extra"] = Value::Null;
        assert!(decode_metadata(&bad.to_string()).is_err());
    }
    let typed = decode_profile_params(&params().to_string()).unwrap();
    assert_eq!(serde_json::to_value(typed).unwrap(), params());
    for key in ["kind", "boundary_id", "peer_label", "proof_id", "read_id"] {
        let mut bad = metadata();
        bad[key] = Value::Null;
        assert!(decode_metadata(&bad.to_string()).is_err());
        let mut bad = unavailable();
        bad[key] = metadata()[key].clone();
        assert!(decode_metadata(&bad.to_string()).is_err());
    }
    for key in ["account_id", "chat_id", "revoke", "topic_id", "review"] {
        let mut bad = params();
        bad.as_object_mut().unwrap().remove(key);
        assert!(decode_profile_params(&bad.to_string()).is_err());
    }
}
#[test]
fn integer_and_canonical_scalar_negative_table() {
    for bad in ["0", "01", "+1", "-1", "2147483648", " 1", "1.0", "١"] {
        let mut value = params();
        value["review"]["boundary_id"] = json!(bad);
        assert!(decode_profile_params(&value.to_string()).is_err());
    }
    for bad in [
        json!(true),
        json!(1.0),
        json!("41"),
        json!(0),
        json!(-1),
        json!(9223372036854775808_u64),
        Value::Null,
    ] {
        let mut value = params();
        value["review"]["read_id"] = bad;
        assert!(decode_profile_params(&value.to_string()).is_err());
    }
    for bad in ["A".repeat(64), "a".repeat(63), "g".repeat(64)] {
        let mut value = params();
        value["review"]["proof_id"] = json!(bad);
        assert!(decode_profile_params(&value.to_string()).is_err());
    }
    for bad in ["local:1", "01", "+42", "-0", "0", "9223372036854775808"] {
        let mut value = params();
        value["chat_id"] = json!(bad);
        assert!(decode_profile_params(&value.to_string()).is_err());
    }
    for key in ["version", "read_id"] {
        let raw = result().to_string().replace(
            &format!("\"{key}\":{}", if key == "version" { 1 } else { 41 }),
            &format!("\"{key}\":1e0"),
        );
        assert!(decode_profile_result(&raw).is_err());
    }
}
#[test]
fn original_raw_envelopes_duplicates_aliases_and_tuple_matching() {
    let req = json!({"jsonrpc":"2.0","id":42,"method":"chats.clear_history","params":params()})
        .to_string();
    assert!(decode_profile_request(&req).is_ok());
    for bad in [
        req.replace("\"id\":42", "\"id\":42,\"\\u0069d\":42"),
        req.replace("\"params\":", "\"params\":{},\"params\":"),
        req.replace("\"review\":", "\"review\":null,\"review\":"),
        req.replace("\"proof_id\":", "\"proof_id\":null,\"proof_id\":"),
        req.replace("\"read_id\":41", "\"read_id\":4.1e1"),
        req.replace("\"revoke\":false", "\"revoke\":null"),
        req.replace("\"topic_id\":null", "\"topic_id\":\"1\""),
    ] {
        assert!(profile_request_present(&bad));
        assert!(decode_profile_request(&bad).is_err(), "{bad}");
    }
    let hidden = format!("{},\"params\":{{}}}}", &req[..req.len() - 1]);
    assert!(profile_request_present(&hidden));
    assert!(decode_profile_request(&hidden).is_err());
    let response = json!({"jsonrpc":"2.0","id":42,"result":result()}).to_string();
    let original: ClearHistoryReview = serde_json::from_value(review()).unwrap();
    assert!(decode_matching_profile_response(&response, 42, &original).is_ok());
    assert!(decode_matching_profile_response(&response, 41, &original).is_err());
    let mut wrong = original.clone();
    wrong.read_id = 42;
    assert!(decode_matching_profile_response(&response, 42, &wrong).is_err());
    assert!(decode_profile_result("{}").is_err());
    assert!(serde_json::from_str::<ch_protocol::Empty>("{\"future\":null}").is_ok());
}
#[test]
fn read_metadata_before_ext_projection_and_original_read_syntax() {
    let req=json!({"jsonrpc":"2.0","id":41,"method":"chats.get","params":{"account_id":"synthetic","chat_id":"42","topic_id":null}}).to_string();
    assert!(decode_read_request(&req).is_ok());
    for bad in [
        req.replace(",\"topic_id\":null", ""),
        req.replace("\"topic_id\":null", "\"topic_id\":null,\"extra\":true"),
        req.replace("\"chat_id\":", "\"chat_id\":\"43\",\"chat_id\":"),
    ] {
        assert!(decode_read_request(&bad).is_err());
    }
    let response=json!({"jsonrpc":"2.0","id":41,"result":{"conversation":{"id":"42","ext":{"telegram":{"clear_history":metadata(),"other":null},"vendor":{"unknown":true}}}}}).to_string();
    assert!(
        decode_read_response_metadata(&response, 41)
            .unwrap()
            .unwrap()
            .can_clear
    );
    assert!(decode_read_response_metadata(&response, 42).is_err());
    assert!(
        decode_read_response_metadata(&response.replace("\"read_id\":41", "\"read_id\":42"), 41)
            .is_err()
    );
    assert!(
        decode_read_result_metadata("{\"conversation\":{\"ext\":null}}")
            .unwrap()
            .is_none()
    );
    assert!(
        decode_read_response_metadata(
            &response.replace(
                "\"clear_history\":",
                "\"clear_history\":null,\"clear_history\":"
            ),
            41
        )
        .is_err()
    );
}
#[test]
fn additive_version_capabilities_and_registry_unchanged() {
    assert_eq!(API_VERSION, "1.16.0");
    assert_eq!(METHODS.len(), 133);
    let methods = ["chats.get", "chats.clear_history"];
    let mut caps = Capabilities::new();
    caps.enable("chat.get");
    caps.enable_with("chat.clear", &json!({"revoke":false,"review_profile":1}));
    assert!(declarations_supported("1.11.0", "1.12.0", &caps, &methods));
    for bad in ["1.10.0", "2.11.0", "bad"] {
        assert!(!declarations_supported(bad, "1.11.0", &caps, &methods));
    }
    for bad in [
        json!({"revoke":false}),
        json!({"revoke":false,"review_profile":true}),
        json!({"revoke":false,"review_profile":1.0}),
        json!({"revoke":false,"review_profile":1,"extra":null}),
    ] {
        caps.0.insert(
            "chat.clear".into(),
            Flag::Params(bad.as_object().unwrap().clone()),
        );
        assert!(!declarations_supported("1.11.0", "1.11.0", &caps, &methods));
    }
    let old: ch_protocol::capabilities::ChatClearParams =
        serde_json::from_value(json!({"revoke":false})).unwrap();
    assert_eq!(serde_json::to_value(old).unwrap(), json!({"revoke":false}));
    let old: ch_protocol::methods::ChatsClearHistoryParams = serde_json::from_value(
        json!({"account_id":"a","chat_id":"local:old","revoke":null,"topic_id":null,"old":true}),
    )
    .unwrap();
    assert!(old.review.is_none());
}
#[test]
fn shared_frozen_raw_negative_table() {
    let rows: Vec<Value> = serde_json::from_str(include_str!(
        "../../../sdk/python/tests/fixtures/clear_history_raw.json"
    ))
    .unwrap();
    for row in rows {
        let raw = row["raw"].as_str().unwrap();
        assert!(profile_request_present(raw));
        assert_eq!(
            decode_profile_request(raw).is_ok(),
            row["valid"].as_bool().unwrap(),
            "{}",
            row["name"]
        );
    }
}
