//! API1.9 pure syntax tests. No DTO in this file attests a settled native task.
use ch_protocol::group_create::*;
use ch_protocol::{API_VERSION, CallDirection, Capabilities, ErrorObject, METHODS, method};
use serde_json::{Value, json};

fn params() -> Value {
    json!({"account_id":"synthetic","title":"Study group","user_id":"42"})
}
fn preview() -> Value {
    json!({"title":"Study group","user_id":"42","user_label":null,"kind":null,"auto_delete_seconds":null,"can_create":false})
}
fn refusal() -> Value {
    json!({"code":-32602,"message":"The group was not created.","data":{"code":"INVALID_PARAMS","group_create":{"version":1,"outcome":"not_created","basis":"not_dispatched","retry_safe":false}}})
}

#[test]
fn exact_required_fields_nullable_roundtrips_and_frozen_create() {
    macro_rules! closed {
        ($ty:ty, $value:expr) => {{
            let raw = $value;
            let decoded: $ty = serde_json::from_value(raw.clone()).unwrap();
            assert_eq!(serde_json::to_value(decoded).unwrap(), raw);
            for field in raw.as_object().unwrap().keys() {
                let mut missing = raw.clone();
                missing.as_object_mut().unwrap().remove(field);
                assert!(
                    serde_json::from_value::<$ty>(missing).is_err(),
                    "missing {field}"
                );
                let duplicate = format!(
                    "{},{}:{}}}",
                    &raw.to_string()[..raw.to_string().len() - 1],
                    serde_json::to_string(field).unwrap(),
                    raw[field]
                );
                assert!(
                    serde_json::from_str::<$ty>(&duplicate).is_err(),
                    "duplicate {field}"
                );
            }
            let mut extra = raw;
            extra["extra"] = Value::Null;
            assert!(serde_json::from_value::<$ty>(extra).is_err());
        }};
    }
    closed!(GroupPreviewCreateParams, params());
    closed!(GroupPreviewCreateResult, preview());
    closed!(GroupCreateDetail, refusal()["data"]["group_create"].clone());
    closed!(GroupCreateRefusalError, refusal());
    closed!(
        GroupCreateRefusalResponse,
        json!({"jsonrpc":"2.0","id":1,"error":refusal()})
    );
    #[derive(serde::Serialize, serde::Deserialize)]
    struct Wrapped {
        items: Vec<GroupPreviewCreateResult>,
    }
    let raw = json!({"items":[preview()]});
    let mut repeated = raw.clone();
    for _ in 0..3 {
        let dto: Wrapped = serde_json::from_value(repeated).unwrap();
        repeated = serde_json::to_value(dto).unwrap();
        assert_eq!(raw, repeated);
    }
    // Broad frozen schema still allows kind/about null, missing kind, channel and empty users.
    for old in [
        json!({"account_id":"a","title":"X","user_ids":[],"kind":null,"about":null,"extra":1}),
        json!({"account_id":"a","title":"X","user_ids":[],"kind":"channel"}),
    ] {
        let _: ch_protocol::methods::GroupCreateParams = serde_json::from_value(old).unwrap();
    }
}

