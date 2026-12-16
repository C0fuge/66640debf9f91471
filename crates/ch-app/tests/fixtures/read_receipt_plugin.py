"""Isolated receipt peer with an actual original-id acknowledgement."""
from datetime import datetime, timezone
import json
import os
import sys

mode = sys.argv[1]
pending = None
reads = 0
echo_id = "p-echo"


def write(frame):
    print(json.dumps({"jsonrpc": "2.0", **frame}), flush=True)


def emit_read(unread):
    original = pending["params"]
    write({"id": echo_id, "method": "read.inbox", "params": {
        "account_id": original["account_id"], "chat_id": original["chat_id"],
        "max_message_id": original["max_message_id"], "unread_count": unread,
    }})


def finish(result):
    global pending
    write({"id": pending["id"], "result": result})
    pending = None


for line in sys.stdin:
    frame = json.loads(line)
    method, request_id = frame.get("method"), frame.get("id")
    params = frame.get("params", {})
    if method == "initialize":
        write({"id": request_id, "result": {
            "api_version": "1.0.0", "plugin_version": "0.0.1",
            "capabilities": {"read_receipts": True},
        }})
    elif method in ("account.start", "account.stop", "ping", "shutdown"):
        write({"id": request_id, "result": {}})
        if method == "account.start":
            write({"method": "status", "params": {
                "account_id": params["account_id"], "state": "connected",
                "me": {"id": "1", "display_name": "Fixture owner"},
            }})
    elif method == "read.send_receipt":
        reads += 1
        with open(os.environ["CH_READ_TRACE"], "a", encoding="utf-8") as trace:
            trace.write(json.dumps(params) + "\n")
        if mode in {"good", "notification", "hold", "hold-positive", "hold-zero-final"} or mode.startswith("zero-then-"):
            pending = frame
            if mode in {"good", "notification"} or mode.startswith("zero-then-"):
                emit_read(0)
        elif mode == "overlap" and reads > 1:
            pending = frame
            emit_read(0)
        else:
            result = {} if mode == "no-event" else {"unexpected": True}
            write({"id": request_id, "result": result})
    elif method == "messages.fetch_recent":
        if mode in {"notification", "notification-unknown"} and params["chat_id"] in {"12", "13"}:
            write({"method": "messages.upsert", "params": {
                "account_id": params["account_id"], "live": True, "messages": [{
                    "id": params["chat_id"], "chat_id": "chat", "direction": "in",
                    "sent_at": datetime.now(timezone.utc).isoformat(),
                    "text": "synthetic incoming",
                }],
            }})
            write({"id": request_id, "result": {"messages": []}})
            continue
        assert pending is not None and params["account_id"] == pending["params"]["account_id"]
        assert params["limit"] == 1
        if params["chat_id"] == "fixture-release":
            emit_read(3 if mode == "hold-positive" else 0)
        else:
            assert params["chat_id"] == "fixture-final" and mode == "hold-zero-final"
            finish({})
        write({"id": request_id, "result": {"messages": []}})
    elif method == "messages.send" and mode in {"notification", "notification-unknown"}:
        with open(os.environ["CH_READ_TRACE"] + ".send", "a", encoding="utf-8") as trace:
            trace.write(json.dumps(params) + "\n")
        if mode == "notification-unknown":
            sent_at = datetime.now(timezone.utc).isoformat()
            write({"method": "messages.upsert", "params": {
                "account_id": params["account_id"], "messages": [
                    {"id": "14", "chat_id": params["chat_id"], "direction": "out", "sent_at": sent_at,
                     "text": "different text with the same client ID", "ext": {"max": {"client_id": params["client_id"]}}},
                    {"id": "15", "chat_id": params["chat_id"], "direction": "in", "sent_at": sent_at,
                     "text": "independent incoming"},
                ],
            }})
            write({"id": request_id, "error": {
                "code": -32006, "message": "Isolated network failure", "data": {"code": "NETWORK"},
            }})
        else:
            write({"id": request_id, "result": {"message": {
                "id": "14", "chat_id": params["chat_id"], "direction": "out",
                "sent_at": datetime.now(timezone.utc).isoformat(),
                "text": params["text"],
            }}})
    elif method is None and request_id == echo_id:
        assert pending is not None
        if mode == "overlap":
            assert frame["error"]["data"]["code"] == "UNAVAILABLE"
            write({"id": pending["id"], "error": frame["error"]})
            pending = None
            continue
        assert frame.get("result") == {}
        if mode == "hold-zero-final":
            with open(os.environ["CH_READ_TRACE"] + ".staged", "w", encoding="utf-8") as trace:
                trace.write("zero staged\n")
            continue
        if mode == "zero-then-lost":
            sys.exit(0)
        if mode == "zero-then-malformed":
            finish({"unexpected": True})
            continue
        if echo_id == "p-echo":
            following = {"zero-then-positive": 3, "zero-then-null": None, "zero-then-duplicate": 0}
            if mode in following:
                echo_id = "p-following"
                emit_read(following[mode])
                continue
        finish({})
    elif request_id is not None:
        raise AssertionError(f"Unexpected fixture method: {method}")
