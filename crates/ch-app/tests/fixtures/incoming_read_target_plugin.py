"""Isolated fake native peer exercising committed/received provenance."""
import datetime
import json
import os
import sys
import time
from pathlib import Path

root = Path(os.environ["CH_INCOMING_READ_FIXTURE"])
receipts = 0


def send(frame):
    print(json.dumps({"jsonrpc": "2.0", **frame}), flush=True)


def ack_event(number, messages, live=True):
    key = f"receipt-fixture-{number}"
    send({"id": key, "method": "messages.upsert", "params": {
        "account_id": "owner", "live": live, "messages": messages}})
    for line in sys.stdin:
        reply = json.loads(line)
        if reply.get("id") == key:
            assert reply.get("result") == {}
            return
        assert reply["method"] == "ping", reply
        send({"id": reply["id"], "result": {}})
    raise AssertionError("event acknowledgement missing")


def deliver():
    now = datetime.datetime.now(datetime.timezone.utc).isoformat()
    def row(message_id, **changes):
        return {"chat_id": "-35", "id": message_id, "text": "synthetic private body",
                "direction": "in", "sent_at": now, **changes}
    ack_event(1, [row("1")], live=False)
    ack_event(2, [row("1", text="updated replay"), row("2", direction="out"),
                  row("3", action={"kind": "joined"}), row("4", is_scheduled=True),
                  row("5", sent_at="2000-01-01T00:00:00Z")])
    ack_event(3, [row("6"), row("7", chat_id="-1000000000043", topic_id="42")])
    ack_event(4, [row("6", text="live replay must not become a new anchor")])


for line in sys.stdin:
    call = json.loads(line)
    key, method = call.get("id"), call.get("method")
    if key is None or method is None:
        continue
    if method == "initialize":
        send({"id": key, "result": {"api_version": "1.0.0", "plugin_version": "0.0.1",
                                   "capabilities": {"messages.get": True, "read_receipts": True}}})
    elif method in ("account.start", "account.stop", "ping", "shutdown"):
        send({"id": key, "result": {}})
        if method == "account.start":
            send({"method": "status", "params": {"account_id": "owner", "state": "connected",
                                                  "me": {"id": "41", "display_name": "Fixture owner"}}})
        if method == "shutdown":
            break
    elif method == "messages.get":
        # Harmless deterministic test trigger through the real Host reader.
        if call["params"]["message_id"] == "9":
            ack_event(5, [{"id": "9", "chat_id": "-1000000000043", "topic_id": "42",
                           "direction": "in", "text": "synthetic later anchor",
                           "sent_at": datetime.datetime.now(datetime.timezone.utc).isoformat()}])
        else:
            deliver()
        send({"id": key, "result": {"message": None}})
    elif method == "read.send_receipt":
        receipts += 1
        assert call["params"] == {"account_id": "owner", "chat_id": "-1000000000043",
                                  "topic_id": "42", "max_message_id": "7"}, call
        (root / f"held-{receipts}").touch()
        release = root / f"release-{receipts}"
        deadline = time.monotonic() + 8
        while not release.exists() and time.monotonic() < deadline:
            time.sleep(.005)
        assert release.exists(), "controlled read was never released"
        send({"id": key, "result": {}})
    else:
        raise AssertionError(method)
