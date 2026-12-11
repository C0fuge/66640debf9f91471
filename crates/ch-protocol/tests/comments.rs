use ch_protocol::{
    comments,
    methods::{MessagesSendParams, RepliesListResult},
};
use serde_json::{Value, json};

#[test]
fn optional_review_round_trips_without_changing_legacy_parameters() {
    let ordinary = json!({"account_id":"a","chat_id":"channel","text":"raw text","comment_to":null,"future":true});
    let plain: MessagesSendParams = serde_json::from_value(ordinary).unwrap();
    assert_eq!(
        serde_json::to_value(plain).unwrap(),
        json!({"account_id":"a","chat_id":"channel","text":"raw text"})
    );

    let reviewed = json!({"account_id":"a","chat_id":"channel","text":"raw text","comment_to":"post",
        "comment_review":{"thread_chat_id":"discussion","root_message_id":"root"}});
    assert!(comments::validate_send_params(&reviewed.to_string()).is_ok());
    let decoded: MessagesSendParams = serde_json::from_value(reviewed.clone()).unwrap();
    assert_eq!(
        decoded.comment_review.as_ref().unwrap().thread_chat_id,
        "discussion"
    );
    assert_eq!(serde_json::to_value(decoded).unwrap(), reviewed);

    for bad in [
        Value::Null,
        json!({}),
        json!({"thread_chat_id":"d","root_message_id":"","future":true}),
        json!({"thread_chat_id":"d","root_message_id":"😀".repeat(65)}),
    ] {
        let mut malformed = reviewed.clone();
        malformed["comment_review"] = bad;
        assert!(comments::validate_send_params(&malformed.to_string()).is_err());
        assert!(serde_json::from_value::<MessagesSendParams>(malformed).is_err());
    }
    let mut unpaired = reviewed;
    for bad in [Value::Null, json!(""), json!("😀".repeat(65))] {
        unpaired["comment_to"] = bad;
        assert!(comments::validate_send_params(&unpaired.to_string()).is_err());
        assert!(serde_json::from_value::<MessagesSendParams>(unpaired.clone()).is_err());
    }
    unpaired.as_object_mut().unwrap().remove("comment_to");
    assert!(comments::validate_send_params(&unpaired.to_string()).is_err());
    assert!(serde_json::from_value::<MessagesSendParams>(unpaired).is_err());
}

#[test]
fn reviewed_root_preserves_ordinary_nullable_peer_and_rejects_duplicate_original_ancestry() {
    let old = r#"{"messages":[],"thread_chat_id":null,"next_cursor":null}"#;
    assert!(comments::validate_replies_list_result(old).is_ok());
    let page: RepliesListResult = serde_json::from_str(old).unwrap();
    assert_eq!(serde_json::to_value(page).unwrap(), json!({"messages":[]}));
    let valid = r#"{"messages":[],"thread_chat_id":"discussion","thread_root_message_id":"root"}"#;
    assert!(comments::validate_replies_list_result(valid).is_ok());
    let page: RepliesListResult = serde_json::from_str(valid).unwrap();
    assert_eq!(serde_json::to_string(&page).unwrap(), valid);
    for bad in [
        r#"{"messages":[],"thread_root_message_id":"root"}"#,
        r#"{"messages":[],"thread_chat_id":null,"thread_root_message_id":"root"}"#,
        r#"{"messages":[],"thread_chat_id":"","thread_root_message_id":"root"}"#,
        r#"{"messages":[],"thread_chat_id":"discussion","thread_root_message_id":null}"#,
        r#"{"messages":[],"thread_chat_id":"discussion","thread_\u0063hat_id":"foreign","thread_root_message_id":"root"}"#,
        r#"{"messages":[],"thread_chat_id":"discussion","thread_root_message_id":"root","thread_root_message_\u0069d":"foreign"}"#,
    ] {
        assert!(
            comments::validate_replies_list_result(bad).is_err(),
            "{bad}"
        );
        assert!(
            serde_json::from_str::<RepliesListResult>(bad).is_err(),
            "{bad}"
        );
    }
    let envelope = format!(r#"{{"jsonrpc":"2.0","id":1,"result":{valid}}}"#);
    assert!(comments::validate_replies_list_response(&envelope).is_ok());
    let hidden = format!(r#"{{"jsonrpc":"2.0","id":1,"result":{valid},"res\u0075lt":{old}}}"#);
    assert!(comments::validate_replies_list_response(&hidden).is_err());
    let legacy = format!(r#"{{"jsonrpc":"2.0","id":1,"result":{old}}}"#);
    assert!(comments::validate_replies_list_response(&legacy).is_ok());
}
