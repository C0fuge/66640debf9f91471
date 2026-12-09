//! Synthetic strict API1.12 syntax only; original authority remains runtime-owned.
use ch_protocol::profile_update::*;
use ch_protocol::{API_VERSION, Capabilities, ErrorCode, ErrorData, Flag, METHODS};
use serde_json::{Value, json};
fn review() -> Value {
    json!({"proof_id":"a".repeat(64),"read_id":41})
}
fn fields() -> Value {
    json!({"first_name":"First","last_name":"","bio":""})
}
fn off() -> Value {
    json!({"version":1,"can_edit":false,"proof_id":null,"read_id":null,"fields":null})
}
fn metadata() -> Value {
    json!({"version":1,"can_edit":true,"proof_id":"a".repeat(64),"read_id":41,"fields":fields()})
}
fn profile() -> Value {
    json!({"user_id":"7","display_name":"First","first_name":"First","last_name":null,"bio":null})
}
fn result() -> Value {
    json!({"profile":profile(),"profile_update":{"version":1,"proof_id":"a".repeat(64),"read_id":41}})
}
#[test]
fn shared_original_json_table_rejects_null_duplicates_coercion_and_bad_matrices() {
    let cases: Vec<Value> = serde_json::from_str(include_str!(
        "../../../sdk/python/tests/fixtures/profile_update_raw.json"
    ))
    .unwrap();
    for c in cases {
        let raw = c["raw"].as_str().unwrap();
        let valid = match c["type"].as_str().unwrap() {
            "ProfileUpdateFields" => decode_fields(raw).is_ok(),
            "ProfileUpdateReview" => decode_review(raw).is_ok(),
            "ProfileUpdateAck" => decode_ack(raw).is_ok(),
            "ProfileUpdateReadParams" => decode_read_params(raw).is_ok(),
            "ProfileUpdateProfileParams" => decode_profile_params(raw).is_ok(),
            "ProfileUpdateMetadata" => decode_metadata(raw).is_ok(),
            "ProfileUpdateProfileResult" => decode_profile_result(raw).is_ok(),
            "ProfileUpdateCapabilityParams" => decode_capability(raw).is_ok(),
            "ProfileUpdateDetail" => decode_detail(raw).is_ok(),
            _ => panic!("unknown case"),
        };
        assert_eq!(valid, c["valid"].as_bool().unwrap(), "{}", c["name"]);
    }
}
#[test]
fn original_request_and_response_envelopes_keep_strict_raw_ids_and_tuple() {
    let p = json!({"account_id":"synthetic","review":review(),"bio":""});
    let req = json!({"jsonrpc":"2.0","id":42,"method":"profile.update","params":p}).to_string();
    assert!(decode_profile_request(&req).is_ok());
    assert!(profile_request_present(&req));
    for bad in [
        req.replace("\"id\":42", "\"id\":42,\"\\u0069d\":42"),
        req.replace("\"review\":", "\"review\":null,\"review\":"),
        req.replace("\"params\":", "\"params\":{},\"params\":"),
        format!("{},\"params\":{{}}}}", &req[..req.len() - 1]),
        req.replace("\"read_id\":41", "\"read_id\":4.1e1"),
    ] {
        assert!(profile_request_present(&bad));
        assert!(decode_profile_request(&bad).is_err());
    }
    let response = json!({"jsonrpc":"2.0","id":42,"result":result()}).to_string();
    let r = decode_review(&review().to_string()).unwrap();
    assert!(decode_matching_profile_response(&response, 42, &r, "7").is_ok());
    for (rid, user) in [(41, "7"), (42, "8"), (42, "07")] {
        assert!(decode_matching_profile_response(&response, rid, &r, user).is_err());
    }
    assert!(
        decode_profile_response(&response.replace("\"profile\":", "\"profile\":null,\"profile\":"))
            .is_err()
    );
    assert!(
        decode_profile_response(&response.replace(
            "\"user_id\":\"7\"",
            "\"user_id\":\"7\",\"\\u0075ser_id\":\"7\""
        ))
        .is_err()
    );
    assert!(decode_profile_result(&json!({"profile":profile()}).to_string()).is_err());
    let legacy: ch_protocol::methods::ProfileUpdateParams = serde_json::from_value(
        json!({"account_id":"a","bio":null,"username":null,"remove_photo":false,"future":true}),
    )
    .unwrap();
    assert!(legacy.bio.is_none());
    assert_eq!(legacy.remove_photo, Some(false));
}
#[test]
fn required_edit_nulls_are_separate_from_frozen_profile_projection() {
    let t = decode_metadata(&off().to_string()).unwrap();
    assert_eq!(serde_json::to_value(t).unwrap(), off());
    for meta in [off(), metadata()] {
        let mut p = profile();
        p["ext"] = json!({"telegram":{"profile_update":meta}});
        let raw = json!({"jsonrpc":"2.0","id":41,"result":{"profile":p}}).to_string();
        assert!(decode_read_response_metadata(&raw, 41).unwrap().is_some());
        assert!(decode_read_response_metadata(&raw, 42).is_err());
        assert!(
            decode_read_response_metadata(
                &raw.replace(
                    "\"profile_update\":",
                    "\"profile_update\":null,\"profile_update\":"
                ),
                41
            )
            .is_err()
        );
    }
    let ordinary: ch_protocol::dto::Profile = serde_json::from_value(profile()).unwrap();
    let encoded = serde_json::to_value(ordinary).unwrap();
    assert!(encoded.get("last_name").is_none());
    assert!(encoded.get("bio").is_none());
    let mut p = profile();
    p["first_name"] = json!("other");
    p["ext"] = json!({"telegram":{"profile_update":metadata()}});
    assert!(decode_read_result_metadata(&json!({"profile":p}).to_string()).is_err());
    assert!(
        decode_read_result_metadata(&json!({"profile":profile()}).to_string())
            .unwrap()
            .is_none()
    );
    let params =
        json!({"jsonrpc":"2.0","id":41,"method":"profile.get","params":{"account_id":"synthetic"}});
    assert!(decode_read_request(&params.to_string()).is_ok());
}

