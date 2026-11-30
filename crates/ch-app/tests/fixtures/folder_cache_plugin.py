"""Isolated synthetic NDJSON folder peer; no SDK or messenger account."""
import json
import os
import sys

mode = sys.argv[1]
held = []
holding = False

def send(value):
    print(json.dumps({"jsonrpc": "2.0", **value}), flush=True)

def record(value):
    with open(os.environ["CH_FOLDER_TRACE"], "a", encoding="utf-8") as stream:
        stream.write(json.dumps(value) + "\n")

def result():
    folders = [
        {"id": "0", "title": "", "kind": "default", "matching": "telegram", "position": 0, "is_shared": False},
        {"id": "native", "title": "Literal <native>", "kind": "custom", "matching": "telegram", "position": 1,
         "chat_ids": ["include", "exclude", "missing"], "rules": {"include_kinds": ["contacts"],
         "exclude_muted": True, "exclude_read": True, "exclude_archived": True,
         "exclude_chat_ids": ["exclude"], "pinned_chat_ids": ["pin", "include"]}},
        {"id": "shared", "title": "Unknown rights", "kind": "chatlist", "matching": "telegram", "position": 2, "is_shared": None},
    ]
    if mode == "default-middle":
        folders = [folders[1], folders[0], folders[2]]
        for position, folder in enumerate(folders):
            folder["position"] = position
    if mode == "custom-zero":
        folders[0]["kind"] = "custom"
    if mode == "default-title":
        folders[0]["title"] = "Not default"
    if mode == "default-rules":
        folders[0]["rules"] = {}
    if mode == "default-members":
        folders[0]["chat_ids"] = ["include"]
    if mode == "default-other":
        folders[0]["id"] = "other"
    if mode == "empty":
        folders = []
    if mode == "duplicate":
        folders.append(dict(folders[1]))
    if mode == "wide-title":
        folders[-1]["title"] = "x" * 4097
    if mode == "summary-limit":
        folders = [{"id": f"f{i}", "title": "x" * 4096} for i in range(65)]
    if mode == "envelope-limit":
        folders = [{"id": f"f{i}", "title": ""} for i in range(65)]
        items = [{"folderId": row["id"], "title": "", "emoticon": None, "position": None,
                  "kind": "custom", "matching": "generic", "isShared": False} for row in folders]
        remaining = 256 * 1024 - 16 - len(json.dumps(items, separators=(",", ":")).encode())
        for row in folders:
            take = min(4096, remaining)
            row["title"] = "x" * take
            remaining -= take
        assert remaining == 0
    if mode == "suffix":
        folders[-1]["rules"] = {"exclude_chat_ids": ["x"] * 4097}
    return {"folders": folders}

for line in sys.stdin:
    value = json.loads(line)
    method = value.get("method")
    rid = value.get("id")
    params = value.get("params", {})
    if method == "$/cancelRequest":
        record({"cancel": params.get("id")})
        continue
    if method == "initialize":
        caps = {} if mode == "no-caps" else {"folders": True, "folders.matching": True}
        send({"id": rid, "result": {"api_version": "1.3.0", "plugin_version": "0.0.0", "capabilities": caps}})
    elif method == "account.start":
        send({"id": rid, "result": {}})
        status = {"account_id": params["account_id"], "state": "connected"}
        if mode != "unknown-self":
            status["me"] = {"id": "self"}
        send({"method": "status", "params": status})
    elif method == "messages.fetch_recent":
        command = params.get("chat_id")
        if command == "hold":
            holding = True
        if command == "release":
            holding = False
            for request in held:
                send({"id": request, "result": result()})
            held.clear()
        if command == "new-self":
            send({"method": "status", "params": {"account_id": params["account_id"], "state": "connected", "me": {"id": "changed-self"}}})
        send({"id": rid, "result": {"messages": []}})
    elif method == "folders.list":
        record({"method": method, "params": params})
        if holding:
            held.append(rid)
        else:
            send({"id": rid, "result": result()})
    elif method == "shutdown":
        send({"id": rid, "result": {}})
        break
    else:
        send({"id": rid, "result": {}})
