"""Synthetic ordinary-action peer: actual replies/events, no platform or sessions."""
import json
import os
import sys

mode = sys.argv[1]
pending = {}
acks = {}
sequence = -1000


def write(frame):
    print(json.dumps({"jsonrpc": "2.0", **frame}), flush=True)


def record(value):
    with open(os.environ["CH_ACTION_TRACE"], "a", encoding="utf-8") as stream:
        stream.write(json.dumps(value) + "\n")


def finish(frame):
    global sequence
    method, params, key = frame["method"], frame["params"], frame["id"]
    if mode in ("denied", "unknown-marker"):
        data = {"code": "FORBIDDEN"}
        if mode == "unknown-marker":
            data.update(outcome="unknown", retry_safe=False)
        write({"id": key, "error": {"code": -32005, "message": "Private fixture detail", "data": data}})
        return
    message = {"id": params.get("message_id", "message"), "chat_id": params["chat_id"],
               "direction": "out", "sent_at": "1970-01-01T00:00:00.001Z"}
    if message["id"] == "topic-message":
        message["topic_id"] = "topic"
    if method == "messages.edit":
        message.update(text=params["text"], entities=params["entities"], edited=True)
        # A timestamp-free edit remains an actual observation, like the MAX DTO.
        result = {"message": message}
        event = {"method": "message.edited", "params": {"account_id": params["account_id"], "message": message}}
        if mode == "stale-unrelated":
            message.update(views=1, read_by=["old"], is_pinned=False, delivery="sent", sender_name="Old label", reactions=[])
        if mode == "missing":
            result = {}
    elif method == "messages.delete":
        result = {}
        event = {"method": "messages.deleted", "params": {"account_id": params["account_id"],
                 "chat_id": params["chat_id"], "message_ids": params["message_ids"]}}
    else:
        message["is_pinned"] = method == "messages.pin"
        result = {}
        event = {"method": "messages.upsert", "params": {"account_id": params["account_id"], "messages": [message]}}
    if mode == "bad-empty" and method != "messages.edit":
        result = []
    if mode == "extended-empty" and method != "messages.edit":
        result = {"extension": "allowed"}
    if mode == "before":
        sequence -= 1
        acks[sequence] = (key, result)
        write({"id": sequence, **event})
    else:
        write({"id": key, "result": result})


for line in sys.stdin:
    frame = json.loads(line)
    method, key, params = frame.get("method"), frame.get("id"), frame.get("params", {})
    if method is None and key in acks:
        original, result = acks.pop(key)
        record({"ack": key})
        if "error" in frame:
            write({"id": original, "error": frame["error"]})
        else:
            write({"id": original, "result": result})
        continue
    if method == "$/cancelRequest":
        record({"cancel": params["id"]})
        continue  # Explicit release, not cancellation notification, settles work.
    if key is None:
        continue
    if method == "initialize":
        caps = {name: True for name in ("edit", "send.entities", "delete", "delete.for_me", "pin", "unpin", "pins.list", "polls.vote", "polls.close", "messages.get")}
        write({"id": key, "result": {"api_version": "1.0.0", "plugin_version": "0.0.1", "capabilities": caps}})
    elif method in ("account.start", "account.stop", "ping", "shutdown"):
        write({"id": key, "result": {}})
    elif method == "messages.fetch_recent" and params.get("chat_id") == "fixture-release":
        for request in list(pending.values()):
            pending.pop(request["id"])
            finish(request)
        write({"id": key, "result": {"messages": []}})
    else:
        record({"method": method, "params": params})
        if mode == "hold":
            pending[key] = frame
        else:
            finish(frame)
