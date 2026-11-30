"""Synthetic actual NDJSON peer: no SDK, messenger, sessions or real data."""
import json
import os
import sys

mode = sys.argv[1]
pending = {}


def send(value):
    print(json.dumps({"jsonrpc": "2.0", **value}), flush=True)


def trace(value):
    with open(os.environ["CH_BOT_TRACE"], "a", encoding="utf-8") as stream:
        stream.write(json.dumps(value) + "\n")


def status(account, me="self"):
    body = {"account_id": account, "state": "connected"}
    if me is not None:
        body["me"] = {"id": me}
    send({"method": "status", "params": body})


def finish(frame):
    method, p, key = frame["method"], frame["params"], frame["id"]
    if method in ("lookup.username", "lookup.phone"):
        contact = {"id": "self" if mode == "self-bot" else "bot", "display_name": "Literal <bot>",
                   "is_bot": mode != "nonbot", "is_deleted": mode == "deleted-bot",
                   "phone": None, "ext": {"token": "private-secret"}, "avatar_path": "/private/avatar"}
        send({"id": key, "result": {"contact": contact}})
    elif method == "bots.commands":
        if mode in ("denied", "unknown-marker"):
            send({"id": key, "error": {"code": -32000, "message": "private-secret", "data": {"code": "NOT_SUPPORTED", "outcome": "unknown"} if mode == "unknown-marker" else {"code": "NOT_SUPPORTED"}}})
            return
        commands = [{"command": "literal_command", "description": "Literal <description> & text"}]
        if mode == "empty-commands":
            commands = []
        if mode == "duplicate-commands":
            commands *= 2
        if mode == "wide-command":
            commands[0]["command"] = "x" * 4097
        if mode == "empty-command":
            commands[0]["command"] = ""
        if mode == "many-commands":
            commands = [{"command": str(i), "description": ""} for i in range(129)]
        if mode == "large-commands":
            commands = [{"command": str(i), "description": "x" * 4096} for i in range(40)]
        send({"id": key, "result": {} if mode == "missing-commands" else {"commands": commands, "ext": "private-secret"}})
    elif method == "replies.list":
        if mode == "denied":
            send({"id": key, "error": {"code": -32000, "message": "private-secret", "data": {"code": "NOT_SUPPORTED"}}})
            return
        cursor = p.get("cursor")
        index = int(cursor.removeprefix("native-private-")) if cursor else 0
        peer = "discussion" if mode == "broadcast" else "chat"
        if mode == "peer-change" and index:
            peer = "foreign-discussion"
        rows = [{"id": "reply-" + str(index), "chat_id": peer, "topic_id": "topic", "direction": "in", "sent_at": "1969-12-31T23:59:59.999Z",
                 "sender_name": "Literal <sender>", "text": "😀 literal <reply>", "entities": [{"type": "bold", "offset": 0, "length": 2}],
                 "media": {"kind": "document", "filename": "Literal <file>", "has_spoiler": True, "path": "/private/cache", "thumb_path": "/private/thumb"},
                 "sender_id": "private-sender-id", "reply_to": {"message_id": "private-root-id"}, "ext": {"token": "private-secret"}}]
        next_cursor = None if index >= 2 else "native-private-" + str(index + 1)
        if mode == "empty-more" and index == 0:
            rows = []
        if mode == "duplicate-page" and index:
            rows[0]["id"] = "reply-0"
        if mode == "cursor-cycle" and index == 1:
            next_cursor = "native-private-1"
        if mode == "wrong-peer":
            rows[0]["chat_id"] = "foreign"
        if mode == "numeric-date":
            rows[0]["sent_at"] = -1  # App milliseconds are not the native Timestamp wire.
        if mode == "bad-direction":
            rows[0]["direction"] = "unknown"
        if mode == "bad-entity":
            rows[0]["entities"][0] = {"type": "bold", "offset": 1, "length": 1}
        if mode == "root-in-page":
            rows[0]["id"] = p["message_id"]
        if mode == "wide-page":
            rows *= 33
        if mode == "large-page":
            rows[0]["text"] = "x" * (128 * 1024)
        if mode == "budget":
            next_cursor = "native-private-" + str(index + 1)
            rows = [{"id": f"reply-{index}-{i}", "chat_id": peer, "direction": "in", "sent_at": "1970-01-01T00:00:00.000Z"} for i in range(32)]
        result = {"messages": rows, "thread_chat_id": peer, "next_cursor": next_cursor}
        if mode == "missing-peer":
            result.pop("thread_chat_id")
        send({"id": key, "result": result})
    else:
        raise AssertionError(method)


for line in sys.stdin:
    frame = json.loads(line)
    method, key, params = frame.get("method"), frame.get("id"), frame.get("params", {})
    if method == "$/cancelRequest":
        trace({"cancel": params["id"]})
        continue  # Cancellation is not native completion.
    if key is None:
        continue
    if method == "initialize":
        caps = {name: True for name in ("lookup.username", "lookup.phone", "bots.commands", "replies.list")}
        if mode == "no-caps":
            caps.update({"bots.commands": False, "replies.list": False})
        send({"id": key, "result": {"api_version": "1.0.0", "plugin_version": "0.0.1", "capabilities": caps}})
    elif method == "account.start":
        send({"id": key, "result": {}})
        status(params["account_id"], None if mode == "unknown-self" else "self")
    elif method in ("account.stop", "ping", "shutdown"):
        send({"id": key, "result": {}})
    elif method == "messages.fetch_recent":
        if params["chat_id"] == "fixture-release":
            for held in list(pending.values()):
                pending.pop(held["id"])
                finish(held)
        elif params["chat_id"] == "fixture-new-self":
            status(params["account_id"], "different-self")
        send({"id": key, "result": {"messages": []}})
    else:
        trace({"method": method, "params": params})
        if mode == "hold:" + method:
            pending[key] = frame
        else:
            finish(frame)
