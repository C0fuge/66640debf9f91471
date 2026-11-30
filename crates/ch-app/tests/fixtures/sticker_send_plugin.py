"""Synthetic NDJSON peer for actual App/Core one-attempt tests. No messenger/IO."""
import json
import os
import sys

mode = sys.argv[1]
held = {}
hold = False

def send(value):
    print(json.dumps({"jsonrpc": "2.0", **value}), flush=True)

def trace(value):
    with open(os.environ["CH_STICKER_SEND_TRACE"], "a", encoding="utf-8") as stream:
        stream.write(json.dumps(value) + "\n")

def finish(frame):
    key, method, params = frame["id"], frame["method"], frame.get("params", {})
    if method in ("stickers.recent", "stickers.favorites"):
        send({"id": key, "result": {"stickers": [{"id": "issued.static", "format": "static"}]}})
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
        send({"id": key, "result": {"api_version": "1.3.0", "plugin_version": "0.0.1", "capabilities": {"stickers": True, "stickers.favorites": True, "stickers.send": mode != "no-send"}}})
    elif method == "account.start":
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
        elif command == "self-change":
            send({"method": "status", "params": {"account_id": params["account_id"], "state": "connected", "me": {"id": "other"}}})
        send({"id": key, "result": {"messages": []}})
    else:
        trace({"method": method, "params": params})
        if hold:
            held[key] = frame
        else:
            finish(frame)