#[test]
fn max_profile_metadata_is_private_read_authority_and_cannot_mix_with_telegram() {
    let mut p = profile();
    p["ext"] = json!({"max":{"profile_update":metadata()}});
    let read = json!({"profile":&p});
    assert!(decode_read_result_metadata(&read.to_string()).unwrap().unwrap().can_edit);
    assert!(decode_read_result_metadata(&read.to_string().replace("\"max\":", "\"max\":{},\"max\":")).is_err());
    let mut final_result = result();
    final_result["profile"] = p.clone();
    assert!(decode_profile_result(&final_result.to_string()).is_err());
    p["ext"]["telegram"] = json!({"profile_update":metadata()});
    assert!(decode_read_result_metadata(&json!({"profile":p}).to_string()).is_err());
}
#[test]
fn capability_and_error_detail_never_supply_actual_owner_or_refusal() {
    assert_eq!(API_VERSION, "1.18.0");
    assert_eq!(METHODS.len(), 134);
    let methods = ["profile.get", "profile.update"];
    let mut caps = Capabilities::new();
    caps.enable("profile");
    caps.enable_with(
        "profile.edit",
        &json!({"review_profile":1,"fields":["first_name","last_name","bio"]}),
    );
    assert!(declarations_supported("1.12.0", "1.12.0", &caps, &methods));
    for old in ["1.11.0", "2.12.0", "bad"] {
        assert!(!declarations_supported(old, "1.12.0", &caps, &methods));
    }
    caps.0.insert("profile.edit".into(), Flag::Bool(true));
    assert!(!declarations_supported("1.12.0", "1.12.0", &caps, &methods));
    let detail = json!({"version":1,"proof_id":"a".repeat(64),"read_id":41,"phase":"server_refused","retry_safe":false});
    let mut data = ErrorData::new(ErrorCode::InvalidParams);
    data.extra.insert("profile_update".into(), detail.clone());
    assert!(data.profile_update_detail().is_some());
    let response=json!({"jsonrpc":"2.0","id":42,"error":{"code":-32602,"message":"Profile update was refused.","data":{"code":"INVALID_PARAMS","profile_update":detail}}}).to_string();
    let r = decode_review(&review().to_string()).unwrap();
    assert!(decode_matching_refusal_response(&response, 42, &r).is_ok());
    for bad in [
        response.replace("-32602", "-32005"),
        response.replace("\"read_id\":41", "\"read_id\":42"),
        response.replace("\"retry_safe\":false", "\"retry_safe\":true"),
        response.replace("\"data\":", "\"data\":null,\"data\":"),
    ] {
        assert!(decode_matching_refusal_response(&bad, 42, &r).is_err());
    }
    data.extra.insert("profile_update".into(), Value::Null);
    assert!(data.profile_update_detail().is_none());
}
