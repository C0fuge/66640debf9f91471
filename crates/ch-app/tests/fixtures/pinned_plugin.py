"""Synthetic pinned-page NDJSON peer; no SDK, network, credentials or sessions."""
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
    message = {"id": "remote-pin", "chat_id": params["chat_id"], "direction": "in",
               "sent_at": "2026-11-01T00:00:00.000Z", "sender_name": "Remote sender",
               "text": "Literal <pin> 😀", "entities": [{"type": "bold", "offset": 14, "length": 2}],
               "is_pinned": True, "media": {"kind": "document", "filename": "<fixture>.txt", "mime": "text/plain",
                   "bytes": 9007199254740993, "path": "/fixture/private/bytes", "thumb_path": "/fixture/private/thumb",
                   "width": 9007199254740993, "height": 2, "duration": 9007199254740993}}
    if params.get("topic_id") is not None:
        message["topic_id"] = params["topic_id"]
    elif mode.startswith("navigation"):
        message["topic_id"] = "topic"
    result = {"messages": [message], "next_cursor": "opaque-next"}
    if mode == "navigation":
        result["messages"].append({**message, "id": "uncached-pin"})
    if mode == "navigation-many":
        result = {"messages": [{**message, "id": "pin-" + str(index)} for index in range(params["limit"])], "next_cursor": None}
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
    if frame["method"] == "history.sample_before":
        del result["next_cursor"]
        if mode == "sample-boundary":
            message["sent_at"] = params["before_at"]
        if mode == "sample-foreign":
            message["chat_id"] = "foreign"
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
        write({"id": key, "result": {"api_version": "1.0.0", "plugin_version": "0.0.1",
                "capabilities": {"pins.list": mode != "unsupported", "media.search": mode.startswith("navigation"),
                                 "history.sample_before": mode.startswith("sample-")}}})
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
    elif method in ("pins.list", "history.sample_before") or method == "media.search" and mode.startswith("navigation"):
        record({"method": method, "id": key, "params": params})
        if mode in ("hold", "hold-ignore-cancel"):
            pending[key] = frame
        else:
            finish(frame)
    else:
        raise AssertionError(method)


for line in sys.stdin:
    handle(json.loads(line))
