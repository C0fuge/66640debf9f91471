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
        let c = self
            .call(
                "choices",
                "readGroupCreateChoices",
                json!({"accountId":"owner"}),
            )
            .await;
        assert_eq!(c["ok"], true, "{c}");
        let p=self.call("review","reviewGroupCreate",json!({"accountId":"owner","choiceContext":c["value"]["choiceContext"],"userId":"2","title":"Synthetic"})).await;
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
            _ => panic!("unknown synthetic exit"),
        }
        let result = bounded(self.server).await.unwrap();
        if how == "malformed" {
            assert!(result.is_err());
        } else {
            assert!(result.is_ok());
        }
        self.operations
    }
}
async fn no_created(f: &Fixture) {
    assert!(
        f.app
            .core
            .ingest()
            .with_ingest(
                |ing| ch_db::get_conversation(ing.db().conn(), "owner", "-42")
                    .unwrap()
                    .is_none()
            )
            .await
            .unwrap()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn known_socket_loss_vetoes_late_create_ack_refusal_and_targeted_read_adoption() {
    // Close/EOF plus every explicit dispatch exit branch shares the Drop veto.
    for (mode, exit, release) in [
        ("hold", "close", "ack"),
        ("hold", "close", "valid"),
        ("hold", "eof", "ack"),
        ("hold", "malformed", "ack"),
        ("hold", "duplicate", "ack"),
        ("hold", "events_closed", "ack"),
        ("hold_get", "close", "created_get"),
        ("hold_get", "malformed", "created_get"),
    ] {
        let f = Fixture::new(mode).await;
        let mut session = Session::new(&f, None).await;
        let review = session.review().await;
        session
            .send(
                "create",
                "createGroup",
                json!({"accountId":"owner","context":review["context"]}),
            )
            .await;
        let phase = if mode == "hold_get" {
            "chats.get"
        } else {
            "group.create"
        };
        until(|| f.count(phase) == 1).await;
        let operations = session.exit(exit).await;
        until(|| f.status() == "unknown").await;
        assert_eq!(
            f.app.chat_flags.slots.available_permits(),
            3,
            "{mode}/{exit}"
        );
        assert!(f.app.chat_flags.state().accounts.contains("owner"));
        if mode == "hold_get" {
            assert!(
                crate::actions::thread_lock(&f.app.action_locks, "owner", "-42", None).is_err()
            );
        }
        assert_eq!(
            f.call("readGroupCreateChoices", json!({"accountId":"owner"}))
                .await["ok"],
            false
        );
        no_created(&f).await;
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
        assert_eq!(f.create(&review).await["ok"], false);
        assert_eq!(f.count("group.create"), 1);
        no_created(&f).await;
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
            "createGroup",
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
    assert!(crate::actions::thread_lock(&f.app.action_locks, "owner", "-42", None).is_err());
    f.app.core.host().restart_plugin("fixture").await.unwrap();
    bounded(removing).await.unwrap().unwrap();
    bounded(operations.drain()).await;
    until(|| f.app.chat_flags.slots.available_permits() == 4).await;
    assert_eq!(f.status(), "unknown");
    no_created(&f).await;
    f.no_messages().await;
    f.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn connection_loss_before_queued_request_admission_cannot_admit_or_send_creation() {
    let f = Fixture::new("valid").await;
    let p = f.review().await;
    let gate = Gate {
        method: "createGroup",
        entered: Arc::new(Notify::new()),
        release: Arc::new(Notify::new()),
    };
    let mut session = Session::new(&f, Some(gate.clone())).await;
    session
        .send(
            "create",
            "createGroup",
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
    assert!(f.app.chat_flags.state().creation_receipts.is_empty());
    assert_eq!(f.count("group.create"), 0);
    gate.release.notify_one();
    bounded(operations.drain()).await;
    assert!(f.app.chat_flags.state().creation_receipts.is_empty());
    assert_eq!(f.count("group.create"), 0);
    assert_eq!(f.app.chat_flags.slots.available_permits(), 4);
    no_created(&f).await;
    f.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn disconnected_review_has_no_submit_authority_and_failed_pure_open_preserves_ack() {
    let f = Fixture::new("valid").await;
    let mut session = Session::new(&f, None).await;
    let p = session.review().await;
    bounded(session.exit("close").await.drain()).await;
    assert_eq!(f.create(&p).await["ok"], false);
    assert_eq!(f.count("group.create"), 0);
    let p = f.review().await;
    let acknowledged = f.create(&p).await;
    assert_eq!(acknowledged["ok"], true);
    let gate = Gate {
        method: "openCreatedGroup",
        entered: Arc::new(Notify::new()),
        release: Arc::new(Notify::new()),
    };
    let mut session = Session::new(&f, Some(gate.clone())).await;
    session
        .send(
            "open",
            "openCreatedGroup",
            json!({"accountId":"owner","openContext":acknowledged["value"]["openContext"]}),
        )
        .await;
    bounded(gate.entered.notified()).await;
    let operations = session.exit("close").await;
    gate.release.notify_one();
    bounded(operations.drain()).await;
    assert_eq!(f.status(), "acknowledged");
    assert_eq!(f.open(&acknowledged).await["ok"], true);
    assert_eq!(f.count("group.create"), 1);
    assert_eq!(f.count("chats.get"), 1);
    f.no_messages().await;
    f.stop().await;
}