#[test]
fn strict_types_title_utf16_safe_labels_int32_and_true_coherence() {
    for (field, bad) in [
        ("title", json!(" ")),
        ("title", json!("a\n")),
        ("title", json!("a\u{202e}")),
        ("title", json!("😀".repeat(65))),
        ("title", json!("x".repeat(129))),
        ("user_id", json!(42)),
        ("kind", json!("channel")),
        ("kind", json!("group")),
        ("can_create", json!(1)),
        ("can_create", Value::Null),
        ("auto_delete_seconds", json!(true)),
        ("auto_delete_seconds", json!(0.0)),
        ("auto_delete_seconds", json!(-1)),
        ("auto_delete_seconds", json!(2147483648_i64)),
        ("user_label", json!("\u{061c}")),
        ("user_label", json!("x".repeat(32769))),
    ] {
        let mut v = preview();
        v[field] = bad;
        assert!(
            serde_json::from_value::<GroupPreviewCreateResult>(v).is_err(),
            "{field}"
        );
    }
    assert!(
        decode_preview_params(r#"{"account_id":"a","title":"\ud800","user_id":"42"}"#).is_err()
    );
    let mut full = preview();
    full["can_create"] = json!(true);
    assert!(serde_json::from_value::<GroupPreviewCreateResult>(full.clone()).is_err());
    full["user_label"] = json!("Person");
    full["kind"] = json!("basicGroup");
    for ttl in [0, 2147483647] {
        full["auto_delete_seconds"] = json!(ttl);
        assert!(serde_json::from_value::<GroupPreviewCreateResult>(full.clone()).is_ok());
    }
    let p: GroupPreviewCreateParams = serde_json::from_value(params()).unwrap();
    let v: GroupPreviewCreateResult = serde_json::from_value(preview()).unwrap();
    assert!(v.validate_intent(&p).is_ok());
    let mut other = p;
    other.title = "Other".into();
    assert!(v.validate_intent(&other).is_err());
}

#[test]
fn refusal_pairs_nested_duplicates_and_raw_envelopes_never_generic_evidence() {
    for (basis, codes) in [
        (
            "not_dispatched",
            vec![
                ("INVALID_PARAMS", -32602),
                ("NOT_SUPPORTED", -32001),
                ("AUTH_REQUIRED", -32002),
                ("UNAVAILABLE", -32009),
            ],
        ),
        (
            "telegram_rejected",
            vec![("INVALID_PARAMS", -32602), ("FORBIDDEN", -32005)],
        ),
    ] {
        for (code, number) in codes {
            let mut e = refusal();
            e["data"]["group_create"]["basis"] = json!(basis);
            e["data"]["code"] = json!(code);
            e["code"] = json!(number);
            assert!(decode_refusal_error(&e.to_string()).is_ok());
        }
    }
    for path in [
        vec!["code"],
        vec!["data", "code"],
        vec!["data", "group_create", "version"],
        vec!["data", "group_create", "outcome"],
        vec!["data", "group_create", "basis"],
        vec!["data", "group_create", "retry_safe"],
    ] {
        for bad in [
            Value::Null,
            json!(true),
            json!(false),
            json!(0),
            json!(2),
            json!(1.0),
            json!("unknown"),
        ] {
            let mut e = refusal();
            let mut node = &mut e;
            for key in &path[..path.len() - 1] {
                node = &mut node[*key];
            }
            node[path[path.len() - 1]] = bad;
            // retry_safe false is the one valid replacement in this matrix.
            if path.last() == Some(&"retry_safe") && node[path[path.len() - 1]] == json!(false) {
                continue;
            }
            assert!(decode_refusal_error(&e.to_string()).is_err(), "{path:?}");
        }
    }
    for (code, number) in [
        ("FORBIDDEN", -32005),
        ("INVALID_PARAMS", -32005),
        ("INTERNAL", -32603),
        ("NETWORK", -32006),
        ("TIMEOUT", -32007),
        ("FLOOD_WAIT", -32003),
        ("FUTURE", -32602),
    ] {
        let mut e = refusal();
        e["data"]["code"] = json!(code);
        e["code"] = json!(number);
        assert!(decode_refusal_error(&e.to_string()).is_err());
    }
    let good = format!(r#"{{"jsonrpc":"2.0","id":1,"error":{}}}"#, refusal());
    assert!(decode_refusal_response(&good).is_ok());
    for bad in [
        good.replace("\"version\":1", "\"version\":1,\"version\":1"),
        good.replace(
            "\"retry_safe\":false",
            "\"retry_safe\":false,\"retry_safe\":false",
        ),
        good.replace("\"id\":1", "\"id\":1,\"\\u0069d\":1"),
        good.replace("\"jsonrpc\":\"2.0\"", "\"jsonrpc\":\"1.0\""),
        good.replace("\"error\":", "\"method\":\"group.create\",\"error\":"),
        good.replace("\"error\":", "\"result\":{},\"error\":"),
        good.replace("\"data\":{", "\"data\":{\"outcome_unknown\":true,"),
        good.replace("\"message\":", "\"extra\":null,\"message\":"),
    ] {
        assert!(decode_refusal_response(&bad).is_err(), "{bad}");
    }
    // Ordinary errors remain open and must not be used as refusal evidence.
    let generic: ErrorObject=serde_json::from_value(json!({"code":-32602,"message":"x","extra":1,"data":{"code":"INVALID_PARAMS","unknown":true}})).unwrap();
    assert!(generic.data.unwrap().group_create_detail().is_none());
}

#[test]
fn original_whitespace_caps_raw_presence_and_preview_envelope() {
    let raw = preview().to_string();
    let padded = format!("{}{}", " ".repeat(MAX_PREVIEW_BYTES - raw.len()), raw);
    assert!(decode_preview_result(&padded).is_ok());
    assert!(decode_preview_result(&(padded.clone() + " ")).is_err());
    assert!(
        decode_preview_response(&format!(r#"{{"jsonrpc":"2.0","id":1,"result":{padded}}}"#))
            .is_ok()
    );
    assert!(
        decode_preview_response(&format!(r#"{{"jsonrpc":"2.0","id":1,"result": {padded}}}"#))
            .is_err()
    );
    let error = refusal().to_string();
    let padded = format!(
        "{}{}",
        " ".repeat(MAX_REFUSAL_ERROR_BYTES - error.len()),
        error
    );
    assert!(decode_refusal_error(&padded).is_ok());
    assert!(decode_refusal_error(&(padded.clone() + " ")).is_err());
    assert!(
        decode_refusal_response(&format!(r#"{{"jsonrpc":"2.0","id":1,"error": {padded}}}"#))
            .is_err()
    );
    let request = format!(
        r#"{{"jsonrpc":"2.0","id":1,"method":"group.preview_create","params":{}}}"#,
        params()
    );
    assert!(decode_preview_request(&request).is_ok());
    for bad in [
        request.replace("\"user_id\":", "\"user_id\":\"42\",\"user_id\":"),
        request.replace("\"id\":1", "\"id\":true"),
        request.replace("\"method\":", "\"extra\":null,\"method\":"),
        request.replace("group.preview_create", "group.create"),
    ] {
        assert!(decode_preview_request(&bad).is_err());
    }
    let raw = r#"{"kind":null,"about":null,"kind":"group","nested":{"x":1,"x":2}}"#;
    let members: RawMembers<'_> = serde_json::from_str(raw).unwrap();
    assert_eq!(members.0.len(), 4);
    assert_eq!(members.0[0].0, "kind");
    assert_eq!(members.0[2].0, "kind");
    let nested: RawMembers<'_> = serde_json::from_str(members.0[3].1.get()).unwrap();
    assert_eq!(nested.0.len(), 2);
}

#[test]
fn api19_boolean_capability_and_registry_are_additive_declarations_only() {
    assert_eq!(API_VERSION, "1.15.0");
    assert_eq!(METHODS.len(), 132);
    assert_eq!(
        METHODS
            .iter()
            .filter(|m| m.direction == CallDirection::CoreToPlugin)
            .count(),
        129
    );
    let row = method("group.preview_create").unwrap();
    assert_eq!(
        (row.timeout_seconds, row.progress, row.capability),
        (60, false, Some("group.create.preview"))
    );
    let old = method("group.create").unwrap();
    assert_eq!(
        (old.timeout_seconds, old.progress, old.capability),
        (60, false, Some("group.create"))
    );
    let methods = [
        "contacts.list",
        "chats.get",
        "group.create",
        "group.preview_create",
    ];
    let mut caps = Capabilities::new();
    for key in [
        "contacts.list",
        "chat.get",
        "group.create",
        "group.create.preview",
    ] {
        caps.enable(key);
    }
    assert!(declarations_supported("1.9.0", "1.9.0", &caps, &methods));
    for old in ["1.8.0", "1.0.0", "2.9.0", "bad"] {
        assert!(!declarations_supported(old, "1.9.0", &caps, &methods));
        assert!(!declarations_supported("1.9.0", old, &caps, &methods));
    }
    for value in [json!({}), json!(false), json!({"enabled":true})] {
        caps.enable_with("group.create.preview", &value);
        assert!(!caps.has("group.create.preview"));
        assert!(!declarations_supported("1.9.0", "1.9.0", &caps, &methods));
    }
    caps.enable("group.create.preview");
    assert!(!declarations_supported(
        "1.9.0",
        "1.9.0",
        &caps,
        &methods[..3]
    ));
}

#[test]
fn positive_syntax_matcher_requires_locally_fixed_message() {
    let message = "The group was not created.";
    assert!(match_refusal_error(&refusal().to_string(), message).is_some());
    let response = json!({"jsonrpc":"2.0","id":1,"error":refusal()}).to_string();
    assert!(match_refusal_response(&response, message).is_some());
    assert!(match_refusal_response(&response, "translated remote text").is_none());
    assert!(match_refusal_response(&response, "bad\nconstant").is_none());
    assert!(
        match_refusal_response(&response, message)
            .unwrap()
            .matches_message(message)
    );
}

#[test]
fn frame_caps_include_outer_whitespace_and_labels_use_utf8_bytes() {
    let raw = json!({"jsonrpc":"2.0","id":1,"result":preview()}).to_string();
    let padded = format!("{}{}", " ".repeat(MAX_PREVIEW_FRAME_BYTES - raw.len()), raw);
    assert!(decode_preview_response(&padded).is_ok());
    assert!(decode_preview_response(&(padded + " ")).is_err());
    let raw = json!({"jsonrpc":"2.0","id":1,"error":refusal()}).to_string();
    let padded = format!("{}{}", " ".repeat(MAX_REFUSAL_FRAME_BYTES - raw.len()), raw);
    assert!(decode_refusal_response(&padded).is_ok());
    assert!(decode_refusal_response(&(padded + " ")).is_err());
    let mut observed = preview();
    observed["user_label"] = json!("я".repeat(16384));
    assert!(serde_json::from_value::<GroupPreviewCreateResult>(observed.clone()).is_ok());
    observed["user_label"] = json!("я".repeat(16385));
    assert!(serde_json::from_value::<GroupPreviewCreateResult>(observed).is_err());
}

#[test]
fn literal_preview_enable_with_never_advertises_malformed_values_as_true() {
    let methods = [
        "contacts.list",
        "chats.get",
        "group.create",
        "group.preview_create",
    ];
    let mut caps = Capabilities::new();
    for key in ["contacts.list", "chat.get", "group.create"] {
        caps.enable(key);
    }
    for malformed in [
        json!(false),
        Value::Null,
        json!(0),
        json!(1),
        json!(-1),
        json!(1.0),
        json!("true"),
        json!([]),
        json!([true]),
        json!({}),
        json!({"enabled":true}),
    ] {
        caps.enable("group.create.preview");
        caps.enable_with("group.create.preview", &malformed);
        assert!(!caps.has("group.create.preview"), "{malformed}");
        assert!(!declarations_supported("1.9.0", "1.9.0", &caps, &methods));
        assert_eq!(
            serde_json::to_value(&caps).unwrap()["group.create.preview"],
            json!(false)
        );
    }
    caps.enable_with("group.create.preview", &json!(true));
    assert!(caps.has("group.create.preview"));
    assert!(declarations_supported("1.9.0", "1.9.0", &caps, &methods));
    assert_eq!(
        serde_json::to_value(&caps).unwrap()["group.create.preview"],
        json!(true)
    );
    // Existing capability construction retains its open object/default policy.
    for scalar in [
        Value::Null,
        json!(1),
        json!(1.0),
        json!("true"),
        json!([]),
        json!([true]),
    ] {
        caps.enable_with("group.create", &scalar);
        assert!(caps.has("group.create"));
        assert_eq!(
            serde_json::to_value(&caps).unwrap()["group.create"],
            json!(true)
        );
    }
    let params = json!({"kinds":["group","channel"],"future":true});
    caps.enable_with("group.create", &params);
    assert!(caps.has("group.create"));
    assert_eq!(serde_json::to_value(&caps).unwrap()["group.create"], params);
}
