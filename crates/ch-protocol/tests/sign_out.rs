//! Syntax and original-frame regression sources only: no lifecycle/cleanup authority.
use ch_protocol::sign_out::*;
use ch_protocol::{API_VERSION, Capabilities, Flag, METHODS, methods};
use serde_json::{Value, json};
#[test]
fn shared_original_contracts_refuse_duplicates_and_preserve_required_null() {
    let cases: Vec<Value> = serde_json::from_str(include_str!(
        "../../../sdk/python/tests/fixtures/sign_out_raw.json"
    ))
    .unwrap();
    for case in cases {
        let raw = case["raw"].as_str().unwrap();
        macro_rules! decode {
            ($f:ident) => {
                $f(raw).map(|v| serde_json::to_value(v).unwrap())
            };
        }
        let result = match case["type"].as_str().unwrap() {
            "SignOutReview" => decode!(decode_review),
            "SignOutAck" => decode!(decode_ack),
            "SignOutReadParams" => decode!(decode_read_params),
            "SignOutSelf" => decode!(decode_self),
            "SignOutProfileParams" => decode!(decode_profile_params),
            "SignOutPreviewResult" => decode!(decode_preview_result),
            "SignOutCapabilityParams" => decode!(decode_capability),
            "SignOutProfileResult" => decode!(decode_profile_result),
            "SignOutCleanup" => decode!(decode_cleanup),
            "SignOutSecretsDeleteParams" => decode!(decode_callback_params),
            _ => panic!("unknown fixture type"),
        };
        assert_eq!(
            result.is_ok(),
            case["valid"].as_bool().unwrap(),
            "{}",
            case["name"]
        );
        if let Ok(value) = result {
            assert_eq!(
                value,
                serde_json::from_str::<Value>(raw).unwrap(),
                "required-null reencoding {} ",
                case["name"]
            );
        }
    }
}
#[test]
fn original_request_response_tuple_and_required_null_are_distinct_from_dtos() {
    let p = json!({"account_id":"synthetic","review":{"proof_id":"a".repeat(64),"read_id":41}});
    let req = json!({"jsonrpc":"2.0","id":42,"method":"account.sign_out","params":p}).to_string();
    assert!(decode_profile_request(&req).is_ok());
    for bad in [
        req.replace("\"params\":", "\"params\":{},\"params\":"),
        req.replace("\"method\":", "\"method\":\"ping\",\"method\":"),
        req.replace("\"id\":42", "\"id\":4.2e1"),
        req.replace("\"read_id\":41", "\"read_id\":41,\"read_\\u0069d\":41"),
    ] {
        assert_ne!(bad, req);
        assert!(decode_profile_request(&bad).is_err());
    }
    let review = SignOutReview {
        proof_id: "a".repeat(64),
        read_id: 41,
    };
    let response=json!({"jsonrpc":"2.0","id":42,"result":{"sign_out":{"version":1,"proof_id":"a".repeat(64),"read_id":41}}}).to_string();
    assert!(decode_matching_profile_response(&response, 42, &review).is_ok());
    assert!(decode_matching_profile_response(&response, 41, &review).is_err());
    assert!(
        decode_matching_profile_response(
            &response.replace("\"read_id\":41", "\"read_id\":42"),
            42,
            &review
        )
        .is_err()
    );
    let off = json!({"version":1,"can_sign_out":false,"self":null,"proof_id":null,"read_id":null});
    let mut value: SignOutPreviewResult = serde_json::from_value(off.clone()).unwrap();
    for _ in 0..3 {
        let raw = serde_json::to_value(value).unwrap();
        assert_eq!(raw, off);
        value = serde_json::from_value(raw).unwrap();
    }
    assert!(
        decode_read_response(
            &json!({"jsonrpc":"2.0","id":41,"result":off}).to_string(),
            41
        )
        .is_ok()
    );
    let on = json!({"version":1,"can_sign_out":true,"self":{"user_id":"1","display_name":"Synthetic"},"proof_id":"a".repeat(64),"read_id":41});
    assert!(
        decode_read_response(
            &json!({"jsonrpc":"2.0","id":42,"result":on}).to_string(),
            42
        )
        .is_err()
    );
    for raw in ["{}", r#"{"sign_out":null}"#] {
        assert!(validate_optional_result(raw).is_ok());
    }
    for raw in [
        r#"{"sign_out":{}}"#,
        r#"{"sign_out":null,"sign_\u006fut":null}"#,
    ] {
        assert!(validate_optional_result(raw).is_err());
    }
    assert_eq!(
        serde_json::to_value(methods::AccountSignOutResult::default()).unwrap(),
        json!({})
    );
    let broad: methods::AccountSignOutParams =
        serde_json::from_value(json!({"account_id":"a","future":null})).unwrap();
    assert!(broad.review.is_none());
}
#[test]
fn original_cleanup_frame_keeps_normal_callback_id_and_embedded_positive_ids() {
    let p = json!({"account_id":"synthetic","key":"proxy_password","sign_out":{"proof_id":"a".repeat(64),"read_id":41,"final_id":42}});
    let req = json!({"jsonrpc":"2.0","id":"p-7","method":"secrets.delete","params":p}).to_string();
    assert!(callback_request_present(&req));
    assert!(decode_callback_request(&req).is_ok());
    for bad in [
        req.replace("\"id\":\"p-7\"", "\"id\":true"),
        req.replace("\"params\":", "\"params\":{},\"params\":"),
        req.replace("\"sign_out\":", "\"sign_out\":null,\"sign_out\":"),
        req.replace("\"final_id\":42", "\"final_id\":\"42\""),
        req.replace("\"key\":\"proxy_password\"", "\"key\":\"foreign\""),
    ] {
        assert_ne!(bad, req);
        assert!(decode_callback_request(&bad).is_err());
    }
    assert!(
        validate_optional_callback_params(
            r#"{"account_id":"a","key":"legacy","future":1,"future":2}"#
        )
        .is_ok()
    );
    assert!(
        validate_optional_callback_params(r#"{"account_id":"a","key":"api_hash","sign_out":null}"#)
            .is_err()
    );
    let legacy: methods::SecretsDeleteParams =
        serde_json::from_value(json!({"account_id":"a","key":"legacy","future":true})).unwrap();
    assert!(legacy.sign_out.is_none());
    assert_eq!(
        serde_json::to_value(legacy).unwrap(),
        json!({"account_id":"a","key":"legacy"})
    );
}
#[test]
fn raw_body_budget_includes_original_whitespace_and_escapes() {
    let req = format!(
        r#"{{"jsonrpc":"2.0","id":41,"method":"account.preview_sign_out","params":{{{}"account_id":"a"}}}}"#,
        " ".repeat(MAX_BYTES)
    );
    assert!(decode_read_request(&req).is_err());
    let callback = format!(
        r#"{{"jsonrpc":"2.0","id":"p-1","method":"secrets.delete","params":{{{}"account_id":"a","key":"api_hash","sign_out":{{"proof_id":"{}","read_id":41,"final_id":42}}}}}}"#,
        " ".repeat(MAX_BYTES),
        "a".repeat(64)
    );
    assert!(decode_callback_request(&callback).is_err());
}
#[test]
fn exact_support_is_additive_candidate_syntax_without_cleanup_grants() {
    assert_eq!(API_VERSION, "1.17.0");
    assert_eq!(METHODS.len(), 133);
    assert_eq!(
        METHODS
            .iter()
            .filter(|m| m.direction == ch_protocol::CallDirection::CoreToPlugin)
            .count(),
        130
    );
    let row = ch_protocol::method("account.preview_sign_out").unwrap();
    assert_eq!(row.capability, Some("sign_out.preview"));
    assert_eq!(row.timeout_seconds, 60);
    assert!(!row.progress);
    let methods = ["account.preview_sign_out", "account.sign_out"];
    let mut caps = Capabilities::new();
    caps.enable("sign_out.preview");
    caps.enable_with("sign_out",&json!({"review_profile":1,"scope":"current_authorization","local_suspend":"disable_cleanup_on_ack","future_auth_token":"discard"}));
    assert!(declarations_supported("1.16.0", "1.16.0", &caps, &methods));
    for api in ["1.15.0", "2.16.0", "01.16.0", "bad"] {
        assert!(!declarations_supported(api, "1.16.0", &caps, &methods));
    }
    assert!(!declarations_supported(
        "1.16.0",
        "1.16.0",
        &caps,
        &methods[..1]
    ));
    caps.0.insert("sign_out".into(), Flag::Bool(true));
    assert!(!declarations_supported("1.16.0", "1.16.0", &caps, &methods));
    caps.enable_with("sign_out.preview", &json!({}));
    assert!(!caps.has("sign_out.preview"));
}
