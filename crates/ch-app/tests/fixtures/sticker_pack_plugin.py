"""Synthetic NDJSON peer for actual App/Core one-attempt tests. No messenger/IO."""
import json
import os
import sys

mode = sys.argv[1]
held = {}
cache = {}
hold = False
installed = False

def send(value):
    print(json.dumps({"jsonrpc": "2.0", **value}), flush=True)

def trace(value):
    with open(os.environ["CH_STICKER_SEND_TRACE"], "a", encoding="utf-8") as stream:
        stream.write(json.dumps(value) + "\n")

def finish(frame):
    global installed
    key, method, params = frame["id"], frame["method"], frame.get("params", {})
    if method in ("stickers.packs", "stickers.search"):
        packs = [{"id": "issued.pack", "title": "Literal <pack> & name", "short_name": "ordinary", "kind": "stickers", "count": 1, "installed": True}]
        if method == "stickers.search":
            packs[0].update(id="issued.search" + ("." + params["query"] if params["query"] in ("A", "B") else ""), installed=False)
            if mode in ("search-prefix", "search-bad-suffix"):
                packs = [dict(packs[0], id=f"issued.search.{n}") for n in range(201)]
            if mode == "search-bad-suffix":
                packs[-1]["kind"] = "emoji"
            if mode == "search-duplicate":
                packs.append(dict(packs[0]))
            if mode == "search-wide":
                packs = [dict(packs[0], id=f"issued.search.{n}", title="x" * 740) for n in range(200)]
            if mode == "search-empty":
                packs = []
            if mode == "search-null":
                send({"id": key, "result": None})
                return
        if mode in ("title-limit", "title-wide-list"):
            packs[0]["title"] = "я" * 2048 + ("x" if mode == "title-wide-list" else "")
        if mode == "huge-count":
            packs[0]["count"] = 18446744073709551615
        if mode == "missing-count":
            packs[0].pop("count")
            packs[0].pop("installed")
        if mode in ("pack-prefix", "pack-bad-suffix"):
            packs = [dict(packs[0], id=f"issued.pack.{n}") for n in range(201)]
        if mode == "pack-bad-suffix":
            packs[-1]["kind"] = "emoji"
        if mode == "pack-duplicate":
            packs.append(dict(packs[0]))
        send({"id": key, "result": {"packs": packs}})
        return
    if method == "stickers.pack":
        pack = {"id": "reissued.pack", "title": "Detail <literal>", "short_name": "renamed", "kind": "stickers", "count": 1, "installed": installed}
        if mode in ("title-limit", "title-wide-detail"):
            pack["title"] = "я" * 2048 + ("x" if mode == "title-wide-detail" else "")
        docs = [{"id": "pack.document", "pack_id": "reissued.pack", "format": "static", "emoji": "Literal <emoji>"}]
        if mode == "video":
            docs[0].update(format="video", width=512, height=512)
        if mode in ("document-prefix", "document-bad-suffix"):
            docs = [dict(docs[0], id=f"pack.document.{n}") for n in range(201)]
            pack["count"] = len(docs)
        if mode == "document-bad-suffix":
            docs[-1]["pack_id"] = "foreign.pack"
        if mode == "pack-bad-link":
            docs[0]["pack_id"] = "foreign.pack"
        if mode == "pack-bad-count":
            pack["count"] = 2
        if mode == "missing-count":
            pack.pop("count")
            pack.pop("installed")
        send({"id": key, "result": {"pack": pack, "stickers": docs}})
        return
    if method == "stickers.install":
        if mode == "manage-denied":
            send({"id": key, "error": {"code": -32005, "message": "synthetic refusal", "data": {"code": "FORBIDDEN"}}})
            return
        if mode in ("manage-false", "manage-null", "manage-list"):
            send({"id": key, "result": {"manage-false": False, "manage-null": None, "manage-list": []}[mode]})
            return
        installed = params["installed"]
        send({"id": key, "result": {"extension": "ignored"} if mode == "manage-extension" else {}})
        return
    if method == "stickers.clip":
        send({"id": key, "result": {"path": os.path.join(cache[params["account_id"]], "clip.webm")}})
        return
    if method == "stickers.thumb":
        send({"id": key, "result": {"path": os.path.join(cache[params["account_id"]], "thumbnail.png")}})
        return
    if method in ("stickers.recent", "stickers.favorites"):
        rows = [{"id": "issued.static", "format": "static"}]
        if mode != "choice-none":
            rows[0]["pack_id"] = "issued.pack"
        if mode == "choice-bad-suffix":
            rows = [dict(rows[0], id=f"issued.static.{n}") for n in range(201)]
            rows[-1]["pack_id"] = ""
        send({"id": key, "result": {"stickers": rows}})
        return
    if method != "stickers.send":
        send({"id": key, "result": {}})
        return
    if mode in ("denied", "unknown-marker"):
        data = {"code": "FORBIDDEN"}
        if mode == "unknown-marker":
            data["outcome"] = "unknown"
        send({"id": key, "error": {"code": -32005, "message": "private-detail", "data": data}})
        return
    message = {"id": "42", "chat_id": params["chat_id"], "direction": "out",
               "sent_at": "2026-11-30T00:00:00Z", "media": {"kind": "sticker", "sticker": {"format": "static"}}}
    for field in ("topic_id", "reply_to"):
        if field in params:
            message[field] = params[field]
    if "topic_id" in params and "reply_to" not in params:
        message["reply_to"] = {"message_id": params["topic_id"]}
    if mode == "channel-sender":
        message["sender_id"] = params["chat_id"]
    if mode == "wrong-peer":
        message["chat_id"] = "foreign"
    if mode == "wrong-topic":
        message["topic_id"] = "foreign"
    if mode == "wrong-reply":
        message["reply_to"] = {"message_id": "999"}
    if mode == "wrong-kind":
        message["media"]["kind"] = "document"
    if mode == "bad-id":
        message["id"] = "local:42"
    if mode == "oversize":
        message["text"] = "x" * (128 * 1024)
    send({"id": key, "result": {"message": message}})

