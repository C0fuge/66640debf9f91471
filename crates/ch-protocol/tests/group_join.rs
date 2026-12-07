//! Synthetic pure API1.10 boundaries. None of these DTOs is runtime authority.
use ch_protocol::group_join::*;
use ch_protocol::{API_VERSION, CallDirection, Capabilities, ErrorObject, Flag, METHODS, method};
use serde_json::{Value, json};

fn params() -> Value {
    json!({"account_id":"synthetic","link":"https://t.me/+Synthetic_42-"})
}
fn preview() -> Value {
    json!({"chat_id":"-1000000000042","title":"Synthetic group","about":"","kind":"supergroup","state":"eligible","can_join":true})
}
fn unavailable() -> Value {
    json!({"chat_id":null,"title":null,"about":null,"kind":null,"state":"unavailable","can_join":false})
}
fn refusal() -> Value {
    json!({"code":-32602,"message":REFUSAL_MESSAGE,"data":{"code":"INVALID_PARAMS","group_join":{"version":1,"outcome":"not_performed","basis":"not_dispatched","retry_safe":false}}})
}
#[test]
fn exact_required_fields_raw_duplicates_and_typed_serialization() {
    macro_rules! closed {
        ($ty:ty,$value:expr) => {{
            let good = $value;
            let typed: $ty = serde_json::from_value(good.clone()).unwrap();
            assert_eq!(serde_json::to_value(typed).unwrap(), good);
            for key in good.as_object().unwrap().keys() {
                let mut missing = good.clone();
                missing.as_object_mut().unwrap().remove(key);
                assert!(serde_json::from_value::<$ty>(missing).is_err());
            }
            let mut extra = good.clone();
            extra["extra"] = Value::Null;
            assert!(serde_json::from_value::<$ty>(extra).is_err());
            let raw = good.to_string();
            let key = good.as_object().unwrap().keys().next().unwrap();
            let duplicate = raw.replacen(
                &format!("\"{key}\":"),
                &format!("\"{key}\":null,\"{key}\":"),
                1,
            );
            assert!(serde_json::from_str::<$ty>(&duplicate).is_err());
        }};
    }
    closed!(GroupPreviewJoinByLinkParams, params());
    closed!(GroupPreviewJoinByLinkResult, preview());
    closed!(GroupPreviewJoinByLinkResult, unavailable());
    closed!(
        GroupJoinByLinkProfileResult,
        json!({"chat_id":"-1000000000042","pending":false})
    );
    closed!(GroupJoinDetail, refusal()["data"]["group_join"].clone());
    closed!(GroupJoinRefusalError, refusal());
    let mut typed: GroupPreviewJoinByLinkResult = serde_json::from_value(preview()).unwrap();
    typed.can_join = false;
    assert!(serde_json::to_value(typed).is_err());
    let mut typed: GroupJoinRefusalError = serde_json::from_value(refusal()).unwrap();
    typed.data.group_join.version = 2;
    assert!(serde_json::to_value(typed).is_err());
}
#[test]
fn literal_invites_and_exact_byte_bounds() {
    for link in ["https://t.me/+A", "https://t.me/joinchat/A_9-"] {
        assert!(invite_hash(link).is_ok());
    }
    let prefix = "https://t.me/+";
    let max = format!("{prefix}{}", "x".repeat(2048 - prefix.len()));
    assert_eq!(max.len(), 2048);
    assert!(invite_hash(&max).is_ok());
    for link in [
        "",
        " https://t.me/+A",
        "https://t.me/+A ",
        "https://t.me/+A\n",
        "https://t.me/+A\0",
        "https://t.me/+A?x",
        "https://t.me/+A#x",
        "https://t.me/+A/",
        "https://t.me/+",
        "https://t.me/joinchat/",
        "https://T.me/+A",
        "http://t.me/+A",
        "https://t.me:443/+A",
        "https://u@t.me/+A",
        "https://t.me/+%41",
        "https://t.me/username",
        "tg://join?invite=A",
        "https://t.me/+А",
        "https://t.me/\\+A",
    ] {
        assert!(invite_hash(link).is_err(), "{link:?}");
    }
    assert!(invite_hash(&(max + "x")).is_err());
    let mut value = params();
    value["account_id"] = json!("я".repeat(129));
    assert!(decode_preview_params(&value.to_string()).is_err());
}
#[test]
fn complete_preview_matrix_required_nulls_and_canonical_ids() {
    let mut already = preview();
    already["state"] = json!("already_member");
    already["can_join"] = json!(false);
    assert!(decode_preview_result(&already.to_string()).is_ok());
    for title in [Value::Null, json!("Observed"), json!("")] {
        for about in [Value::Null, json!("Observed"), json!("")] {
            let mut value = unavailable();
            value["title"] = title.clone();
            value["about"] = about;
            assert_eq!(
                serde_json::to_value(decode_preview_result(&value.to_string()).unwrap()).unwrap(),
                value
            );
        }
    }
    for (field, bad) in [
        ("chat_id", Value::Null),
        ("title", Value::Null),
        ("about", Value::Null),
        ("kind", Value::Null),
        ("kind", json!("channel")),
        ("title", json!(" ")),
        ("about", json!("a\n")),
        ("title", json!("a\u{202e}")),
        ("about", json!("я".repeat(16385))),
        ("can_join", json!(false)),
        ("can_join", json!(1)),
        ("state", json!("alreadyMember")),
    ] {
        let mut value = preview();
        value[field] = bad;
        assert!(
            decode_preview_result(&value.to_string()).is_err(),
            "{field}"
        );
    }
    for field in ["chat_id", "kind"] {
        let mut value = unavailable();
        value[field] = preview()[field].clone();
        assert!(decode_preview_result(&value.to_string()).is_err());
    }
    for (id, valid) in [
        ("-1000000000001", true),
        ("-9223373036854775807", true),
        ("-1000000000000", false),
        ("-9223373036854775808", false),
        ("-01000000000001", false),
        ("-1000000000042\n", false),
        ("42", false),
        ("-42", false),
        ("-١٠٠٠٠٠٠٠٠٠٠٠١", false),
    ] {
        assert_eq!(canonical_channel_id(id), valid);
        let mut value = preview();
        value["chat_id"] = json!(id);
        assert_eq!(decode_preview_result(&value.to_string()).is_ok(), valid);
    }
    let mut maximum = preview();
    maximum["about"] = json!("я".repeat(MAX_TEXT_BYTES / 2));
    assert!(decode_preview_result(&maximum.to_string()).is_ok());
}
#[test]
fn strict_profile_does_not_narrow_the_frozen_final_seam() {
    assert!(decode_profile_result(r#"{"chat_id":"-1000000000042","pending":false}"#).is_ok());
    for raw in [
        r#"{"pending":false}"#,
        r#"{"chat_id":null,"pending":false}"#,
        r#"{"chat_id":"-1000000000042","pending":true}"#,
        r#"{"chat_id":"-1000000000042","pending":0}"#,
        r#"{"chat_id":"-1000000000042","pending":false,"extra":null}"#,
    ] {
        assert!(decode_profile_result(raw).is_err());
    }
    for raw in [
        r#"{"pending":true}"#,
        r#"{"chat_id":null,"pending":false}"#,
        r#"{"pending":false,"extra":null}"#,
    ] {
        let broad: ch_protocol::methods::GroupJoinByLinkResult = serde_json::from_str(raw).unwrap();
        assert!(broad.chat_id.is_none());
        assert!(
            serde_json::to_value(broad)
                .unwrap()
                .get("chat_id")
                .is_none()
        );
    }
    assert!(
        serde_json::from_str::<ch_protocol::methods::GroupJoinByLinkParams>(
            r#"{"account_id":"a","link":"frozen syntax","extra":1}"#
        )
        .is_ok()
    );
}
#[test]
fn exact_refusal_pairs_fixed_message_closed_data_and_no_coercion() {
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
            let mut value = refusal();
            value["code"] = json!(number);
            value["data"]["code"] = json!(code);
            value["data"]["group_join"]["basis"] = json!(basis);
            assert!(match_refusal_error(&value.to_string()).is_some());
        }
    }
    let raw = refusal().to_string();
    for broken in [
        raw.replace("\"code\":-32602", "\"code\":-32602.0"),
        raw.replace("\"code\":-32602", "\"code\":-3.2602e4"),
        raw.replace("\"version\":1", "\"version\":1e0"),
        raw.replace("\"version\":1", "\"version\":true"),
        raw.replace("\"version\":1", "\"version\":1,\"version\":1"),
        raw.replace("\"data\":", "\"extra\":null,\"data\":"),
        raw.replace("INVALID_PARAMS", "UNKNOWN"),
        raw.replace("INVALID_PARAMS", "FORBIDDEN"),
        raw.replace("group_join", "group_create"),
        raw.replace(REFUSAL_MESSAGE, "Other message"),
    ] {
        assert!(match_refusal_error(&broken).is_none(), "{broken}");
    }
    let mut generic = refusal();
    generic["data"]["extra"] = json!(true);
    let broad: ErrorObject = serde_json::from_value(generic.clone()).unwrap();
    assert!(broad.data.unwrap().group_join_detail().is_some());
    assert!(match_refusal_error(&generic.to_string()).is_none());
    assert!(
        decode_refusal_error(&format!(
            "{}{}",
            " ".repeat(MAX_REFUSAL_ERROR_BYTES - raw.len()),
            raw
        ))
        .is_ok()
    );
    assert!(
        decode_refusal_error(&format!(
            "{}{}",
            " ".repeat(MAX_REFUSAL_ERROR_BYTES + 1 - raw.len()),
            raw
        ))
        .is_err()
    );
}
#[test]
fn original_envelope_ids_nested_duplicates_and_body_bounds() {
    let request =
        json!({"jsonrpc":"2.0","id":1,"method":"group.preview_join_by_link","params":params()})
            .to_string();
    assert!(decode_preview_request(&request).is_ok());
    assert!(
        decode_profile_request(
            &request.replace("group.preview_join_by_link", "group.join_by_link")
        )
        .is_ok()
    );
    for id in [
        "true",
        "null",
        "\"1\"",
        "1.0",
        "1e0",
        "0",
        "-1",
        "9223372036854775808",
    ] {
        assert!(
            decode_preview_request(&request.replace("\"id\":1", &format!("\"id\":{id}"))).is_err()
        );
    }
    for broken in [
        request.replace("\"id\":1", "\"id\":1,\"\\u0069d\":1"),
        request.replace("\"method\":", "\"extra\":null,\"method\":"),
        request.replace("\"link\":", "\"link\":\"x\",\"link\":"),
        request.replace("group.preview_join_by_link", "group.create"),
    ] {
        assert!(decode_preview_request(&broken).is_err());
    }
    let response = json!({"jsonrpc":"2.0","id":1,"result":unavailable()}).to_string();
    assert!(decode_preview_response(&response).is_ok());
    assert!(
        decode_preview_response(&response.replace(
            "\"result\":",
            &format!("\"result\":{}", " ".repeat(MAX_PREVIEW_BYTES))
        ))
        .is_err()
    );
    for broken in [
        response.replace("\"id\":1", "\"id\":1e0"),
        response.replace("\"result\":", "\"error\":null,\"result\":"),
        response.replace("\"about\":null", "\"about\":null,\"about\":null"),
    ] {
        assert!(decode_preview_response(&broken).is_err());
    }
    assert!(
        decode_preview_response(&format!(
            "{}{}",
            " ".repeat(MAX_PREVIEW_FRAME_BYTES - response.len()),
            response
        ))
        .is_ok()
    );
    assert!(
        decode_preview_response(&format!(
            "{}{}",
            " ".repeat(MAX_PREVIEW_FRAME_BYTES + 1 - response.len()),
            response
        ))
        .is_err()
    );
    let response = json!({"jsonrpc":"2.0","id":1,"error":refusal()}).to_string();
    assert!(match_refusal_response(&response).is_some());
    assert!(match_refusal_response(&response.replace("\"id\":1", "\"id\":1.0")).is_none());
}
#[test]
fn max_preview_and_terminal_request_require_their_own_dialect() {
    let input=json!({"account_id":"synthetic","link":"https://max.ru/join/Synthetic"});
    assert!(decode_preview_params(&input.to_string()).is_ok());
    assert!(invite_hash(input["link"].as_str().unwrap()).is_err());
    let mut observation=preview();
    observation["kind"]=json!("broadcast");
    observation["chat_id"]=json!("-42");
    assert!(decode_preview_result(&observation.to_string()).is_ok());
    let pending=json!({"chat_id":"-42","pending":true}).to_string();
    assert!(decode_max_result(&pending).unwrap().pending);
    assert!(decode_profile_result(&pending).is_err());
    assert!(decode_max_result(r#"{"chat_id":"-42","pending":true,"pending":false}"#).is_err());
    let mut caps=Capabilities::new();
    caps.enable("chat.get");
    caps.enable("group.join_by_link.preview");
    caps.enable_with("group.join_by_link",&json!({"review_profile":2}));
    let methods=["chats.get","group.preview_join_by_link","group.join_by_link"];
    assert!(declarations_supported_for("1.17.0","1.17.0",&caps,&methods,"max"));
    assert!(!declarations_supported_for("1.17.0","1.16.0",&caps,&methods,"max"));
    assert!(!declarations_supported("1.17.0","1.17.0",&caps,&methods));
}
#[test]
fn api110_arithmetic_and_literal_bool_without_changing_old_flags() {
    assert_eq!(API_VERSION, "1.17.0");
    assert_eq!(METHODS.len(), 133);
    assert_eq!(
        METHODS
            .iter()
            .filter(|m| m.direction == CallDirection::CoreToPlugin)
            .count(),
        130
    );
    let row = method("group.preview_join_by_link").unwrap();
    assert_eq!(
        (row.timeout_seconds, row.progress, row.capability),
        (60, false, Some("group.join_by_link.preview"))
    );
    let methods = [
        "chats.get",
        "group.join_by_link",
        "group.preview_join_by_link",
    ];
    let mut caps = Capabilities::new();
    for key in [
        "chat.get",
        "group.join_by_link",
        "group.join_by_link.preview",
    ] {
        caps.enable(key);
    }
    assert!(declarations_supported("1.10.0", "1.10.0", &caps, &methods));
    for old in ["1.9.0", "2.10.0", "1.010.0", "unknown"] {
        assert!(!declarations_supported(old, "1.10.0", &caps, &methods));
        assert!(!declarations_supported("1.10.0", old, &caps, &methods));
    }
    for key in [
        "chat.get",
        "group.join_by_link",
        "group.join_by_link.preview",
    ] {
        for value in [
            Value::Null,
            json!(false),
            json!(1),
            json!("true"),
            json!([]),
            json!({}),
            json!({"on":true}),
        ] {
            let mut wrong = caps.clone();
            wrong.0.insert(
                key.into(),
                serde_json::from_value::<Flag>(value.clone()).unwrap_or(Flag::Bool(false)),
            );
            assert!(!declarations_supported(
                "1.10.0", "1.10.0", &wrong, &methods
            ));
            let mut declared = Capabilities::new();
            declared.enable_with("group.join_by_link.preview", &value);
            assert!(!declared.has("group.join_by_link.preview"));
            assert_eq!(
                declared.get("group.join_by_link.preview"),
                Some(&Flag::Bool(false))
            );
        }
    }
    caps.enable_with("group.join_by_link.preview", &true);
    assert!(caps.has("group.join_by_link.preview"));
    caps.enable_with("group.join_by_link", &json!({}));
    assert!(caps.has("group.join_by_link"));
    assert!(!declarations_supported(
        "1.10.0",
        "1.10.0",
        &caps,
        &methods[..2]
    ));
}
