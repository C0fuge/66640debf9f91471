"""Synthetic original Telegram wire for exact pin navigation."""
import json
import os
import sys
import time
from pathlib import Path

root = Path(os.environ["CH_SERVICE_TEST"])
mode = sys.argv[1]


def send(**fields):
    print(json.dumps({"jsonrpc": "2.0", **fields}), flush=True)


for line in sys.stdin:
    request = json.loads(line)
    mid, method, params = request.get("id"), request.get("method"), request.get("params", {})
    if mid is None:
        continue
    result = {}
    if method == "initialize":
        result = {"api_version": "1.0.0", "plugin_version": "0.0.1", "capabilities": {"messages.get": True}}
    elif method == "messages.get":
        assert params == {"account_id": "owner", "chat_id": "-42", "message_id": "10"}
        repeat = mode in ("not-found-then-valid", "wrong-then-valid")
        first = not (root / "get").exists()
        assert first or repeat and not (root / "second-get").exists()
        (root / ("get" if first else "second-get")).write_text(json.dumps(params), encoding="utf-8")
        if mode == "held":
            deadline = time.monotonic() + 8
            while not (root / "release").exists() and time.monotonic() < deadline:
                time.sleep(.005)
            assert (root / "release").exists()
        result = {"message": {"id": "10", "chat_id": "-42", "topic_id": "3" if mode == "foreign" else "2",
                              "direction": "in", "sent_at": "1970-01-01T00:00:10Z", "text": "Original target"}}
        if repeat:
            del result["message"]["topic_id"]
            if first and mode == "not-found-then-valid":
                send(id=mid, error={"code": -32004, "message": "Synthetic original target not found", "data": {"code": "NOT_FOUND"}})
                continue
            if first:
                result["message"]["id"] = "99"
        if mode == "duplicate-result":
            print('{"jsonrpc":"2.0","id":%d,"result":{"message":null},"resu\\u006ct":%s}' % (mid, json.dumps(result)), flush=True)
            continue
        if mode in ("duplicate-chat", "duplicate-topic", "duplicate-id"):
            original, duplicate = {
                "duplicate-chat": ('"chat_id": "-42"', '"chat_id": "-43", "chat_\\u0069d": "-42"'),
                "duplicate-topic": ('"topic_id": "2"', '"topic_id": "3", "topic_\\u0069d": "2"'),
                "duplicate-id": ('"id": "10"', '"id": "99", "\\u0069d": "10"'),
            }[mode]
            frame = json.dumps({"jsonrpc": "2.0", "id": mid, "result": result})
            assert original in frame
            print(frame.replace(original, duplicate), flush=True)
            continue
        if mode == "outbox-echo":
            result["message"].update(direction="out", sent_at="1970-01-01T00:00:20Z",
                                     ext={"telegram": {"client_id": "fixture-pin-attempt", "kept": "metadata"}})
    elif method not in ("account.start", "account.stop", "ping", "shutdown"):
        raise AssertionError(method)
    send(id=mid, result=result)
    if method == "account.start":
        send(method="status", params={"account_id": "owner", "state": "connected",
                                      "me": {"id": "41", "display_name": "Fixture owner"}})
    if method == "shutdown":
        break
