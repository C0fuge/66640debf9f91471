"""Synthetic actual NDJSON photo consumer; no native/SDK/account/network imports."""
import base64
import hashlib
import json
import os
import sys
from pathlib import Path

mode = sys.argv[1]
waiting = {}
held = []
next_id = 100000
trace = Path(os.environ["CH_GROUP_TRACE"])

def send(rid, value):
    print(json.dumps({"jsonrpc": "2.0", "id": rid, "result": value}), flush=True)

def record(value):
    with trace.open("a", encoding="utf-8") as target:
        target.write(json.dumps(value) + "\n")

def finish(parent, source):
    method = parent["method"]
    record({"method": method, "phase": "source", "nulls": source.get("bytes_base64") is None and source.get("review_context") is None})
    if method == "group.preview_photo":
        value = {"context": "a" * 32, "title": "Original <group>", "kind": "supergroup", "current": "present", "operation": "replace", "source": source["source"]}
        if mode == "absent":
            value.update(current="absent", operation="set")
        if mode == "descriptor":
            value["source"]["sha256"] = "0" * 64
        if mode == "bad_title":
            value["title"] = "\u202eUnsafe"
        if mode == "preview_extra":
            value["extra"] = True
        if mode == "preview_missing":
            value.pop("operation")
        send(parent["id"], value)
    else:
        assert source["review_context"] == "a" * 32
        data = base64.b64decode(source["bytes_base64"], validate=True)
        assert base64.b64encode(data).decode("ascii") == source["bytes_base64"]
        assert len(data) == source["source"]["size"]
        assert hashlib.sha256(data).hexdigest() == source["source"]["sha256"]
        record({"method": method, "phase": "bytes", "hex": data.hex()})
        if mode in ("hold", "malformed"):
            held.append(parent)
            if mode == "malformed":
                send(parent["id"], None)
            return
        if mode.startswith("error_"):
            detail = {"version": 1, "phase": "upload_only", "final_dispatched": False, "retry_safe": False}
            if mode == "error_bad":
                detail["retry_safe"] = True
            data = {"code": "UNAVAILABLE", "group_photo_upload": detail}
            if mode == "error_contradictory":
                data["reason"] = "outcome_unknown"
            print(json.dumps({"jsonrpc": "2.0", "id": parent["id"], "error": {"code": -32000, "message": "Synthetic", "data": data}}), flush=True)
            return
        send(parent["id"], {})

for line in sys.stdin:
    request = json.loads(line)
    method, rid, params = request.get("method"), request.get("id"), request.get("params", {})
    if method == "initialize":
        caps = {"send.file": True, "chat.get": True, "group.photo": True, "join_requests": True, "join_requests.preview": True,
                "group.photo.upload": {"source": "host_bytes_v1", "image": "png_rgb8_square_v1", "max_bytes": 1048576}}
        if mode == "bad_support":
            caps["group.photo.upload"]["extra"] = True
        send(rid, {"api_version": "1.8.0", "capabilities": caps})
    elif method == "account.start":
        send(rid, {})
        print(json.dumps({"jsonrpc": "2.0", "method": "status", "params": {"account_id": params["account_id"], "state": "connected", "me": {"id": "100", "display_name": "Original self"}}}), flush=True)
    elif method in ("group.preview_photo", "group.edit_photo"):
        record({"method": method, "phase": "parent", "keys": sorted(params)})
        next_id += 1
        waiting[next_id] = request
        print(json.dumps({"jsonrpc": "2.0", "id": next_id, "method": "sources.group_photo", "params": {"account_id": params["account_id"], "parent_request_id": rid}}), flush=True)
    elif rid in waiting:
        parent = waiting.pop(rid)
        if "result" in request:
            finish(parent, request["result"])
        else:
            print(json.dumps({"jsonrpc": "2.0", "id": parent["id"], "error": {"code": -32602, "message": "source refused", "data": {"code": "INVALID_PARAMS"}}}), flush=True)
    elif method == "messages.fetch_recent":
        for parent in held:
            send(parent["id"], {})
        held.clear()
        send(rid, {"messages": [], "has_more": False})
    elif method == "join_requests.list":
        rows = [] if params.get("cursor") else [{"user": {"id": "200", "display_name": "Synthetic selected person", "is_bot": False, "is_deleted": False}, "requested_at": "2026-12-02T10:00:00Z", "about": None}]
        send(rid, {"requests": rows, "next_cursor": "native-next" if rows else None})
    elif method == "join_requests.preview_answer":
        send(rid, {"chat_id": params["chat_id"], "user_id": params["user_id"], "title": "Original <group>", "user_label": "Synthetic selected person", "kind": "supergroup", "state": "pending", "requested_at": "2026-12-02T10:00:00Z", "about": None, "can_approve": True, "can_decline": True})
    elif method in ("account.stop", "ping"):
        send(rid, {})
    elif method == "shutdown":
        send(rid, {})
        break
