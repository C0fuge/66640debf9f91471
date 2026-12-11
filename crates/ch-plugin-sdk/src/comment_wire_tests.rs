use super::*;
use ch_protocol::methods::{MessagesSendParams, RepliesListResult};
use serde_json::{json, value::RawValue};

fn call(method: &str, params: Value) -> Call<Value> {
    let (sender, _) = mpsc::unbounded_channel();
    Call {
        params,
        id: RequestId::Number(42),
        method: method.into(),
        host: Host(Arc::new(Shared::new(sender, Default::default()))),
        account: None,
        token: CancellationToken::new(),
        reset: Arc::new(Notify::new()),
    }
}

#[tokio::test]
async fn reviewed_send_admission_and_typed_dispatch_preserve_legacy() {
    let ordinary = json!({"account_id":"a","chat_id":"channel","text":"literal","comment_to":null});
    let reviewed = json!({"account_id":"a","chat_id":"channel","text":"literal","comment_to":"post",
        "comment_review":{"thread_chat_id":"discussion","root_message_id":"root"}});
    let raw =
        json!({"jsonrpc":"2.0","id":42,"method":"messages.send","params":reviewed}).to_string();
    assert!(crate::transport::check_comment_review_frame(raw.as_bytes()).is_ok());
    for malformed in [
        raw.replace("\"params\":", "\"params\":{},\"para\\u006ds\":"),
        raw.replace(
            "\"comment_review\":",
            "\"comment_review\":null,\"comment_\\u0072eview\":",
        ),
        raw.replace(
            "\"root_message_id\":",
            "\"root_message_id\":\"foreign\",\"root_message_\\u0069d\":",
        ),
        raw.replace("\"comment_to\":\"post\"", "\"comment_to\":null"),
    ] {
        assert_ne!(malformed, raw);
        assert!(crate::transport::check_comment_review_frame(malformed.as_bytes()).is_err());
    }
    let legacy = br#"{"jsonrpc":"2.0","id":"legacy","method":"messages.send","params":{"account_id":"a","chat_id":"c","text":"x","comment_to":null,"future":1,"future":2}}"#;
    assert!(crate::transport::check_comment_review_frame(legacy).is_ok());

    let builder =
        PluginBuilder::new().method("messages.send", |c: Call<MessagesSendParams>| async move {
            Ok(json!({"root":c.params.comment_review.map(|review| review.root_message_id)}))
        });
    let handle = &builder.handlers["messages.send"];
    assert_eq!(
        handle(call("messages.send", ordinary)).await.unwrap(),
        json!({"root":null})
    );
    assert_eq!(
        handle(call("messages.send", reviewed.clone()))
            .await
            .unwrap(),
        json!({"root":"root"})
    );
    let mut invalid = reviewed;
    invalid["comment_to"] = Value::Null;
    assert!(handle(call("messages.send", invalid)).await.is_err());
}

#[tokio::test]
async fn replies_handler_preserves_ordinary_results_and_validates_new_original_pair() {
    let builder = PluginBuilder::new().method("replies.list", |_: Call<Value>| async {
        Ok(RepliesListResult::default())
    });
    assert_eq!(
        builder.handlers["replies.list"](call("replies.list", json!({})))
            .await
            .unwrap(),
        json!({"messages":[]})
    );
    for (body, expected) in [
        ("null", Some(json!({}))),
        (
            r#"{"messages":[],"thread_chat_id":null}"#,
            Some(json!({"messages":[],"thread_chat_id":null})),
        ),
        (
            r#"{"messages":[],"thread_chat_id":"d","thread_root_message_id":"r"}"#,
            Some(json!({"messages":[],"thread_chat_id":"d","thread_root_message_id":"r"})),
        ),
        (r#"{"messages":[],"thread_root_message_id":"r"}"#, None),
        (
            r#"{"messages":[],"thread_chat_id":"d","thread_root_message_id":null}"#,
            None,
        ),
        (
            r#"{"messages":[],"thread_chat_id":"d","thread_root_message_id":null,"thread_root_message_\u0069d":"r"}"#,
            None,
        ),
    ] {
        let builder = PluginBuilder::new()
            .method("replies.list", move |_: Call<Value>| async move {
                Ok(RawValue::from_string(body.to_owned()).unwrap())
            });
        let result = builder.handlers["replies.list"](call("replies.list", json!({}))).await;
        match expected {
            Some(value) => assert_eq!(result.unwrap(), value, "{body}"),
            None => assert!(result.is_err(), "{body}"),
        }
    }
}
