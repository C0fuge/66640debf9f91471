//! API1.7 pure join-request preview; no native handler or answer activation.
use ch_protocol::methods::{
    JoinRequestsAnswerParams, JoinRequestsAnswerResult, JoinRequestsListParams,
    JoinRequestsPreviewAnswerParams, JoinRequestsPreviewAnswerResult,
};
use ch_protocol::{API_VERSION, CallDirection, Capabilities, METHODS, method, versions_compatible};
use serde_json::{Value, json};

fn unavailable() -> Value {
    json!({"chat_id":"group","user_id":"42","title":null,"user_label":null,
        "kind":null,"state":"unavailable","requested_at":null,"about":null,
        "can_approve":false,"can_decline":false})
}

#[test]
fn exact_preview_requires_all_ten_fields_and_preserves_five_nulls() {
    for value in [
        unavailable(),
        json!({"chat_id":"group","user_id":"42","title":"Group","user_label":"Person",
            "kind":"supergroup","state":"pending","requested_at":"2026-12-02T10:20:30.000Z",
            "about":"Literal request bio","can_approve":true,"can_decline":true}),
        json!({"chat_id":"group","user_id":"42","title":"Group","user_label":null,
            "kind":"supergroup","state":"already_member","requested_at":null,"about":"",
            "can_approve":false,"can_decline":false}),
    ] {
        let typed: JoinRequestsPreviewAnswerResult = serde_json::from_value(value.clone()).unwrap();
        let mut encoded = serde_json::to_value(&typed).unwrap();
        for _ in 0..3 {
            assert_eq!(encoded, value);
            let decoded: JoinRequestsPreviewAnswerResult = serde_json::from_value(encoded).unwrap();
            assert_eq!(decoded, typed);
            encoded = serde_json::to_value(decoded).unwrap();
        }
        for field in value.as_object().unwrap().keys() {
            let mut missing = value.clone();
            missing.as_object_mut().unwrap().remove(field);
            assert!(serde_json::from_value::<JoinRequestsPreviewAnswerResult>(missing).is_err(), "{field}");
        }
    }
}

#[test]
fn preview_rejects_extras_wrong_scalars_unknown_literals_and_non_timestamps() {
    for name in ["extra", "link", "hash", "proof", "dry_run"] {
        for extra in [Value::Null, json!(false), json!([]), json!({})] {
            let mut value = unavailable();
            value[name] = extra.clone();
            assert!(serde_json::from_value::<JoinRequestsPreviewAnswerResult>(value).is_err());
            let mut params = json!({"account_id":"a","chat_id":"group","user_id":"42"});
            params[name] = extra;
            assert!(serde_json::from_value::<JoinRequestsPreviewAnswerParams>(params).is_err());
        }
    }
    for (field, bad) in [
        ("kind", json!("channel")), ("kind", json!("basicGroup")), ("kind", json!(false)),
        ("state", json!("future")), ("state", Value::Null),
        ("can_approve", json!(0)), ("can_approve", json!("false")), ("can_approve", Value::Null),
        ("can_decline", json!(1)), ("can_decline", json!("false")), ("can_decline", Value::Null),
        ("title", json!({})), ("user_label", json!(42)), ("about", json!([])),
        ("requested_at", json!(123)), ("requested_at", json!("2026-12-02")),
        ("requested_at", json!("2026-13-02T10:20:30Z")),
    ] {
        let mut value = unavailable();
        value[field] = bad;
        assert!(serde_json::from_value::<JoinRequestsPreviewAnswerResult>(value).is_err(), "{field}");
    }
    let params = json!({"account_id":"a","chat_id":"group","user_id":"42"});
    for field in ["account_id", "chat_id", "user_id"] {
        let mut missing = params.clone();
        missing.as_object_mut().unwrap().remove(field);
        assert!(serde_json::from_value::<JoinRequestsPreviewAnswerParams>(missing).is_err());
        for bad in [Value::Null, json!(false), json!(42), json!({}), json!([])] {
            let mut value = params.clone();
            value[field] = bad;
            assert!(serde_json::from_value::<JoinRequestsPreviewAnswerParams>(value).is_err());
        }
    }
}

#[test]
fn additive_optional_entry_keeps_major_compatibility_and_frozen_list_answer() {
    assert_eq!(API_VERSION, "1.16.0");
    for old in ["1.0.0", "1.1.0", "1.2.0", "1.3.0", "1.4.0", "1.5.0", "1.6.0"] {
        assert!(versions_compatible(API_VERSION, old));
        assert!(versions_compatible(old, API_VERSION));
    }
    assert!(!versions_compatible(API_VERSION, "2.0.0"));
    let preview = method("join_requests.preview_answer").unwrap();
    assert_eq!(preview.capability, Some("join_requests.preview"));
    assert_eq!(preview.timeout_seconds, 60);
    assert_eq!(preview.direction, CallDirection::CoreToPlugin);
    assert_eq!(METHODS.len(), 133);
    assert_eq!(METHODS.iter().filter(|m| m.direction == CallDirection::CoreToPlugin).count(), 130);
    assert_eq!(METHODS.iter().filter(|m| m.direction == CallDirection::PluginToCore).count(), 3);
    let mut caps = Capabilities::new();
    caps.enable("join_requests.preview");
    assert!(!caps.has("join_requests"));
    assert!(caps.unknown_keys().next().is_none());
    assert!(!ch_protocol::capabilities::PARAMETERISED.iter().any(|(name, _)| *name == "join_requests.preview"));
    for name in ["join_requests.list", "join_requests.answer"] {
        let old = method(name).unwrap();
        assert_eq!(old.capability, Some("join_requests"));
        assert_eq!(old.timeout_seconds, 60);
    }
    let wire = json!({"account_id":"a","chat_id":"group","user_id":"42","approve":true,"future":true});
    let old: JoinRequestsAnswerParams = serde_json::from_value(wire).unwrap();
    assert_eq!(serde_json::to_value(old).unwrap(), json!({"account_id":"a","chat_id":"group","user_id":"42","approve":true}));
    let old: JoinRequestsAnswerResult = serde_json::from_value(json!({})).unwrap();
    assert_eq!(serde_json::to_value(old).unwrap(), json!({}));
    let old: JoinRequestsListParams = serde_json::from_value(json!({"account_id":"a","chat_id":"group","limit":1,"cursor":null,"future":true})).unwrap();
    assert_eq!(serde_json::to_value(old).unwrap(), json!({"account_id":"a","chat_id":"group","limit":1}));
}

#[test]
fn nested_typed_wrappers_and_containers_preserve_only_declared_nulls() {
    #[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize)]
    struct Wrapper { preview: Option<JoinRequestsPreviewAnswerResult> }
    #[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize)]
    struct Outer { items: Vec<Wrapper>, by_name: std::collections::BTreeMap<String, JoinRequestsPreviewAnswerResult> }
    let raw = json!({"items":[{"preview":unavailable()}],"by_name":{"selected":unavailable()}});
    let typed: Outer = serde_json::from_value(raw.clone()).unwrap();
    assert_eq!(serde_json::to_value(&typed).unwrap(), raw);
    assert_eq!(serde_json::from_value::<Outer>(raw).unwrap(), typed);
    let old: ch_protocol::dto::JoinRequest = serde_json::from_value(json!({"user":{"id":"42"},"requested_at":null,"about":null})).unwrap();
    assert_eq!(serde_json::to_value(old).unwrap(), json!({"user":{"id":"42"}}));
}
