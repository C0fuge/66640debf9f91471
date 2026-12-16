"""Isolated stdlib media fixture: no SDK, platform network, sessions or credentials."""
import hashlib
import json
import os
from pathlib import Path
import sys

mode = sys.argv[1]
accounts = {}
pending = {}
sequence = 0


def write(frame):
    print(json.dumps({"jsonrpc": "2.0", **frame}), flush=True)


def record(value):
    with open(os.environ["CH_MEDIA_TRACE"], "a", encoding="utf-8") as trace:
        trace.write(json.dumps(value) + "\n")


def event(method, params):
    global sequence
    sequence += 1
    key = f"event-{sequence}"
    write({"id": key, "method": method, "params": params})
    for raw in sys.stdin:
        frame = json.loads(raw)
        if frame.get("id") == key and "method" not in frame:
            assert "error" not in frame, frame
            return
        handle(frame)


def finish(frame):
    params, key = frame["params"], frame["id"]
    if mode == "automatic-timeout" and "max_bytes" in params:
        write({"id": key, "error": {"code": -32000, "message": "fixture cancelled", "data": {"code": "CANCELLED"}}})
        return
    cache, state = accounts[params["account_id"]]
    attachment = params.get("attachment_id")
    suffix = "-" + attachment.replace(":", "-") if attachment else ""
    path = (state if mode == "state-path" else cache) / (params["message_id"] + suffix + ".bin")
    if mode.startswith("automatic-max-http"):
        token = hashlib.sha256((params["message_id"] + suffix).encode()).hexdigest()[:32]
        path = cache / "max-media" / f"{token}.bin"
        path.parent.mkdir(exist_ok=True, mode=0o700)
    path.write_bytes(b"isolated attachment")
    ready = {"account_id": params["account_id"], "chat_id": params["chat_id"], "message_id": params["message_id"], "path": str(path)}
    if mode in ("before", "automatic", "automatic-held"):
        event("media.ready", ready)
    result = {"path": str(path), "bytes": 19}
    if mode.startswith("automatic-max-http"):
        if params["message_id"] == "152":
            del result["bytes"]
        elif params["message_id"] == "153":
            result["bytes"] = 18
    if attachment:
        result["attachment_id"] = "photo:17" if attachment == "photo:18" else attachment
    write({"id": key, "result": {"path": 42} if mode == "malformed" else result})
    if mode == "after":
        event("media.ready", ready)


def handle(frame):
    method, params, key = frame.get("method"), frame.get("params", {}), frame.get("id")
    if method == "$/cancelRequest":
        record({"cancel": params["id"]})
        if mode in ("ignore-cancel", "automatic-timeout"):
            return
        request = pending.pop(params["id"], None)
        if request is not None:
            if mode == "completion-wins":
                finish(request)
            else:
                write({"id": request["id"], "error": {"code": -32000, "message": "fixture cancelled", "data": {"code": "CANCELLED"}}})
        return
    if method is None or key is None:
        return
    if method == "initialize":
        capabilities = {"media.download": mode != "unsupported"}
        api_version = "1.0.0"
        if mode.startswith("automatic"):
            api_version = "1.19.0"
            capabilities["media.download_bounded"] = True
        if mode.startswith("automatic-max-http"):
            api_version = "1.20.0"
            capabilities["media.download_bounded_http"] = True
            capabilities["media.attachments"] = True
        if mode == "album":
            capabilities["media.attachments"] = True
            api_version = "1.18.0"
        write({"id": key, "result": {"api_version": api_version, "plugin_version": "0.0.1", "capabilities": capabilities}})
    elif method == "account.start":
        accounts[params["account_id"]] = (Path(params["cache_dir"]), Path(params["state_dir"]))
        write({"id": key, "result": {}})
        if mode.startswith("automatic"):
            write({"method": "status", "params": {
                "account_id": params["account_id"], "state": "connected", "me": {"id": "900"},
            }})
    elif method in ("ping", "account.stop", "shutdown"):
        write({"id": key, "result": {}})
    elif method == "messages.fetch_recent" and params.get("chat_id") == "fixture-release":
        for request in list(pending.values()):
            pending.pop(request["id"], None)
            finish(request)
        write({"id": key, "result": {"messages": []}})
    elif method == "messages.fetch_recent" and params.get("chat_id") == "fixture-event" and mode.startswith("automatic"):
        event(params["event"], {"account_id": params["account_id"], **params["payload"]})
        write({"id": key, "result": {"messages": []}})
    elif method == "media.download":
        record({"method": method, "params": params, "id": key})
        if mode in ("hold", "ignore-cancel", "completion-wins", "progress-hold", "event-hold", "automatic-held") or (
            mode == "automatic-timeout" and "max_bytes" in params
        ):
            pending[key] = frame
            if mode == "progress-hold":
                base = {"account_id": params["account_id"], "direction": "download", "chat_id": params["chat_id"], "message_id": params["message_id"], "done_bytes": 99}
                event("transfer.progress", {**base, "request_id": key + 999})
                event("transfer.progress", base)
                event("transfer.progress", {**base, "request_id": key, "direction": "upload"})
                event("transfer.progress", {**base, "request_id": key, "chat_id": "foreign"})
                event("transfer.progress", {**base, "request_id": key, "done_bytes": 3, "total_bytes": 9})
                event("transfer.progress", {**base, "request_id": key, "done_bytes": 2, "total_bytes": 1})
                event("transfer.progress", {**base, "request_id": key, "done_bytes": 4, "total_bytes": 1})
            elif mode == "event-hold":
                cache, _ = accounts[params["account_id"]]
                path = cache / (params["message_id"] + ".bin")
                path.write_bytes(b"isolated attachment")
                event("media.ready", {"account_id": params["account_id"], "chat_id": params["chat_id"], "message_id": params["message_id"], "path": str(path)})
        else:
            finish(frame)
    else:
        raise AssertionError(method)


for line in sys.stdin:
    handle(json.loads(line))
