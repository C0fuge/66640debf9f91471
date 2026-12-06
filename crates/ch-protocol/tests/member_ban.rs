//! API1.5's closed pair-preview shape and required nulls, without lossy comparison.
use ch_protocol::methods::{
    MembersBanParams, MembersBanResult, MembersPreviewBanParams, MembersPreviewBanResult,
};
use ch_protocol::{API_VERSION, CallDirection, Capabilities, METHODS, method, versions_compatible};
use serde_json::{Value, json};

fn unavailable() -> Value {
    json!({"chat_id":"group","user_id":"42","title":null,"user_label":null,
        "kind":null,"state":"unavailable","can_set":false})
}

#[test]
fn exact_preview_nullable_fields_are_required_and_survive_serialization() {
    for value in [
        unavailable(),
        json!({"chat_id":"group","user_id":"42","title":"Group","user_label":"Person",
            "kind":"supergroup","state":"member","can_set":true}),
        json!({"chat_id":"group","user_id":"42","title":"Group","user_label":null,
            "kind":"supergroup","state":"permanently_banned","can_set":false}),
    ] {
        let typed: MembersPreviewBanResult = serde_json::from_value(value.clone()).unwrap();
        let encoded = serde_json::to_value(&typed).unwrap();
        assert_eq!(encoded, value);
        assert_eq!(serde_json::from_value::<MembersPreviewBanResult>(encoded).unwrap(), typed);
        for field in value.as_object().unwrap().keys() {
            let mut missing = value.clone();
            missing.as_object_mut().unwrap().remove(field);
            assert!(serde_json::from_value::<MembersPreviewBanResult>(missing).is_err(), "{field}");
        }
    }
}

#[test]
fn closed_preview_rejects_extras_wrong_scalars_and_unknown_literals() {
    for extra in [Value::Null, json!(false), json!([]), json!({})] {
        let mut value = unavailable();
        value["extra"] = extra.clone();
        assert!(serde_json::from_value::<MembersPreviewBanResult>(value).is_err());
        let value = json!({"account_id":"a","chat_id":"group","user_id":"42","extra":extra});
        assert!(serde_json::from_value::<MembersPreviewBanParams>(value).is_err());
    }
    for (field, bad) in [
        ("kind", json!("channel")), ("kind", json!("basicGroup")), ("kind", json!(false)),
        ("state", json!("future")), ("state", Value::Null),
        ("can_set", json!(0)), ("can_set", json!("false")), ("can_set", json!({})), ("can_set", Value::Null),
        ("title", json!({})), ("user_label", json!(42)),
    ] {
        let mut value = unavailable();
        value[field] = bad;
        assert!(serde_json::from_value::<MembersPreviewBanResult>(value).is_err(), "{field}");
    }
    let params = json!({"account_id":"a","chat_id":"group","user_id":"42"});
    for field in ["account_id", "chat_id", "user_id"] {
        let mut missing = params.clone();
        missing.as_object_mut().unwrap().remove(field);
        assert!(serde_json::from_value::<MembersPreviewBanParams>(missing).is_err());
    }
}

#[test]
fn additive_optional_entry_keeps_major_compatibility_and_frozen_ban() {
    assert_eq!(API_VERSION, "1.15.0");
    for old in ["1.0.0", "1.1.0", "1.2.0", "1.3.0", "1.4.0"] {
        assert!(versions_compatible(API_VERSION, old));
        assert!(versions_compatible(old, API_VERSION));
    }
    let preview = method("members.preview_ban").unwrap();
    assert_eq!(preview.capability, Some("members.ban.preview"));
    assert_eq!(preview.timeout_seconds, 60);
    assert_eq!(preview.direction, CallDirection::CoreToPlugin);
    assert_eq!(METHODS.iter().filter(|m| m.direction == CallDirection::CoreToPlugin).count(), 129);
    assert_eq!(METHODS.iter().filter(|m| m.direction == CallDirection::PluginToCore).count(), 3);
    let mut caps = Capabilities::new();
    caps.enable("members");
    caps.enable("members.ban");
    assert!(!caps.has("members.ban.preview"));
    caps.enable("members.ban.preview");
    assert!(caps.unknown_keys().next().is_none());
    assert_eq!(method("members.ban").unwrap().capability, Some("members.ban"));
    let wire = json!({"account_id":"a","chat_id":"group","user_id":"42","banned":true});
    let old: MembersBanParams = serde_json::from_value(wire.clone()).unwrap();
    assert_eq!(serde_json::to_value(old).unwrap(), wire);
    let empty = json!({});
    let old: MembersBanResult = serde_json::from_value(empty.clone()).unwrap();
    assert_eq!(serde_json::to_value(old).unwrap(), empty);
}
