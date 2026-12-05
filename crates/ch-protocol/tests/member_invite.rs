//! API1.4's closed pair-preview shape and required nulls, without lossy comparison.
use ch_protocol::methods::{
    MembersInviteParams, MembersInviteResult, MembersPreviewInviteParams, MembersPreviewInviteResult,
};
use ch_protocol::{API_VERSION, CallDirection, Capabilities, METHODS, method, versions_compatible};
use serde_json::{Value, json};

fn unavailable() -> Value {
    json!({"chat_id":"group","user_id":"42","title":null,"user_label":null,
        "kind":null,"eligibility":"unavailable","can_invite":false})
}

#[test]
fn exact_preview_nullable_fields_are_required_and_survive_serialization() {
    for value in [
        unavailable(),
        json!({"chat_id":"group","user_id":"42","title":"Group","user_label":"Person",
            "kind":"basicGroup","eligibility":"eligible","can_invite":true}),
        json!({"chat_id":"group","user_id":"42","title":"Group","user_label":null,
            "kind":"supergroup","eligibility":"already_member","can_invite":false}),
    ] {
        let typed: MembersPreviewInviteResult = serde_json::from_value(value.clone()).unwrap();
        let encoded = serde_json::to_value(&typed).unwrap();
        assert_eq!(encoded, value);
        assert_eq!(serde_json::from_value::<MembersPreviewInviteResult>(encoded).unwrap(), typed);
        for field in value.as_object().unwrap().keys() {
            let mut missing = value.clone();
            missing.as_object_mut().unwrap().remove(field);
            assert!(serde_json::from_value::<MembersPreviewInviteResult>(missing).is_err(), "{field}");
        }
    }
}

#[test]
fn closed_preview_rejects_extras_wrong_scalars_and_unknown_literals() {
    for extra in [Value::Null, json!(false), json!([]), json!({})] {
        let mut value = unavailable();
        value["extra"] = extra.clone();
        assert!(serde_json::from_value::<MembersPreviewInviteResult>(value).is_err());
        let value = json!({"account_id":"a","chat_id":"group","user_id":"42","extra":extra});
        assert!(serde_json::from_value::<MembersPreviewInviteParams>(value).is_err());
    }
    for (field, bad) in [
        ("kind", json!("channel")), ("kind", json!(false)),
        ("eligibility", json!("future")), ("eligibility", Value::Null),
        ("can_invite", json!(0)), ("can_invite", Value::Null),
        ("title", json!({})), ("user_label", json!(42)),
    ] {
        let mut value = unavailable();
        value[field] = bad;
        assert!(serde_json::from_value::<MembersPreviewInviteResult>(value).is_err(), "{field}");
    }
    let params = json!({"account_id":"a","chat_id":"group","user_id":"42"});
    for field in ["account_id", "chat_id", "user_id"] {
        let mut missing = params.clone();
        missing.as_object_mut().unwrap().remove(field);
        assert!(serde_json::from_value::<MembersPreviewInviteParams>(missing).is_err());
    }
}

#[test]
fn additive_optional_entry_keeps_major_compatibility_and_frozen_invite() {
    assert_eq!(API_VERSION, "1.12.0");
    for old in ["1.0.0", "1.1.0", "1.2.0", "1.3.0", "1.4.0"] {
        assert!(versions_compatible(API_VERSION, old));
        assert!(versions_compatible(old, API_VERSION));
    }
    let preview = method("members.preview_invite").unwrap();
    assert_eq!(preview.capability, Some("members.invite.preview"));
    assert_eq!(preview.timeout_seconds, 60);
    assert_eq!(preview.direction, CallDirection::CoreToPlugin);
    assert_eq!(METHODS.iter().filter(|m| m.direction == CallDirection::CoreToPlugin).count(), 127);
    assert_eq!(METHODS.iter().filter(|m| m.direction == CallDirection::PluginToCore).count(), 3);
    let mut caps = Capabilities::new();
    caps.enable("members");
    caps.enable("members.invite");
    assert!(!caps.has("members.invite.preview"));
    caps.enable("members.invite.preview");
    assert!(caps.unknown_keys().next().is_none());
    assert_eq!(method("members.invite").unwrap().capability, Some("members.invite"));
    let wire = json!({"account_id":"a","chat_id":"group","user_ids":["42"]});
    let old: MembersInviteParams = serde_json::from_value(wire.clone()).unwrap();
    assert_eq!(serde_json::to_value(old).unwrap(), wire);
    let failed = json!({"failed":["42"]});
    let old: MembersInviteResult = serde_json::from_value(failed.clone()).unwrap();
    assert_eq!(serde_json::to_value(old).unwrap(), failed);
}
