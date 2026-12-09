//! API1.6's closed pair-preview shape and required nulls, without lossy comparison.
use ch_protocol::methods::{
    AdminRights, MembersSetAdminParams, MembersSetAdminResult, MembersPreviewAdminParams, MembersPreviewAdminResult,
};
use ch_protocol::{API_VERSION, CallDirection, Capabilities, METHODS, method, versions_compatible};
use serde_json::{Value, json};

fn unavailable() -> Value {
    json!({"chat_id":"group","user_id":"42","title":null,"user_label":null,
        "kind":null,"state":"unavailable","rights":null,"grantable":null,"rank":null,"can_set":false,"can_demote":false})
}

fn rights() -> Value {
    json!({"change_info":false,"delete_messages":false,"ban_users":false,"invite_users":false,
        "pin_messages":false,"add_admins":false,"manage_call":false,"manage_topics":false})
}

#[test]
fn exact_preview_nullable_fields_are_required_and_survive_serialization() {
    for value in [
        unavailable(),
        json!({"chat_id":"group","user_id":"42","title":"Group","user_label":"Person",
            "kind":"supergroup","state":"member","rights":null,"grantable":rights(),"rank":null,"can_set":true,"can_demote":false}),
        json!({"chat_id":"group","user_id":"42","title":"Group","user_label":null,
            "kind":"supergroup","state":"admin","rights":rights(),"grantable":rights(),"rank":"","can_set":false,"can_demote":false}),
    ] {
        let typed: MembersPreviewAdminResult = serde_json::from_value(value.clone()).unwrap();
        let encoded = serde_json::to_value(&typed).unwrap();
        assert_eq!(encoded, value);
        assert_eq!(serde_json::from_value::<MembersPreviewAdminResult>(encoded).unwrap(), typed);
        for field in value.as_object().unwrap().keys() {
            let mut missing = value.clone();
            missing.as_object_mut().unwrap().remove(field);
            assert!(serde_json::from_value::<MembersPreviewAdminResult>(missing).is_err(), "{field}");
        }
    }
}

#[test]
fn closed_preview_rejects_extras_wrong_scalars_and_unknown_literals() {
    for extra in [Value::Null, json!(false), json!([]), json!({})] {
        let mut value = unavailable();
        value["extra"] = extra.clone();
        assert!(serde_json::from_value::<MembersPreviewAdminResult>(value).is_err());
        let value = json!({"account_id":"a","chat_id":"group","user_id":"42","extra":extra});
        assert!(serde_json::from_value::<MembersPreviewAdminParams>(value).is_err());
    }
    for (field, bad) in [
        ("kind", json!("channel")), ("kind", json!("basicGroup")), ("kind", json!(false)),
        ("state", json!("future")), ("state", Value::Null),
        ("can_set", json!(0)), ("can_set", json!("false")), ("can_set", json!({})), ("can_set", Value::Null),
        ("title", json!({})), ("user_label", json!(42)), ("rank", json!(1)),
        ("can_demote", json!(0)), ("can_demote", json!("false")), ("can_demote", Value::Null),
        ("rights", json!([])), ("grantable", json!(false)),
    ] {
        let mut value = unavailable();
        value[field] = bad;
        assert!(serde_json::from_value::<MembersPreviewAdminResult>(value).is_err(), "{field}");
    }
    let params = json!({"account_id":"a","chat_id":"group","user_id":"42"});
    for field in ["account_id", "chat_id", "user_id"] {
        let mut missing = params.clone();
        missing.as_object_mut().unwrap().remove(field);
        assert!(serde_json::from_value::<MembersPreviewAdminParams>(missing).is_err());
    }
}

