"""Synthetic manual-folder peer. No SDK, real credentials or network."""
import json
import os
import sys
mode = sys.argv[1]
held = []
holding = False
folders = [
    {"id": "0", "title": "", "kind": "default", "matching": "telegram", "is_shared": False},
    {"id": "2", "title": "Original", "kind": "custom", "matching": "telegram", "is_shared": False,
     "chat_ids": ["pin", "missing", "include"], "rules": {"pinned_chat_ids": ["pin"], "exclude_chat_ids": ["exclude"]}},
    {"id": "3", "title": "Dynamic", "kind": "custom", "matching": "telegram", "is_shared": False,
     "chat_ids": ["include"], "rules": {"include_kinds": ["contacts"]}},
]
if mode.startswith("max-rules"):
    folders = [{"id": "00000000-0000-4000-8000-000000000001", "title": "Dynamic", "chat_ids": [],
                "ext": {"max": {"manual": False, "membership_supported": True, "filters": [3],
                                "rules_review": {"proof": "a" * 64, "rules": {
                                    "includeKinds": ["groups"], "excludeMuted": False, "excludeRead": False}}}}}]

def send(rid, result):
    print(json.dumps({"jsonrpc": "2.0", "id": rid, "result": result}), flush=True)

def event(params):
    print(json.dumps({"jsonrpc": "2.0", "method": "status", "params": params}), flush=True)

def record(method, params):
    with open(os.environ["CH_FOLDER_TRACE"], "a", encoding="utf-8") as stream:
        stream.write(json.dumps({"method": method, "params": params}) + "\n")

for line in sys.stdin:
    request = json.loads(line)
    method = request.get("method")
    rid = request.get("id")
    params = request.get("params", {})
    if method == "$/cancelRequest":
        continue
    if method == "initialize":
        caps = {"folders": True, "folders.matching": True, "folders.manage": True, "folders.edit": True}
        if mode.startswith("max-rules"):
            caps["folders.rules"] = True
        if mode == "read-only":
            caps.pop("folders.manage")
            caps.pop("folders.edit")
        send(rid, {"api_version": "1.2.0" if mode == "old-api" else "1.3.0", "capabilities": caps})
    elif method == "account.start":
        send(rid, {})
        event({"account_id": params["account_id"], "state": "connected", "me": {"id": "self"}})
    elif method == "messages.fetch_recent":
        command = params["chat_id"]
        if command == "hold":
            holding = True
        if command == "release":
            holding = False
            for pending in held:
                send(pending, {"folders": folders})
            held.clear()
        if command == "new-self":
            event({"account_id": params["account_id"], "state": "connected", "me": {"id": "changed"}})
        send(rid, {"messages": []})
    elif method == "folders.list":
        record(method, params)
        if holding:
            held.append(rid)
        else:
            send(rid, {"folders": folders})
    elif method.startswith("folders."):
        record(method, params)
        if mode == "max-rules-malformed" and method == "folders.set_rules":
            send(rid, {"unexpected": True})
        elif mode == "malformed":
            send(rid, {"not": "an acknowledgement"} if method == "folders.create" else None)
        elif method == "folders.create":
            send(rid, {"folder": {"id": "4", "title": params["title"], "kind": "custom", "matching": "telegram",
                                  "is_shared": False, "chat_ids": params["chat_ids"], "rules": {}}})
        else:
            send(rid, {})
    elif method == "shutdown":
        send(rid, {})
        break
    else:
        send(rid, {})
