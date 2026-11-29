"""Synthetic topic paging NDJSON peer; no SDK/network/accounts or private data."""
import json
import os
import sys

mode = sys.argv[1]
pending = {}


def write(value):
    print(json.dumps({"jsonrpc": "2.0", **value}), flush=True)


def record(value):
    with open(os.environ["CH_TOPIC_TRACE"], "a", encoding="utf-8") as stream:
        stream.write(json.dumps(value) + "\n")


def finish(frame):
    params = frame["params"]
    topic = {"id": "remote", "chat_id": params["chat_id"], "title": "Literal <topic> 😀",
             "unread_count": 9223372036854775807, "closed": True, "pinned": True,
             "icon_color": 1193046, "last_message_at": "1969-12-31T23:59:59.999Z",
             "last_message_preview": "Literal <preview>", "draft": {"text": "foreign draft must not import"},
             "ext": {"secret": {"path": "/fixture/private", "hash": "private-hash"}}}
    result = {"topics": [topic], "next_cursor": "native-next"}
    if mode == "foreign":
        result["topics"].append({**topic, "id": "other", "chat_id": "foreign"})
    elif mode == "overflow":
        result["topics"].append({**topic, "id": "other", "unread_count": 9223372036854775808})
    elif mode == "duplicate":
        result["topics"].append(dict(topic))
    elif mode == "bad-cursor":
        result["next_cursor"] = ""
    elif mode == "partial":
        result = {"topics": [{"id": "remote", "chat_id": params["chat_id"], "title": "Changed title"}]}
    elif mode == "oversized":
        result["topics"] = [{**topic, "id": str(index)} for index in range(params["limit"] + 1)]
    elif mode == "malformed":
        result["topics"] = None
    if params.get("cursor") is not None and mode not in ("partial",):
        topic["id"] = "last"
        result["next_cursor"] = None
    write({"id": frame["id"], "result": result})


for line in sys.stdin:
    frame = json.loads(line)
    method, key, params = frame.get("method"), frame.get("id"), frame.get("params", {})
    if method == "$/cancelRequest":
        record({"cancel": params["id"]})
        continue  # Explicit release is the actual settlement, even after cancel.
    if key is None:
        continue
    if method == "initialize":
        write({"id": key, "result": {"api_version": "1.0.0", "plugin_version": "0.0.1",
               "capabilities": {"topics": mode != "unsupported", "pins.list": True, "profile": True}}})
    elif method == "account.start":
        record({"start": params["account_id"], "ghost": params["ghost"]})
        write({"id": key, "result": {}})
    elif method in ("ping", "shutdown", "account.stop"):
        write({"id": key, "result": {}})
    elif method == "messages.fetch_recent" and params.get("chat_id") == "fixture-release":
        for request in list(pending.values()):
            pending.pop(request["id"])
            finish(request)
        write({"id": key, "result": {"messages": []}})
    elif method == "topics.list":
        record({"method": method, "params": params})
        if mode == "hold":
            pending[key] = frame
        else:
            finish(frame)
    else:
        raise AssertionError(method)