for line in sys.stdin:
    frame = json.loads(line)
    method, key, params = frame.get("method"), frame.get("id"), frame.get("params", {})
    if method == "$/cancelRequest":
        trace({"cancel": params["id"]})
        continue  # Actual held native work survives caller cancellation.
    if key is None:
        continue
    if method == "initialize":
        send({"id": key, "result": {"api_version": "1.3.0", "plugin_version": "0.0.1", "capabilities": {"stickers.play": True, "stickers": mode != "search-only", "stickers.search": mode != "no-search", "stickers.favorites": True, "stickers.send": mode != "no-send", "stickers.manage": mode != "no-manage"}}})
    elif method == "account.start":
        cache[params["account_id"]] = params["cache_dir"]
        send({"id": key, "result": {}})
        body = {"account_id": params["account_id"], "state": "connected"}
        if mode != "unknown-self":
            body["me"] = {"id": "self"}
        send({"method": "status", "params": body})
    elif method in ("account.stop", "shutdown", "ping"):
        send({"id": key, "result": {}})
    elif method == "messages.fetch_recent":
        command = params["chat_id"]
        if command == "hold":
            hold = True
        elif command == "release":
            hold = False
            for item in list(held.values()):
                held.pop(item["id"])
                finish(item)
        elif command == "known-self":
            send({"method": "status", "params": {"account_id": params["account_id"], "state": "connected", "me": {"id": "self"}}})
        elif command == "self-change":
            send({"method": "status", "params": {"account_id": params["account_id"], "state": "connected", "me": {"id": "other"}}})
        send({"id": key, "result": {"messages": []}})
    else:
        trace({"method": method, "params": params})
        if hold:
            held[key] = frame
        else:
            finish(frame)
