"""Isolated NDJSON peer for original unread attention App/Host tests."""
import json
import os
import sys
import time
from pathlib import Path

mode = sys.argv[1]
root = Path(os.environ["CH_ATTENTION_FIXTURE"])
list_reads = 0


def send(key, result):
    print(json.dumps({"jsonrpc": "2.0", "id": key, "result": result}), flush=True)


for line in sys.stdin:
    request = json.loads(line)
    key, method, params = request.get("id"), request.get("method"), request.get("params", {})
    if key is None or method is None:
        continue
    if method == "initialize":
        send(key, {"api_version": "1.0.0", "plugin_version": "0.0.1",
                   "capabilities": {"mentions.unread": True, "reactions.unread": True, "messages.get": True}})
    elif method in ("account.start", "account.stop", "ping", "shutdown"):
        send(key, {})
        if method == "account.start":
            print(json.dumps({"jsonrpc": "2.0", "method": "status", "params": {
                "account_id": params["account_id"], "state": "connected",
                "me": {"id": "1", "display_name": "Fixture owner"}}}), flush=True)
        if method == "shutdown":
            break
    else:
        with (root / "trace").open("a", encoding="utf-8") as trace:
            trace.write(json.dumps({"method": method, "params": params}) + "\n")
        if method in ("mentions.list_unread", "reactions.list_unread"):
            list_reads += 1
            if mode == "saturated":
                ids = [str(n) for n in range(1, 201)]
            elif mode == "duplicate":
                ids = ["3", "3"]
            elif mode == "changed" and list_reads == 2:
                ids = ["3", "9"]
            else:
                ids = ["3", "7"]
            if mode == "list-duplicate-result":
                print('{"jsonrpc":"2.0","id":%d,"result":{"message_ids":[]},"result":{"message_ids":["3","7"]}}' % key, flush=True)
            elif mode == "relist-duplicate-ids" and list_reads == 2:
                print('{"jsonrpc":"2.0","id":%d,"result":{"message_ids":[],"message_ids":["3","7"]}}' % key, flush=True)
            else:
                send(key, {"message_ids": ids})
        elif method == "messages.get":
            if mode == "held-open":
                (root / "held").touch()
                deadline = time.monotonic() + 10
                while not (root / "release").exists() and time.monotonic() < deadline:
                    time.sleep(.005)
            message_id = params["message_id"] if mode != "nearest" else "8"
            send(key, {"message": {"id": message_id, "chat_id": params["chat_id"],
                  "topic_id": "43" if mode == "foreign-topic" else "42",
                  "text": "exact sparse message", "direction": "in",
                  "sent_at": "1970-01-01T00:00:07Z", "mentioned": True}})
        elif method in ("mentions.read", "reactions.read"):
            if mode in ("equal-matching-count", "equal-other-count"):
                column = "unread_mentions" if mode == "equal-matching-count" else "unread_reactions"
                print(json.dumps({"jsonrpc": "2.0", "id": "count-update", "method": "topics.upsert", "params": {
                    "account_id": params["account_id"], "chat_id": params["chat_id"],
                    "topics": [{"id": params["topic_id"], "chat_id": params["chat_id"], "title": "Topic", column: 2}]}}), flush=True)
                for event_ack in sys.stdin:
                    incoming = json.loads(event_ack)
                    if incoming.get("id") == "count-update" and "method" not in incoming:
                        assert incoming == {"jsonrpc": "2.0", "id": "count-update", "result": {}}, incoming
                        with (root / "trace").open("a", encoding="utf-8") as trace:
                            trace.write(json.dumps({"eventAck": incoming["id"], "result": incoming["result"]}) + "\n")
                        break
                    if incoming.get("method") == "ping":
                        send(incoming["id"], {})
                    else:
                        raise AssertionError(incoming)
                else:
                    raise AssertionError("the count update was not acknowledged")
            if mode == "held":
                (root / "held").touch()
                deadline = time.monotonic() + 10
                while not (root / "release").exists() and time.monotonic() < deadline:
                    time.sleep(.005)
            if mode == "malformed":
                print('{"jsonrpc":"2.0","id":%d,"result":{},"result":{}}' % key, flush=True)
            else:
                send(key, {})
