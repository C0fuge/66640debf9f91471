//! API1.8 closed wire and comparison tests. Synthetic descriptors grant no permit.
use ch_protocol::group_photo::*;
use ch_protocol::{
    API_VERSION, CallDirection, Capabilities, ErrorObject, METHODS, method, versions_compatible,
};
use serde_json::{Value, json};

fn source() -> Value {
    json!({"size":1,"sha256":"a".repeat(64),"format":"png_rgb8_square_v1","width":160,"height":160})
}
fn result() -> Value {
    json!({"path":"/synthetic/stage/bytes","source":source(),"review_context":null,"bytes_base64":null,"remaining_ms":600000})
}
fn preview() -> Value {
    json!({"context":"b".repeat(32),"title":"Synthetic group","kind":"supergroup","current":"absent","operation":"set","source":source()})
}
fn final_result() -> Value {
    let mut v = result();
    v["review_context"] = json!("b".repeat(32));
    v["bytes_base64"] = json!("YQ==");
    v
}

#[test]
fn exact_contracts_roundtrip_and_reject_missing_extra_and_duplicate_fields() {
    macro_rules! check {
        ($ty:ty, $value:expr) => {{
            let raw = $value;
            let typed: $ty = serde_json::from_value(raw.clone()).unwrap();
            assert_eq!(serde_json::to_value(&typed).unwrap(), raw);
            for field in raw.as_object().unwrap().keys() {
                let mut missing = raw.clone();
                missing.as_object_mut().unwrap().remove(field);
                assert!(
                    serde_json::from_value::<$ty>(missing).is_err(),
                    "missing {field}"
                );
            }
            let mut extra = raw.clone();
            extra["extra"] = Value::Null;
            assert!(serde_json::from_value::<$ty>(extra).is_err());
            let encoded = serde_json::to_string(&raw).unwrap();
            let (field, value) = raw.as_object().unwrap().iter().next().unwrap();
            let duplicate = format!(
                "{},{}:{}}}",
                &encoded[..encoded.len() - 1],
                serde_json::to_string(field).unwrap(),
                value
            );
            assert!(serde_json::from_str::<$ty>(&duplicate).is_err());
        }};
    }
    check!(GroupPhotoSource, source());
    check!(
        GroupPreviewPhotoParams,
        json!({"account_id":"a","chat_id":"group","path":"/synthetic/stage/bytes"})
    );
    check!(GroupPreviewPhotoResult, preview());
    check!(
        SourcesGroupPhotoParams,
        json!({"account_id":"a","parent_request_id":1})
    );
    check!(SourcesGroupPhotoResult, result());
    check!(SourcesGroupPhotoResult, final_result());
    assert!(decode_source_result(&serde_json::to_string(&result()).unwrap()).is_ok());
    assert!(decode_preview_result(&serde_json::to_string(&preview()).unwrap()).is_ok());
}

#[test]
fn strict_source_bounds_and_cross_field_relations() {
    for (field, bad) in [
        ("size", json!(0)),
        ("size", json!(1048577)),
        ("size", json!(true)),
        ("size", json!(1.0)),
        ("sha256", json!("A".repeat(64))),
        ("sha256", json!("a".repeat(63))),
        ("format", json!("png")),
        ("width", json!(159)),
        ("width", json!(1025)),
        ("height", json!(161)),
        ("height", json!(160.0)),
        ("height", json!(false)),
    ] {
        let mut v = source();
        v[field] = bad;
        assert!(
            serde_json::from_value::<GroupPhotoSource>(v).is_err(),
            "{field}"
        );
    }
    for bad in [
        Value::Null,
        json!(false),
        json!(true),
        json!(0),
        json!(-1),
        json!("1"),
        json!(1.0),
        json!(9223372036854775808_u64),
    ] {
        assert!(
            serde_json::from_value::<SourcesGroupPhotoParams>(
                json!({"account_id":"a","parent_request_id":bad})
            )
            .is_err()
        );
    }
    assert!(
        serde_json::from_value::<SourcesGroupPhotoParams>(
            json!({"account_id":"a","parent_request_id":i64::MAX})
        )
        .is_ok()
    );
    for (field, bad) in [
        ("context", json!("B".repeat(32))),
        ("title", json!(" \n")),
        ("title", json!("bad\u{202e}title")),
        ("title", json!("я".repeat(16385))),
        ("kind", json!("group")),
        ("current", json!("present")),
        ("operation", json!("replace")),
    ] {
        let mut v = preview();
        v[field] = bad;
        assert!(
            serde_json::from_value::<GroupPreviewPhotoResult>(v).is_err(),
            "{field}"
        );
    }
    assert!(
        serde_json::from_str::<GroupPreviewPhotoResult>(
            &serde_json::to_string(&preview())
                .unwrap()
                .replace("Synthetic group", "\\ud800")
        )
        .is_err()
    );
    let mut present = preview();
    present["current"] = json!("present");
    present["operation"] = json!("replace");
    assert!(serde_json::from_value::<GroupPreviewPhotoResult>(present).is_ok());
    for bad in ["\0".into(), "я".repeat(2049)] {
        assert!(
            serde_json::from_value::<GroupPreviewPhotoParams>(
                json!({"account_id":"a","chat_id":"group","path":bad})
            )
            .is_err()
        );
    }
}

