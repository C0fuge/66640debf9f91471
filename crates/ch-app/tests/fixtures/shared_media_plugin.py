"""Synthetic shared-media NDJSON peer; no SDK, network, credentials or sessions."""
import json
import os
import sys

mode = sys.argv[1]
pending = {}


def write(frame):
    print(json.dumps({"jsonrpc": "2.0", **frame}), flush=True)


def record(frame):
    with open(os.environ["CH_PINNED_TRACE"], "a", encoding="utf-8") as trace:
        trace.write(json.dumps(frame) + "\n")


def finish(frame):
    key, params = frame["id"], frame["params"]
    message = {"id": "remote-media", "chat_id": params["chat_id"], "direction": "in",
               "topic_id": "topic", "sent_at": "1969-12-31T23:59:59.999Z", "sender_name": "Remote sender",
               "text": "Literal <media> 😀", "entities": [{"type": "bold", "offset": 14, "length": 2}, {"type": "italic", "offset": 9007199254740992, "length": 1}],
               "ext": {"secret": {"access_hash": "private-hash"}}, "media": {"kind": "document", "filename": "<fixture>.txt", "mime": "text/plain",
                   "has_spoiler": True, "bytes": 18446744073709551615, "path": "/fixture/private/bytes", "thumb_path": "/fixture/private/thumb",
                   "width": 9007199254740993, "height": 2, "duration": 9007199254740993}}
    if params.get("topic_id") is not None:
        message["topic_id"] = params["topic_id"]
    if params.get("kind") == "link":
        message.pop("media")
    result = {"messages": [message], "next_cursor": "opaque-next"}
    if mode == "empty":
        result["messages"] = []
    elif mode == "end":
        result["messages"] = []
        result["next_cursor"] = None
    if mode == "foreign-chat":
        message["chat_id"] = "foreign"
    elif mode == "foreign-topic":
        message["topic_id"] = "foreign"
    elif mode == "invalid-id":
        message["id"] = "local:provisional"
    elif mode == "duplicate":
        result["messages"].append(dict(message))
    elif mode == "oversized":
        result["messages"] = [{**message, "id": str(index)} for index in range(params["limit"] + 1)]
    elif mode == "malformed":
        result["messages"] = None
    elif mode == "invalid-cursor":
        result["next_cursor"] = ""
    elif mode == "unknown-direction":
        message["direction"] = "future-direction"
    write({"id": key, "result": result})


def handle(frame):
    method, key, params = frame.get("method"), frame.get("id"), frame.get("params", {})
    if method == "$/cancelRequest":
        record({"cancel": params["id"]})
        if mode == "hold-ignore-cancel":
            return
        request = pending.pop(params["id"], None)
        if request is not None:
            write({"id": request["id"], "error": {"code": -32000, "message": "fixture read cancelled",
                    "data": {"code": "CANCELLED"}}})
        return
    if key is None or method is None:
        return
    if method == "initialize":
        capability = {"cap-default": {}, "cap-null": {"kinds": None}, "cap-empty": {"kinds": []},
                      "cap-explicit": {"kinds": ["gif", "round"]}, "cap-unknown": {"kinds": ["future", "photo"]},
                      "cap-malformed": {"kinds": "photo"}}.get(mode, mode != "unsupported")
        write({"id": key, "result": {"api_version": "1.0.0", "plugin_version": "0.0.1",
                "capabilities": {"pins.list": True, "profile": True, "media.search": capability}}})
    elif method == "account.start":
        record({"start": params["account_id"], "ghost": params["ghost"]})
        write({"id": key, "result": {}})
    elif method in ("ping", "account.stop", "shutdown"):
        write({"id": key, "result": {}})
    elif method == "messages.fetch_recent" and params.get("chat_id") == "fixture-release":
        for request in list(pending.values()):
            pending.pop(request["id"], None)
            finish(request)
        write({"id": key, "result": {"messages": []}})
    elif method == "media.search":
        record({"method": method, "id": key, "params": params})
        if mode in ("hold", "hold-ignore-cancel"):
            pending[key] = frame
        else:
            finish(frame)
    else:
        raise AssertionError(method)


for line in sys.stdin:
    handle(json.loads(line))
