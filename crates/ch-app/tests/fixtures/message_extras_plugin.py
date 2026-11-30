"""Isolated NDJSON observation peer; no SDK, credentials or messenger access."""
import json
import os
import sys

mode = sys.argv[1]
pending = {}


def send(value):
    print(json.dumps({"jsonrpc": "2.0", **value}), flush=True)


def trace(value):
    with open(os.environ["CH_EXTRA_TRACE"], "a", encoding="utf-8") as stream:
        stream.write(json.dumps(value) + "\n")


def status(account, me="self"):
    value = {"account_id": account, "state": "connected"}
    if me is not None:
        value["me"] = {"id": me}
    send({"method": "status", "params": value})


def finish(frame):
    method, key = frame["method"], frame["id"]
    if mode in ("denied", "unknown-marker"):
        send({"id": key, "error": {"code": -32000, "message": "private-secret", "data": {"code": "NOT_SUPPORTED", **({"outcome": "unknown"} if mode == "unknown-marker" else {})}}})
        return
    if method == "messages.seen_by":
        users = [{"user_id": "9223372036854775807", "name": "Literal <reader> & text", "at": "1969-12-31T23:59:59.999Z"}, {"user_id": "2"}]
        if mode == "empty":
            users = []
        if mode == "zero-date":
            users[0]["at"] = "1970-01-01T00:00:00.000Z"
        if mode == "duplicate":
            users.append(users[0])
        if mode in ("zero-id", "negative-id", "overflow-id", "leading-id", "foreign-id"):
            users[0]["user_id"] = {"zero-id": "0", "negative-id": "-1", "overflow-id": "9223372036854775808", "leading-id": "01", "foreign-id": "local:1"}[mode]
        if mode == "bad-date":
            users[0]["at"] = "not-a-date"
        if mode == "many-readers":
            users = [{"user_id": str(i + 1)} for i in range(4097)]
        if mode == "large-name":
            users[0]["name"] = "x" * (1024 * 1024)
        if mode == "large-projection":
            users = [{"user_id": str(i + 1), "name": "<" * 250} for i in range(4096)]
        result = {"users": users, "ext": {"secret": "private-secret"}}
        if mode == "missing":
            result.pop("users")
        if mode == "null":
            result["users"] = None
    elif method == "messages.translate":
        result = {"text": "😀 Literal <translation> & text", "entities": [{"type": "bold", "offset": 0, "length": 2}], "ext": {"secret": "private-secret"}}
        if mode == "empty":
            result = {"text": "", "entities": []}
        if mode in ("missing", "null"):
            result.pop("text")
            if mode == "null":
                result["text"] = None
        if mode == "empty-entities":
            result["entities"] = None
        if mode == "large-text":
            result["text"] = "x" * (256 * 1024 + 1)
        if mode == "many-entities":
            result["entities"] *= 1025
        if mode == "split-surrogate":
            result["entities"][0].update(offset=1, length=1)
        if mode == "overflow-span":
            result["entities"][0].update(offset=18446744073709551615, length=2)
        if mode == "unknown-entity":
            result["entities"][0]["type"] = "future-private-markup"
        if mode == "large-extra":
            result["entities"][0]["url"] = "x" * 4097
        if mode == "large-projection":
            result["text"] = "\x01" * (256 * 1024)
            result["entities"] = []
        if mode == "observed-language":
            result["from_language"] = "pt-BR"
        if mode == "und-language":
            result["from_language"] = "und"
        if mode in ("bad-language", "wide-language"):
            result["from_language"] = "<private>" if mode == "bad-language" else "x" * 129
    else:
        raise AssertionError(method)
    send({"id": key, "result": result})


for line in sys.stdin:
    frame = json.loads(line)
    method, key, params = frame.get("method"), frame.get("id"), frame.get("params", {})
    if method == "$/cancelRequest":
        trace({"cancel": params["id"]})
        continue  # A caller's cancellation is not a native operation's settlement.
    if key is None:
        continue
    if method == "initialize":
        caps = {"seen_by": mode != "no-caps", "translate": mode != "no-caps"}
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
            status(params["account_id"], "replacement-self")
        send({"id": key, "result": {"messages": []}})
    else:
        trace({"method": method, "params": params})
        if mode == "hold:" + method:
            pending[key] = frame
        else:
            finish(frame)
