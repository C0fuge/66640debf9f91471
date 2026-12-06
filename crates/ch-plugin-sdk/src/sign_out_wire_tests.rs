use super::*;
use crate::transport::Out;
use serde_json::json;
fn params() -> Value {
    json!({"account_id":"synthetic","review":{"proof_id":"a".repeat(64),"read_id":41}})
}
fn call(method: &str, params: Value, id: i64) -> Call<Value> {
    let (tx, _rx) = mpsc::unbounded_channel();
    let host = Host(Arc::new(Shared::new(tx, Default::default())));
    Call {
        params,
        id: RequestId::Number(id),
        method: method.into(),
        host,
        account: None,
        token: CancellationToken::new(),
        reset: Arc::new(Notify::new()),
    }
}
fn caps() -> Capabilities {
    let mut caps = Capabilities::new();
    caps.enable("sign_out.preview");
    caps.enable_with("sign_out",&json!({"review_profile":1,"scope":"current_authorization","local_suspend":"disable_cleanup_on_ack","future_auth_token":"discard"}));
    caps
}
async fn frame(rx: &mut mpsc::UnboundedReceiver<Out>) -> Value {
    match rx.recv().await.unwrap() {
        Out::Frame(bytes) => serde_json::from_slice(&bytes).unwrap(),
        Out::Close(_) => panic!("unexpected close"),
    }
}
fn init(api: &str) -> ch_protocol::methods::InitializeParams {
    serde_json::from_value(json!({"api_version":api,"core_version":"synthetic","plugin_dir":"/synthetic/missing","locale":"en-US","log_level":"error"})).unwrap()
}
#[tokio::test]
async fn actual_frames_deny_all_original_duplicate_ancestors_before_projection() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let def = Arc::new(PluginBuilder::new());
    let ctx = Arc::new(Ctx {
        host: Host(Arc::new(Shared::new(tx, def.caps.clone()))),
        def,
        tasks: Tasks::default(),
    });
    let mut initialized = true;
    let mut done = None;
    let raw =
        json!({"jsonrpc":"2.0","id":42,"method":"account.sign_out","params":params()}).to_string();
    for bad in [
        raw.replace("\"params\":", "\"params\":{},\"params\":"),
        raw.replace("\"method\":", "\"method\":\"ping\",\"method\":"),
        raw.replace("\"review\":", "\"review\":null,\"review\":"),
        raw.replace("\"read_id\":41", "\"read_id\":4.1e1"),
        raw.replace("\"id\":42", "\"id\":true"),
        raw.replace("\"read_id\":41", "\"read_id\":41,\"read_\\u0069d\":41"),
    ] {
        assert_ne!(bad, raw);
        ctx.handle_frame(bad.as_bytes(), &mut initialized, &mut done);
        assert_eq!(
            frame(&mut rx).await["error"]["data"]["code"],
            "INVALID_PARAMS"
        );
    }
    let read=json!({"jsonrpc":"2.0","id":41,"method":"account.preview_sign_out","params":{"account_id":"synthetic"}}).to_string();
    for bad in [
        read.replace("\"params\":", "\"params\":{},\"params\":"),
        read.replace("\"account_id\":\"synthetic\"", "\"account_id\":null"),
        read.replace("\"id\":41", "\"id\":9223372036854775808"),
    ] {
        assert_ne!(bad, read);
        ctx.handle_frame(bad.as_bytes(), &mut initialized, &mut done);
        assert_eq!(
            frame(&mut rx).await["error"]["data"]["code"],
            "INVALID_PARAMS"
        );
    }
    assert!(crate::transport::check_sign_out_frame(br#"{"jsonrpc":"2.0","id":"legacy","method":"account.sign_out","params":{"account_id":"a","future":1,"future":2}}"#).is_ok());
}
#[tokio::test]
async fn actual_registered_final_checks_ack_before_empty_and_legacy_default_remains_valid() {
    let ack = json!({"sign_out":{"version":1,"proof_id":"a".repeat(64),"read_id":41}}).to_string();
    for (index, body) in [
        ack.clone(),
        "{}".into(),
        "null".into(),
        r#"{"sign_out":null}"#.into(),
        ack.replace("\"read_id\":41", "\"read_id\":42"),
        ack.replace("\"sign_out\":", "\"sign_out\":null,\"sign_out\":"),
        ack.replace("\"read_id\":41", "\"read_id\":41,\"read_\\u0069d\":41"),
    ]
    .into_iter()
    .enumerate()
    {
        let builder = PluginBuilder::new().method("account.sign_out", move |_: Call<Value>| {
            let raw = serde_json::value::RawValue::from_string(body.clone()).unwrap();
            async move { Ok(raw) }
        });
        assert_eq!(
            builder.handlers["account.sign_out"](call("account.sign_out", params(), 42))
                .await
                .is_ok(),
            index == 0,
            "ACKcase{index}"
        );
    }
    let legacy = json!({"account_id":"synthetic","future":{"value":true}});
    let typed = PluginBuilder::new().method(
        "account.sign_out",
        |_: Call<ch_protocol::methods::AccountSignOutParams>| async {
            Ok(ch_protocol::methods::AccountSignOutResult::default())
        },
    );
    assert_eq!(
        typed.handlers["account.sign_out"](call("account.sign_out", legacy.clone(), 42))
            .await
            .unwrap(),
        json!({})
    );
    assert!(
        typed.handlers["account.sign_out"](call("account.sign_out", params(), 42))
            .await
            .is_err()
    );
    for (body, expected) in [
        ("null", Some(json!({}))),
        ("{}", Some(json!({}))),
        (r#"{"sign_out":null}"#, Some(json!({"sign_out":null}))),
        (r#"{"sign_out":{}}"#, None),
        (r#"{"sign_out":null,"sign_\u006fut":null}"#, None),
    ] {
        let raw = PluginBuilder::new().method("account.sign_out", move |_: Call<Value>| {
            let raw = serde_json::value::RawValue::from_string(body.into()).unwrap();
            async move { Ok(raw) }
        });
        let result =
            raw.handlers["account.sign_out"](call("account.sign_out", legacy.clone(), 42)).await;
        if let Some(expected) = expected {
            assert_eq!(result.unwrap(), expected);
        } else {
            assert!(result.is_err());
        }
    }
}
#[tokio::test]
async fn actual_preview_checks_required_null_original_self_and_read_id() {
    let off = json!({"version":1,"can_sign_out":false,"self":null,"proof_id":null,"read_id":null});
    let on = json!({"version":1,"can_sign_out":true,"self":{"user_id":"7","display_name":"Synthetic original"},"proof_id":"a".repeat(64),"read_id":41});
    let mut missing = off.clone();
    missing.as_object_mut().unwrap().remove("self");
    let mut wrong = on.clone();
    wrong["read_id"] = json!(42);
    let mut malformed = on.clone();
    malformed["self"]["user_id"] = json!("07");
    let mut extra = off.clone();
    extra["self"] = on["self"].clone();
    for (body, valid) in [
        (off.to_string(), true),
        (on.to_string(), true),
        (missing.to_string(), false),
        (wrong.to_string(), false),
        (malformed.to_string(), false),
        (extra.to_string(), false),
        (
            on.to_string()
                .replace("\"self\":", "\"self\":null,\"self\":"),
            false,
        ),
    ] {
        let builder = PluginBuilder::new().method(
            "account.preview_sign_out",
            move |_: Call<ch_protocol::methods::AccountPreviewSignOutParams>| {
                let raw = serde_json::value::RawValue::from_string(body.clone()).unwrap();
                async move { Ok(raw) }
            },
        );
        assert_eq!(
            builder.handlers["account.preview_sign_out"](call(
                "account.preview_sign_out",
                json!({"account_id":"synthetic"}),
                41
            ))
            .await
            .is_ok(),
            valid
        );
    }
}
#[tokio::test]
async fn actual_dispatch_requires_original_version_exact_caps_and_both_handlers() {
    let mut wrong_profile = caps();
    wrong_profile.enable_with("sign_out",&json!({"review_profile":1,"scope":"current_authorization","local_suspend":"disable_preserve","future_auth_token":"discard"}));
    for (api, capabilities, with_final, valid) in [
        ("1.16.0", caps(), true, true),
        ("1.15.0", caps(), true, false),
        ("01.16.0", caps(), true, false),
        ("1.16.0", Capabilities::new(), true, false),
        ("1.16.0", caps(), false, false),
        ("1.16.0", wrong_profile, true, false),
    ] {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let mut def=PluginBuilder::new().method("account.preview_sign_out",|_:Call<Value>|async{Ok(json!({"version":1,"can_sign_out":false,"self":null,"proof_id":null,"read_id":null}))});
        if with_final {
            def = def.method("account.sign_out", |_: Call<Value>| async { Ok(json!({})) });
        }
        def.caps = capabilities;
        let def = Arc::new(def);
        let host = Host(Arc::new(Shared::new(tx, def.caps.clone())));
        let ctx = Arc::new(Ctx {
            def,
            host,
            tasks: Tasks::default(),
        });
        ctx.initialize(serde_json::to_value(init(api)).unwrap())
            .unwrap();
        ctx.call(
            RequestId::Number(41),
            "account.preview_sign_out".into(),
            json!({"account_id":"synthetic"}),
        );
        assert_eq!(
            frame(&mut rx).await["error"]["data"]["code"],
            if valid {
                "UNKNOWN_ACCOUNT"
            } else {
                "NOT_SUPPORTED"
            }
        );
    }
}
#[tokio::test]
async fn actual_outgoing_cleanup_uses_original_syntax_support_and_single_snapshot() {
    let payload = json!({"account_id":"synthetic","key":"api_hash","sign_out":{"proof_id":"a".repeat(64),"read_id":41,"final_id":42}});
    for api in [None, Some("1.15.0")] {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let shared = Arc::new(Shared::new(tx, caps()));
        if let Some(api) = api {
            shared.init.set(init(api)).unwrap();
        }
        let result = Host(shared)
            .request::<_, ch_protocol::methods::Empty>("secrets.delete", &payload)
            .await;
        assert!(result.is_err());
        assert!(rx.try_recv().is_err());
    }
    let (tx, mut rx) = mpsc::unbounded_channel();
    let shared = Arc::new(Shared::new(tx, caps()));
    shared.init.set(init("1.16.0")).unwrap();
    #[derive(Clone)]
    struct Once {
        count: Arc<AtomicUsize>,
        value: Value,
    }
    impl serde::Serialize for Once {
        fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
            assert_eq!(
                self.count.fetch_add(1, Ordering::SeqCst),
                0,
                "callback params serialized only once"
            );
            self.value.serialize(s)
        }
    }
    let count = Arc::new(AtomicUsize::new(0));
    let original = Once {
        count: count.clone(),
        value: payload.clone(),
    };
    let host = Host(shared.clone());
    let pending = tokio::spawn(async move {
        host.request::<_, ch_protocol::methods::Empty>("secrets.delete", &original)
            .await
    });
    let sent = frame(&mut rx).await;
    assert_eq!(sent["params"], payload);
    assert_eq!(count.load(Ordering::SeqCst), 1);
    assert!(ch_protocol::sign_out::decode_callback_request(&sent.to_string()).is_ok());
    let id: RequestId = serde_json::from_value(sent["id"].clone()).unwrap();
    shared.complete(&id, Ok(json!({})));
    assert!(pending.await.unwrap().is_ok());
    assert!(rx.try_recv().is_err());
    // This only validates syntax/emission. No runtime deletion grant is constructed.
}
#[tokio::test]
async fn outgoing_invalid_cleanup_refuses_without_rpc_and_legacy_callback_stays_broad() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let shared = Arc::new(Shared::new(tx, caps()));
    shared.init.set(init("1.16.0")).unwrap();
    let host = Host(shared.clone());
    for bad in [
        json!({"account_id":"a","key":"api_hash","sign_out":null}),
        json!({"account_id":"a","key":"foreign","sign_out":{"proof_id":"a".repeat(64),"read_id":41,"final_id":42}}),
    ] {
        assert!(
            host.request::<_, ch_protocol::methods::Empty>("secrets.delete", &bad)
                .await
                .is_err()
        );
        assert!(rx.try_recv().is_err());
    }
    let mut invalid:ch_protocol::sign_out::SignOutSecretsDeleteParams=serde_json::from_value(json!({"account_id":"a","key":"api_hash","sign_out":{"proof_id":"a".repeat(64),"read_id":41,"final_id":42}})).unwrap();
    invalid.sign_out.final_id = 0;
    assert!(
        host.request::<_, ch_protocol::methods::Empty>("secrets.delete", &invalid)
            .await
            .is_err()
    );
    assert!(rx.try_recv().is_err());
    let legacy = Host(shared.clone());
    let pending = tokio::spawn(async move {
        legacy
            .request::<_, ch_protocol::methods::Empty>(
                "secrets.delete",
                &json!({"account_id":"a","key":"future-key","extra":true}),
            )
            .await
    });
    let sent = frame(&mut rx).await;
    assert_eq!(
        sent["params"],
        json!({"account_id":"a","key":"future-key","extra":true})
    );
    let id = serde_json::from_value(sent["id"].clone()).unwrap();
    shared.complete(&id, Ok(json!({})));
    assert!(pending.await.unwrap().is_ok());
}
