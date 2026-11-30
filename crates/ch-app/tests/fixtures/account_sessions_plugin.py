"""Isolated actual NDJSON session contract peer; no native credentials or files."""
import json
import os
import sys
mode = sys.argv[1]
pending = {}
hold_method = None
others = ["-9223372036854775808", "9223372036854775807"]


def send(frame):
    print(json.dumps({"jsonrpc": "2.0", **frame}), flush=True)


def trace(frame):
    with open(os.environ["CH_SESSIONS_TRACE"], "a", encoding="utf8") as stream:
        stream.write(json.dumps(frame) + "\n")


def status(account, me="self"):
    body = {"account_id": account, "state": "connected"}
    if me is not None:
        body["me"] = {"id": me}
    send({"method": "status", "params": body})


def snapshot():
    ids = ["0"] + ([] if mode == "current-only" else others)
    rows = [{"id": key, "device": "Literal <device>", "platform": "", "app": "Literal <app>", "current": key == "0", "official": False,
             "created_at": "1970-01-01T00:00:00Z", "active_at": None, "ip": "", "country": None, "location": "Literal <region>",
             "ext": {"auth_key": "private-secret"}} for key in ids]
    if mode == "minimal":
        rows = [{key: value for key, value in row.items() if key in ("id", "device", "platform", "app", "current")} for row in rows]
    if mode == "empty":
        rows = []
    if mode == "duplicate":
        rows.append(dict(rows[0]))
    if mode == "two-current":
        rows[-1]["current"] = True
    if mode == "no-current":
        rows[0]["current"] = False
    if mode == "bad-current":
        rows[0]["current"] = None
    if mode == "missing-required":
        rows[0].pop("device")
    if mode == "too-many":
        rows = [dict(rows[0], id=str(index), current=index == 0) for index in range(257)]
    if mode == "too-wide":
        rows[0]["app"] = "x" * 4097
    if mode == "big-projection":
        rows = [dict(rows[0], id=str(index), current=index == 0, device="x" * 2048, app="y" * 2048) for index in range(32)]
    return {"sessions": rows}


def finish(frame):
    global others
    p, key = frame["params"], frame["id"]
    if frame["method"] == "sessions.list":
        send({"id": key, "result": snapshot()})
        return
    if mode in ("denied", "unknown-marker"):
        data = {"code": "FORBIDDEN"}
        if mode == "unknown-marker":
            data["outcome"] = "unknown"
        send({"id": key, "error": {"code": -32005, "message": "Private session detail", "data": data}})
        return
    target = p.get("session_id")
    others = [] if target is None else [key for key in others if key != target]
    send({"id": key, "result": [] if mode == "bad-empty" else {"extension": "allowed"}})


for line in sys.stdin:
    frame = json.loads(line)
    method, key, params = frame.get("method"), frame.get("id"), frame.get("params", {})
    if method == "$/cancelRequest":
        trace({"cancel": params["id"]})
        continue
    if key is None:
        continue
    if method == "initialize":
        send({"id": key, "result": {"api_version": "1.0.0", "plugin_version": "0.0.1", "capabilities": {"sessions": mode != "no-caps"}}})
    elif method == "account.start":
        send({"id": key, "result": {}})
        status(params["account_id"], None if mode == "unknown-self" else "self")
    elif method in ("ping", "account.stop", "shutdown"):
        send({"id": key, "result": {}})
    elif method == "messages.fetch_recent":
        if params["chat_id"] == "fixture-hold-list":
            hold_method = "sessions.list"
        elif params["chat_id"] == "fixture-hold-write":
            hold_method = "sessions.terminate"
        if params["chat_id"] == "fixture-release":
            for held in list(pending.values()):
                pending.pop(held["id"])
                finish(held)
        elif params["chat_id"] == "fixture-new-self":
            status(params["account_id"], "different-self")
        send({"id": key, "result": {"messages": []}})
    else:
        trace({"method": method, "params": params})
        if mode == "hold:" + method or hold_method == method:
            pending[key] = frame
        else:
            finish(frame)
