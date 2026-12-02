//! Real isolated App/Core + raw subprocess through the exact production socket
//! dispatch source. These sources run only in the coherent cloud verification.
use super::*;
use crate::development_transport::{Operations, dispatch_frames};
use futures_util::{SinkExt, StreamExt};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::{Notify, broadcast},
};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, tungstenite::Message};

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;
type ServerResult = std::result::Result<(), Box<dyn std::error::Error + Send + Sync>>;
#[derive(Clone)]
struct Gate {
    method: &'static str,
    entered: Arc<Notify>,
    release: Arc<Notify>,
}
struct Session {
    client: Option<Socket>,
    server: tokio::task::JoinHandle<ServerResult>,
    events: Option<broadcast::Sender<crate::Invalidation>>,
    operations: Operations,
}
impl Session {
    async fn new(f: &Fixture, gate: Option<Gate>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (events, receiver) = broadcast::channel(16);
        let operations = Operations::new();
        let running = operations.clone();
        let app = f.app.clone();
        let server = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.unwrap();
            let ws = tokio_tungstenite::accept_async(socket).await.unwrap();
            // Same dispatch_frames and same trusted entry point as serve().
            dispatch_frames(ws, receiver, running, move |request, caller| {
                let app = app.clone();
                let gate = gate.clone();
                async move {
                    if let Some(gate) = gate
                        && request["method"] == gate.method
                    {
                        gate.entered.notify_one();
                        gate.release.notified().await;
                    }
                    app.request_with_creation_liveness(request, caller).await
                }
            })
            .await
        });
        let (client, _) = tokio_tungstenite::connect_async(format!("ws://{address}"))
            .await
            .unwrap();
        Self {
            client: Some(client),
            server,
            events: Some(events),
            operations,
        }
    }
    async fn send(&mut self, id: &str, method: &str, params: Value) {
        self.client
            .as_mut()
            .unwrap()
            .send(Message::text(
                json!({"id":id,"request":{"method":method,"params":params}}).to_string(),
            ))
            .await
            .unwrap();
    }
    async fn call(&mut self, id: &str, method: &str, params: Value) -> Value {
        self.send(id, method, params).await;
        bounded(async {
            loop {
                let frame = self.client.as_mut().unwrap().next().await.unwrap().unwrap();
                if let Message::Text(raw) = frame {
                    let frame: Value = serde_json::from_str(&raw).unwrap();
                    if frame["id"] == id {
                        return frame["reply"].clone();
                    }
                }
            }
        })
        .await
    }
    async fn review(&mut self) -> Value {
        let p = self
            .call(
                "review",
                "reviewGroupJoin",
                json!({"accountId":"owner","link":"https://t.me/+SyntheticPrivateBearer"}),
            )
            .await;
        assert_eq!(p["ok"], true, "{p}");
        p["value"].clone()
    }
    async fn exit(mut self, how: &str) -> Operations {
        match how {
            "close" => self.client.as_mut().unwrap().close(None).await.unwrap(),
            "eof" => drop(self.client.take()),
            "malformed" => self
                .client
                .as_mut()
                .unwrap()
                .send(Message::text("{"))
                .await
                .unwrap(),
            "duplicate" => self.send("create", "inventory", json!({})).await,
            "events_closed" => drop(self.events.take()),
            "dispatcher_drop"=>self.server.abort(),
            "raw"=>self.client.as_mut().unwrap().send(Message::Binary(vec![1,2,3].into())).await.unwrap(),
            "invalid_closed"=>self.client.as_mut().unwrap().send(Message::text(r#"{"id":"bad","request":{"method":"reviewGroupJoin","params":{"accountId":"owner","link":"https://t.me/+SyntheticPrivateBearer","link":"https://t.me/+Other"}}}"#)).await.unwrap(),
            _ => panic!("unknown synthetic exit"),
        }
        let result = bounded(self.server).await;
        if how == "dispatcher_drop" {
            assert!(result.unwrap_err().is_cancelled());
        } else if matches!(how, "malformed" | "invalid_closed") {
            assert!(result.unwrap().is_err());
        } else {
            assert!(result.unwrap().is_ok());
        }
        self.operations
    }
}
async fn no_joined_row(f: &Fixture) {
    assert!(
        f.app
            .core
            .ingest()
            .with_ingest(
                |ing| ch_db::get_conversation(ing.db().conn(), "owner", "-1000000000042")
                    .unwrap()
                    .is_none()
            )
            .await
            .unwrap()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn known_socket_loss_vetoes_late_join_ack_refusal_and_targeted_read_adoption() {
    // Close/EOF plus every explicit dispatch exit branch shares the Drop veto.
    for (mode, exit, release) in [
        ("hold", "close", "valid"),
        ("hold", "close", "refusal"),
        ("hold", "eof", "valid"),
        ("hold", "malformed", "valid"),
        ("hold", "duplicate", "valid"),
        ("hold", "events_closed", "valid"),
        ("hold", "dispatcher_drop", "valid"),
        ("hold", "raw", "valid"),
        ("hold", "invalid_closed", "valid"),
        ("hold_get", "close", "valid"),
        ("hold_get", "malformed", "valid"),
    ] {
        let f = Fixture::new(mode).await;
        let mut session = Session::new(&f, None).await;
        let review = session.review().await;
        session
            .send(
                "create",
                "joinGroupByLink",
                json!({"accountId":"owner","context":review["context"]}),
            )
            .await;
        let phase = if mode == "hold_get" {
            "chats.get"
        } else {
            "group.join_by_link"
        };
        until(|| f.count(phase) == 1).await;
        let operations = session.exit(exit).await;
        until(|| f.status() == "unknown").await;
        until(|| !f.app.chat_flags.state().invite_cleaner).await;
        assert!(f.app.chat_flags.state().join_reviews.is_empty());
        // Finishing idle-proof cleanup must not release the actual native job,
        // its original account/storage/thread guards, or its safe unknown receipt.
        assert_eq!(
            f.app.chat_flags.slots.available_permits(),
            3,
            "{mode}/{exit}"
        );
        assert!(f.app.chat_flags.state().accounts.contains("owner"));
        if mode == "hold_get" {
            assert!(
                crate::actions::thread_lock(&f.app.action_locks, "owner", "-1000000000042", None)
                    .is_err()
            );
        }
        assert_eq!(
            f.call(
                "reviewGroupJoin",
                json!({"accountId":"owner","link":"https://t.me/+SyntheticPrivateBearer"})
            )
            .await["ok"],
            false
        );
        no_joined_row(&f).await;
        let reads = f.count("chats.get");
        f.barrier(release).await;
        until(|| f.app.chat_flags.slots.available_permits() == 4).await;
        bounded(operations.drain()).await;
        assert_eq!(
            f.status(),
            "unknown",
            "a late ACK/refusal can never upgrade a lost caller"
        );
        assert_eq!(
            f.count("chats.get"),
            reads + 1,
            "only the explicit fixture release, no post-loss targeted read"
        );
        assert_eq!(f.join(&review).await["ok"], false);
        assert_eq!(f.count("group.join_by_link"), 1);
        no_joined_row(&f).await;
        f.no_messages().await;
        f.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn socket_loss_preserves_original_storage_binding_until_native_process_drain() {
    let f = Fixture::new("hold_get").await;
    let original = f
        .app
        .core
        .accounts()
        .storage_observation_for("owner")
        .await
        .unwrap();
    let mut session = Session::new(&f, None).await;
    let p = session.review().await;
    session
        .send(
            "create",
            "joinGroupByLink",
            json!({"accountId":"owner","context":p["context"]}),
        )
        .await;
    until(|| f.count("chats.get") == 1).await;
    let operations = session.exit("close").await;
    until(|| f.status() == "unknown").await;
    let core = f.app.core.clone();
    let removing = tokio::spawn(async move { core.accounts().remove("owner").await });
    bounded(original.revocation().cancelled()).await;
    assert!(
        !removing.is_finished(),
        "real original storage lease still belongs to Native drain"
    );
    assert_eq!(f.app.chat_flags.slots.available_permits(), 3);
    assert!(f.app.chat_flags.state().accounts.contains("owner"));
    assert!(
        crate::actions::thread_lock(&f.app.action_locks, "owner", "-1000000000042", None).is_err()
    );
    f.app.core.host().restart_plugin("fixture").await.unwrap();
    bounded(removing).await.unwrap().unwrap();
    bounded(operations.drain()).await;
    until(|| f.app.chat_flags.slots.available_permits() == 4).await;
    assert_eq!(f.status(), "unknown");
    no_joined_row(&f).await;
    f.no_messages().await;
    f.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn connection_loss_before_queued_request_admission_cannot_admit_or_send_join() {
    let f = Fixture::new("valid").await;
    let p = f.review().await;
    let gate = Gate {
        method: "joinGroupByLink",
        entered: Arc::new(Notify::new()),
        release: Arc::new(Notify::new()),
    };
    let mut session = Session::new(&f, Some(gate.clone())).await;
    session
        .send(
            "create",
            "joinGroupByLink",
            json!({"accountId":"owner","context":p["context"]}),
        )
        .await;
    bounded(gate.entered.notified()).await;
    let operations = session.exit("close").await;
    assert_eq!(
        operations.0.available_permits(),
        Operations::LIMIT as usize - 1,
        "queued owned operation was not aborted"
    );
    assert!(f.app.chat_flags.state().join_receipts.is_empty());
    assert_eq!(f.count("group.join_by_link"), 0);
    gate.release.notify_one();
    bounded(operations.drain()).await;
    assert!(f.app.chat_flags.state().join_receipts.is_empty());
    assert_eq!(f.count("group.join_by_link"), 0);
    assert_eq!(f.app.chat_flags.slots.available_permits(), 4);
    no_joined_row(&f).await;
    f.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn disconnected_review_has_no_submit_authority_and_failed_pure_open_preserves_ack() {
    let f = Fixture::new("valid").await;
    let mut session = Session::new(&f, None).await;
    let p = session.review().await;
    bounded(session.exit("close").await.drain()).await;
    // Socket caller loss alone clears the dormant secret before any Join/prune.
    until(|| f.app.chat_flags.state().join_reviews.is_empty()).await;
    until(|| !f.app.chat_flags.state().invite_cleaner).await;
    assert_eq!(f.join(&p).await["ok"], false);
    assert_eq!(f.count("group.join_by_link"), 0);
    let p = f.review().await;
    let acknowledged = f.join(&p).await;
    assert_eq!(acknowledged["ok"], true);
    let gate = Gate {
        method: "openJoinedGroup",
        entered: Arc::new(Notify::new()),
        release: Arc::new(Notify::new()),
    };
    let mut session = Session::new(&f, Some(gate.clone())).await;
    session
        .send(
            "open",
            "openJoinedGroup",
            json!({"accountId":"owner","openContext":acknowledged["value"]["openContext"]}),
        )
        .await;
    bounded(gate.entered.notified()).await;
    let operations = session.exit("close").await;
    gate.release.notify_one();
    bounded(operations.drain()).await;
    assert_eq!(f.status(), "acknowledged");
    assert_eq!(f.open(&acknowledged).await["ok"], true);
    assert_eq!(f.count("group.join_by_link"), 1);
    assert_eq!(f.count("chats.get"), 1);
    f.no_messages().await;
    f.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn queued_preview_loses_socket_authority_before_any_original_capture_or_native_read() {
    let f = Fixture::new("valid").await;
    let gate = Gate {
        method: "reviewGroupJoin",
        entered: Arc::new(Notify::new()),
        release: Arc::new(Notify::new()),
    };
    let mut session = Session::new(&f, Some(gate.clone())).await;
    session
        .send(
            "review",
            "reviewGroupJoin",
            json!({"accountId":"owner","link":"https://t.me/+SyntheticPrivateBearer"}),
        )
        .await;
    bounded(gate.entered.notified()).await;
    let operations = session.exit("close").await;
    assert_eq!(f.count("group.preview_join_by_link"), 0);
    assert!(f.app.chat_flags.state().join_reviews.is_empty());
    gate.release.notify_one();
    bounded(operations.drain()).await;
    assert_eq!(f.count("group.preview_join_by_link"), 0);
    assert!(f.app.chat_flags.state().join_reviews.is_empty());
    assert_eq!(f.app.chat_flags.slots.available_permits(), 4);
    f.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn three_closed_app_methods_and_required_nulls_cross_real_socket_and_every_open_is_local() {
    for mode in [
        "valid",
        "already",
        "unavailable",
        "unavailable_null",
        "unavailable_title",
        "unavailable_about",
        "refusal",
        "generic_error",
    ] {
        let f = Fixture::new(mode).await;
        let mut session = Session::new(&f, None).await;
        let review = session.review().await;
        closed(
            &review,
            &[
                "accountId",
                "context",
                "chatId",
                "title",
                "about",
                "kind",
                "state",
                "canJoin",
            ],
        );
        assert_eq!(review["accountId"], "owner");
        if review["canJoin"] == true {
            let final_result = session
                .call(
                    "join",
                    "joinGroupByLink",
                    json!({"accountId":"owner","context":review["context"]}),
                )
                .await;
            if mode == "refusal" {
                assert_eq!(
                    final_result,
                    json!({"ok":false,"error":{"code":"unavailable","message":"This action did not join the group.","retrySafe":false,"groupJoin":{"version":1,"outcome":"not_performed","basis":"not_dispatched","retrySafe":false}}})
                );
            } else if mode == "generic_error" {
                assert_eq!(final_result, unknown());
            } else {
                assert_eq!(final_result["ok"], true, "{final_result}");
                closed(&final_result["value"], &["thread", "openContext"]);
                closed(
                    &final_result["value"]["thread"],
                    &["accountId", "chatId", "topicId"],
                );
                assert!(final_result["value"]["thread"]["topicId"].is_null());
                for id in ["open-first", "open-next"] {
                    let opened=session.call(id,"openJoinedGroup",json!({"accountId":"owner","openContext":final_result["value"]["openContext"]})).await;
                    assert_eq!(opened["ok"], true, "{opened}");
                    closed(&opened["value"], &["thread"]);
                    assert_eq!(opened["value"]["thread"], final_result["value"]["thread"]);
                }
                assert_eq!(f.count("chats.get"), 1);
            }
            assert_eq!(f.count("group.join_by_link"), 1);
        } else {
            assert!(review["context"].is_null());
            assert_eq!(f.count("group.join_by_link"), 0);
        }
        let operations = session.exit("close").await;
        bounded(operations.drain()).await;
        f.no_messages().await;
        f.stop().await;
    }
}
