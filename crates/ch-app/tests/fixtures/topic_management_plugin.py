"""Synthetic NDJSON topic peer with real acknowledged metadata round trips."""
import json
import os
import sys

MODE = sys.argv[1]
pending = {}
acks = {}
event_id = -1000
created_id = 10
topics = {}


def write(value):
    print(json.dumps({"jsonrpc": "2.0", **value}), flush=True)


def record(value):
    with open(os.environ["CH_TOPIC_TRACE"], "a", encoding="utf-8") as stream:
        stream.write(json.dumps(value) + "\n")


def topic(chat, key):
    return {"id": key, "chat_id": chat, "title": "General" if key == "1" else "Observed topic",
            "icon_color": 7322096, "is_general": key == "1", "pinned": False,
            "closed": False, "hidden": False, "unread_count": 19,
            "unread_mentions": 3, "unread_reactions": 7,
            "last_message_at": "1969-12-31T23:59:59.999Z",
            "last_message_preview": "Literal <preview>"}


def finish(frame):
    global created_id, event_id
    method, params = frame["method"], frame["params"]
    if MODE == "refuse":
        write({"id": frame["id"], "error": {"code": -32005, "message": "Refused",
               "data": {"code": "FORBIDDEN"}}})
        return
    if MODE == "unknown":
        write({"id": frame["id"], "error": {"code": -32006, "message": "Lost reply",
               "data": {"code": "NETWORK", "outcome_unknown": True, "retry_safe": False}}})
        return
    if method == "topics.create":
        created_id += 1
        row = topic(params["chat_id"], str(created_id))
        row.update(title=params["title"], icon_color=params["icon_color"])
        # These values must never reach an App draft or public summary.
        row["draft"] = {"text": "Private native draft"}
        row["ext"] = {"synthetic": {"path": "/synthetic/private", "hash": "private-hash"}}
        if MODE == "partial":
            row.pop("unread_reactions")
        elif MODE == "foreign":
            row["chat_id"] = "foreign"
        elif MODE == "overflow":
            row["unread_count"] = 9223372036854775808
        elif MODE == "bad-title":
            row["title"] = "Different observed title"
        elif MODE == "bad-color":
            row["icon_color"] = 123
        elif MODE == "bad-id":
            row["id"] = "1"
        write({"id": frame["id"], "result": {"topic": row}})
        return
    row = topics[(params["chat_id"], params["topic_id"])].copy()
    if method == "topics.edit":
        for field in ("title", "closed", "hidden"):
            if field in params:
                row[field] = params[field]
        if params.get("hidden") is True:
            row["closed"] = True  # Observed coupled native state, not an App guess.
    else:
        row["pinned"] = params["pinned"]
    if MODE == "empty-no-metadata":
        write({"id": frame["id"], "result": {}})
        return
    if MODE == "malformed":
        write({"id": frame["id"], "result": None})
        return
    topics[(params["chat_id"], params["topic_id"])] = row
    event_id -= 1
    acks[event_id] = frame
    record({"metadata": row["id"], "event": event_id})
    write({"id": event_id, "method": "topics.upsert", "params": {
        "account_id": params["account_id"], "chat_id": params["chat_id"], "topics": [row], "complete": False}})


for line in sys.stdin:
    frame = json.loads(line)
    method, key, params = frame.get("method"), frame.get("id"), frame.get("params", {})
    if method is None and key in acks:
        request = acks.pop(key)
        record({"ack": key, "error": frame.get("error")})
        if "error" in frame:
            write({"id": request["id"], "error": {"code": -32006, "message": "Metadata ACK failed",
                   "data": {"code": "NETWORK", "outcome_unknown": True, "retry_safe": False}}})
        else:
            write({"id": request["id"], "result": {}})
        continue
    if method == "$/cancelRequest":
        record({"cancel": params["id"]})
        continue  # Cancellation is not the actual response; explicit release is.
    if key is None:
        continue
    if method == "initialize":
        write({"id": key, "result": {"api_version": "1.0.0", "plugin_version": "0.0.1",
               "capabilities": {"topics": True, "topics.manage": MODE != "unsupported", "topics.pin": MODE != "unsupported"}}})
    elif method in ("account.start", "account.stop", "ping", "shutdown"):
        write({"id": key, "result": {}})
    elif method == "topics.list":
        record({"method": method, "params": params})
        rows = [topics.setdefault((params["chat_id"], value), topic(params["chat_id"], value)).copy() for value in ("1", "2")]
        write({"id": key, "result": {"topics": rows[:params["limit"]]}})
    elif method == "messages.fetch_recent" and params.get("chat_id") == "fixture-release":
        for request in list(pending.values()):
            pending.pop(request["id"])
            finish(request)
        write({"id": key, "result": {"messages": []}})
    elif method in ("topics.create", "topics.edit", "topics.pin"):
        record({"method": method, "params": params})
        if MODE == "hold":
            pending[key] = frame
        else:
            finish(frame)
    else:
        raise AssertionError(method)