#[test]
fn additive_optional_entry_keeps_major_compatibility_and_frozen_setter() {
    assert_eq!(API_VERSION, "1.18.0");
    for old in ["1.0.0", "1.1.0", "1.2.0", "1.3.0", "1.4.0", "1.5.0"] {
        assert!(versions_compatible(API_VERSION, old));
        assert!(versions_compatible(old, API_VERSION));
    }
    let preview = method("members.preview_admin").unwrap();
    assert_eq!(preview.capability, Some("members.admin.preview"));
    assert_eq!(preview.timeout_seconds, 60);
    assert_eq!(preview.direction, CallDirection::CoreToPlugin);
    assert_eq!(METHODS.iter().filter(|m| m.direction == CallDirection::CoreToPlugin).count(), 131);
    assert_eq!(METHODS.iter().filter(|m| m.direction == CallDirection::PluginToCore).count(), 3);
    let mut caps = Capabilities::new();
    caps.enable("members.admin.preview");
    assert!(!caps.has("members") && !caps.has("members.admin"));
    assert!(!caps.has("members.ban.preview") && !caps.has("members.invite.preview"));
    for key in ["members.admin.preview", "members.ban.preview", "members.invite.preview"] {
        assert!(!ch_protocol::capabilities::PARAMETERISED.iter().any(|(name, _)| *name == key));
    }
    assert!(caps.unknown_keys().next().is_none());
    assert_eq!(method("members.set_admin").unwrap().capability, Some("members.admin"));
    assert_eq!(method("members.set_admin").unwrap().timeout_seconds, 60);
    let wire = json!({"account_id":"a","chat_id":"group","user_id":"42","admin":true,"rank":"tag","rights":{"other":true,"future":false}});
    let old: MembersSetAdminParams = serde_json::from_value(wire.clone()).unwrap();
    assert_eq!(serde_json::to_value(old).unwrap(), wire);
    let empty = json!({});
    let old: MembersSetAdminResult = serde_json::from_value(empty.clone()).unwrap();
    assert_eq!(serde_json::to_value(old).unwrap(), empty);
}


#[test]
fn exact_eight_rights_require_every_boolean_and_reject_other_or_coercion() {
    let good = rights();
    let typed: AdminRights = serde_json::from_value(good.clone()).unwrap();
    assert_eq!(serde_json::to_value(typed).unwrap(), good);
    for field in good.as_object().unwrap().keys() {
        let mut missing = good.clone();
        missing.as_object_mut().unwrap().remove(field);
        assert!(serde_json::from_value::<AdminRights>(missing).is_err());
        for bad in [Value::Null, json!(0), json!(1), json!("false"), json!({}), json!([])] {
            let mut value = good.clone();
            value[field] = bad;
            assert!(serde_json::from_value::<AdminRights>(value.clone()).is_err(), "{field}");
            for name in ["rights", "grantable"] {
                let mut preview = unavailable();
                preview[name] = value.clone();
                assert!(serde_json::from_value::<MembersPreviewAdminResult>(preview).is_err());
            }
        }
        for flag in [true, false] {
            let mut value = good.clone();
            value[field] = json!(flag);
            let typed: AdminRights = serde_json::from_value(value.clone()).unwrap();
            assert_eq!(serde_json::to_value(typed).unwrap(), value);
        }
    }
    let mut extra = good;
    extra["other"] = json!(true);
    assert!(serde_json::from_value::<AdminRights>(extra).is_err());
}

#[test]
fn nested_known_typed_wrappers_preserve_six_nulls_without_changing_old_dtos() {
    #[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize)]
    struct Wrapper { preview: Option<MembersPreviewAdminResult> }
    #[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize)]
    struct Outer { items: Vec<Wrapper> }
    let raw = json!({"items":[{"preview":unavailable()}]});
    let typed: Outer = serde_json::from_value(raw.clone()).unwrap();
    assert_eq!(serde_json::to_value(&typed).unwrap(), raw);
    assert_eq!(serde_json::from_value::<Outer>(raw).unwrap(), typed);
    let old: MembersSetAdminParams = serde_json::from_value(json!({
        "account_id":"a","chat_id":"group","user_id":"42","admin":true,"rank":null,"rights":null})).unwrap();
    assert_eq!(serde_json::to_value(old).unwrap(), json!({"account_id":"a","chat_id":"group","user_id":"42","admin":true}));
}