#[test]
fn source_phase_canonical_base64_and_raw_byte_caps() {
    for (field, bad) in [
        ("remaining_ms", json!(0)),
        ("remaining_ms", json!(600001)),
        ("remaining_ms", json!(true)),
        ("remaining_ms", json!(1.0)),
        ("review_context", Value::Null),
        ("review_context", json!("b".repeat(31))),
        ("bytes_base64", Value::Null),
        ("bytes_base64", json!("YQ")),
        ("bytes_base64", json!("YQ=\n")),
        ("bytes_base64", json!("YR==")),
        ("bytes_base64", json!("YQ===")),
        ("bytes_base64", json!("-w==")),
        ("bytes_base64", json!("YWJj")),
        ("bytes_base64", json!("YQ==".repeat(349527))),
    ] {
        let mut v = final_result();
        v[field] = bad;
        assert!(
            serde_json::from_value::<SourcesGroupPhotoResult>(v).is_err(),
            "{field}"
        );
    }
    // 1MiB of zero bytes: canonical padded result is exactly 1,398,104 bytes.
    let mut maximum = final_result();
    maximum["source"]["size"] = json!(1048576);
    maximum["bytes_base64"] = json!(format!("{}AA==", "AAAA".repeat(349525)));
    assert_eq!(maximum["bytes_base64"].as_str().unwrap().len(), 1398104);
    assert!(serde_json::from_value::<SourcesGroupPhotoResult>(maximum).is_ok());
    assert!(
        decode_source_result(
            &(result().to_string() + &" ".repeat(MAX_GROUP_PHOTO_SOURCE_RESULT_BYTES))
        )
        .is_err()
    );
    assert!(
        decode_preview_result(
            &(preview().to_string() + &" ".repeat(MAX_GROUP_PHOTO_PREVIEW_RESULT_BYTES))
        )
        .is_err()
    );
}

#[test]
fn explicit_nulls_survive_nested_typed_repeated_encoding_without_changing_old_dtos() {
    #[derive(serde::Serialize, serde::Deserialize)]
    struct Wrapped {
        source: Option<SourcesGroupPhotoResult>,
    }
    #[derive(serde::Serialize, serde::Deserialize)]
    struct Outer {
        items: Vec<Wrapped>,
        by_name: std::collections::BTreeMap<String, SourcesGroupPhotoResult>,
    }
    let raw = json!({"items":[{"source":result()}],"by_name":{"selected":result()}});
    let mut value = raw.clone();
    for _ in 0..3 {
        let typed: Outer = serde_json::from_value(value).unwrap();
        value = serde_json::to_value(typed).unwrap();
        assert_eq!(value, raw);
    }
    let old: ch_protocol::methods::GroupEditPhotoParams = serde_json::from_value(
        json!({"account_id":"a","chat_id":"group","path":null,"old_extra":1}),
    )
    .unwrap();
    assert_eq!(
        serde_json::to_value(old).unwrap(),
        json!({"account_id":"a","chat_id":"group"})
    );
    let old: ch_protocol::dto::Conversation =
        serde_json::from_value(json!({"id":"c","kind":"dm","pinned":null})).unwrap();
    assert_eq!(
        serde_json::to_value(old).unwrap(),
        json!({"id":"c","kind":"dm"})
    );
}

