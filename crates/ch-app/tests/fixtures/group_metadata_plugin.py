"""Synthetic group metadata and chat-settings peer; no SDK, network or credentials."""
import json
import os
import sys
import time
from pathlib import Path
mode = sys.argv[1]
held = []
holding = False
state = {}

def send(rid, result):
    print(json.dumps({"jsonrpc": "2.0", "id": rid, "result": result}), flush=True)

def status(account, name="Original self"):
    print(json.dumps({"jsonrpc": "2.0", "method": "status", "params": {
        "account_id": account, "state": "connected", "me": {"id": "self", "display_name": name}}}), flush=True)

def record(value):
    with open(os.environ["CH_GROUP_TRACE"], "a", encoding="utf-8") as stream:
        stream.write(json.dumps(value) + "\n")

def finish(request):
    method, rid, p = request["method"], request["id"], request.get("params", {})
    key = (p["account_id"], p["chat_id"])
    title, about = state.get(key, ("Native title", "Native about"))
    if method == "chats.get":
        kind = "channel" if p["chat_id"] == "channel" else "group"
        metadata = {"kind": "broadcast" if kind == "channel" else "basicGroup",
                    "can_edit_title": mode != "readonly", "can_edit_about": mode != "readonly"}
        conversation = {"id": p["chat_id"], "kind": kind, "title": title, "about": about,
                        "pinned": False, "marked_unread": False, "archived": False,
                        "muted": False, "mute_until": "1970-01-01T00:00:00.000Z", "auto_delete_seconds": 86400,
                        "ext": {"telegram": {"group_metadata": metadata, "chat_settings": {
                            "mute_state": "explicit", "can_set_mute": True, "can_set_auto_delete": True}}}}
        if mode == "no-extension":
            conversation["ext"]["telegram"].pop("group_metadata")
        if mode == "malformed-extension":
            metadata["can_edit_title"] = "true"
        if mode == "missing-about":
            conversation.pop("about")
        if mode == "oversized-text":
            conversation["about"] = "x" * (32768 + 1)
        send(rid, {"conversation": conversation})
    elif method in ("group.edit_title", "group.edit_about"):
        if mode == "denied":
            print(json.dumps({"jsonrpc": "2.0", "id": rid, "error": {"code": -32005, "message": "Synthetic denial",
                              "data": {"code": "FORBIDDEN"}}}), flush=True)
        elif mode == "malformed-write":
            send(rid, {"unexpected": True})
        else:
            state[key] = (p.get("title", title), p.get("about", about))
            send(rid, {})
    else:
        send(rid, {})

for line in sys.stdin:
    request = json.loads(line)
    method, rid = request.get("method"), request.get("id")
    p = request.get("params", {})
    if method == "$/cancelRequest":
        record({"cancel": p.get("id")})
        continue
    if method == "initialize":
        caps = {"chat.get": True, "group.edit": mode != "no-edit-cap", "chat.flags": True,
                "chat.pin": True, "chat.mark_unread": True, "chat.archive": True, "chat.mute": True, "auto_delete": True}
        send(rid, {"api_version": "1.3.0", "capabilities": caps})
    elif method == "account.start":
        send(rid, {})
        status(p["account_id"])
    elif method == "messages.fetch_recent":
        command = p["chat_id"]
        if command == "hold":
            holding = True
        if command == "release":
            holding = False
            for pending in held:
                finish(pending)
            held.clear()
        if command == "new-self":
            status(p["account_id"], "Changed self, same ID")
        send(rid, {"messages": []})
    elif method in ("chats.get", "chats.set_flags", "chats.set_auto_delete", "group.edit_title", "group.edit_about"):
        record({"method": method, "params": p})
        if holding:
            held.append(request)
        else:
            finish(request)
    elif method == "shutdown":
        if mode == "hold-shutdown" and held:
            # Host admission is closed now: use an isolated sideband gate rather
            # than expecting a new control RPC to enter a shutting-down plugin.
            release = Path(os.environ["CH_GROUP_TRACE"]).with_name("release-group-shutdown")
            record({"shutdownWaiting": True})
            while not release.exists():
                time.sleep(0.005)
            for pending in held:
                finish(pending)
                record({"settledMethod": pending["method"]})
            held.clear()
        send(rid, {})
        break
    else:
        send(rid, {})
