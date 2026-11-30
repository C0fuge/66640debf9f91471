"""Actual controllable NDJSON poll/reaction peer; synthetic data, no sessions."""
import json
import os
import sys

mode = sys.argv[1]
pending = {}
selected = set()


def send(frame):
    print(json.dumps({"jsonrpc": "2.0", **frame}), flush=True)


def record(frame):
    with open(os.environ["CH_METADATA_TRACE"], "a", encoding="utf-8") as stream:
        stream.write(json.dumps(frame) + "\n")


def finish(frame):
    method, p, key = frame["method"], frame["params"], frame["id"]
    if mode == "unknown-marker:" + method:
        send({"id": key, "error": {"code": -32005, "message": "Private fixture detail", "data": {"code": "FORBIDDEN", "outcome": "unknown"}}})
        return
    native = method
    if method == "messages.get":
        native += ".poll" if p["message_id"].startswith("poll") else ".reaction"
    if mode == "null:" + native:
        send({"id": key, "result": {"message": None}})
        return
    if method == "reactions.who":
        send({"id": key, "result": {"reactors": [{"user_id": "literal-peer", "key": {"emoji": "❤️"}, "name": "<literal>"}], "next_cursor": "actual-next"}})
        return
    is_poll = p["message_id"].startswith("poll")
    if method == "reactions.set":
        selected.add((p["chat_id"], p["message_id"]))
    message = {"id": p["message_id"], "chat_id": p["chat_id"], "direction": "out" if is_poll else "in", "sent_at": "1970-01-01T00:00:00.001Z",
               "text": "Older remote text", "views": 0, "read_by": ["older"], "sender_name": "Older label", "is_pinned": False}
    if p["message_id"].endswith("-topic"):
        message["topic_id"] = "topic"
    if is_poll:
        message["poll"] = {"id": "actual-poll", "question": "Literal <poll>", "options": [
            {"id": "a", "text": "A", "chosen": False, "voters": 0}, {"id": "b", "text": "B", "chosen": True, "voters": 7}],
            "closed": method == "polls.close", "total_voters": 7}
        message["reactions"] = []
    else:
        message["reactions"] = [{"key": {"emoji": "❤️"}, "count": 18446744073709551615,
                                 "mine": (p["chat_id"], p["message_id"]) in selected},
                                {"key": {"paid": True}, "count": 5, "mine": False, "my_count": 0}]
    send({"id": key, "result": {"message": message}})


for line in sys.stdin:
    frame = json.loads(line)
    method, key, params = frame.get("method"), frame.get("id"), frame.get("params", {})
    if method == "$/cancelRequest":
        record({"cancel": params["id"]})
        continue  # Only an explicit actual response settles this native job.
    if key is None:
        continue
    if method == "initialize":
        caps = {name: True for name in ("messages.get", "polls.vote", "polls.close", "reactions.who", "reactions.custom", "pins.list")}
        caps["reactions.set"] = {"max": 16}
        send({"id": key, "result": {"api_version": "1.0.0", "plugin_version": "0.0.1", "capabilities": caps}})
    elif method in ("ping", "account.start", "account.stop", "shutdown"):
        send({"id": key, "result": {}})
    elif method == "messages.fetch_recent" and params.get("chat_id") == "fixture-release":
        for held in list(pending.values()):
            pending.pop(held["id"])
            finish(held)
        send({"id": key, "result": {"messages": []}})
    elif method == "reactions.available":
        send({"id": key, "result": {"reactions": [{"emoji": "❤️"}], "allow_custom": False, "max_per_message": 16}})
    else:
        record({"method": method, "params": params})
        native = method
        if method == "messages.get":
            native += ".poll" if params["message_id"].startswith("poll") else ".reaction"
        if mode in ("hold:" + native, "null:" + native):
            pending[key] = frame
        else:
            finish(frame)