#[test]
fn parent_comparison_is_pure_and_cannot_create_runtime_authority() {
    let value: SourcesGroupPhotoResult = serde_json::from_value(result()).unwrap();
    let source: GroupPhotoSource = serde_json::from_value(source()).unwrap();
    let context = "b".repeat(32);
    assert!(
        value
            .validate_parent("group.preview_photo", &value.path, &source, None)
            .is_ok()
    );
    for method in [
        "group.edit_photo",
        "messages.send_file",
        "sources.group_photo",
    ] {
        assert!(
            value
                .validate_parent(method, &value.path, &source, None)
                .is_err()
        );
    }
    assert!(
        value
            .validate_parent("group.preview_photo", "/foreign/bytes", &source, None)
            .is_err()
    );
    assert!(
        value
            .validate_parent("group.preview_photo", &value.path, &source, Some(&context))
            .is_err()
    );
    let final_value: SourcesGroupPhotoResult = serde_json::from_value(final_result()).unwrap();
    assert!(
        final_value
            .validate_parent("group.edit_photo", &value.path, &source, Some(&context))
            .is_ok()
    );
    assert!(
        final_value
            .validate_parent(
                "group.edit_photo",
                &value.path,
                &source,
                Some(&"c".repeat(32))
            )
            .is_err()
    );
    assert!(
        final_value
            .validate_parent("group.preview_photo", &value.path, &source, None)
            .is_err()
    );
}

#[test]
fn only_exact_known_capability_object_grants_support_and_optional_error_is_narrow() {
    let good = json!({"source":"host_bytes_v1","image":"png_rgb8_square_v1","max_bytes":1048576});
    let mut caps = Capabilities::new();
    caps.enable("group.photo");
    caps.enable("chat.get");
    caps.enable("send.file");
    assert!(!caps.group_photo_upload_supported());
    for bad in [
        json!(false),
        json!(true),
        json!({}),
        json!({"source":"host_bytes_v1","image":"png_rgb8_square_v1","max_bytes":1048576,"extra":1}),
        json!({"source":"host_bytes_v1","image":"png","max_bytes":1048576}),
        json!({"source":"host_bytes_v1","image":"png_rgb8_square_v1","max_bytes":true}),
    ] {
        let caps: Capabilities = serde_json::from_value(json!({"group.photo.upload":bad})).unwrap();
        assert!(!caps.has("group.photo.upload"));
    }
    caps.enable_with("group.photo.upload", &good);
    assert!(caps.has("group.photo.upload"));
    let detail =
        json!({"version":1,"phase":"upload_only","final_dispatched":false,"retry_safe":false});
    let raw = json!({"code":-32006,"message":"synthetic","data":{"code":"NETWORK","group_photo_upload":detail}});
    let error: ErrorObject = serde_json::from_value(raw.clone()).unwrap();
    assert_eq!(
        serde_json::to_value(error.data.unwrap().group_photo_upload_detail().unwrap()).unwrap(),
        detail
    );
    for (field, bad) in [
        ("version", json!(true)),
        ("phase", json!("final_possible")),
        ("final_dispatched", json!(true)),
        ("retry_safe", json!(0)),
        ("extra", Value::Null),
    ] {
        let mut malformed = raw.clone();
        malformed["data"]["group_photo_upload"][field] = bad;
        let error: ErrorObject = serde_json::from_value(malformed).unwrap();
        assert_eq!(error.code(), ch_protocol::ErrorCode::Network);
        assert!(error.data.unwrap().group_photo_upload_detail().is_none());
    }
}

#[test]
fn additive_registry_keeps_removal_and_old_peer_compatibility() {
    assert_eq!(API_VERSION, "1.13.0");
    assert_eq!(METHODS.len(), 130);
    assert_eq!(
        METHODS
            .iter()
            .filter(|m| m.direction == CallDirection::CoreToPlugin)
            .count(),
        127
    );
    assert_eq!(
        METHODS
            .iter()
            .filter(|m| m.direction == CallDirection::PluginToCore)
            .count(),
        3
    );
    for (name, direction, timeout) in [
        ("group.preview_photo", CallDirection::CoreToPlugin, 60),
        ("sources.group_photo", CallDirection::PluginToCore, 30),
    ] {
        let row = method(name).unwrap();
        assert_eq!(
            (
                row.direction,
                row.timeout_seconds,
                row.progress,
                row.capability
            ),
            (direction, timeout, false, Some("group.photo.upload"))
        );
    }
    let old = method("group.edit_photo").unwrap();
    assert_eq!(
        (old.timeout_seconds, old.progress, old.capability),
        (600, true, Some("group.photo"))
    );
    for old in ["1.0.0", "1.6.0", "1.7.0"] {
        assert!(versions_compatible(API_VERSION, old));
        assert!(versions_compatible(old, API_VERSION));
    }
}
