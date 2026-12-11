"""Isolated native wire fixture for direct channel comment review and results."""
import json
import os
import sys
import time
from pathlib import Path

mode = sys.argv[1]
state = Path(os.environ["CH_COMMENT_FIXTURE"])
channel = "-1000000000721"
discussion = "-1000000000722"
root = "301"


def write(key, **body):
    print(json.dumps({"jsonrpc": "2.0", "id": key, **body}), flush=True)


for line in sys.stdin:
    call = json.loads(line)
    key, method, params = call.get("id"), call.get("method"), call.get("params", {})
    if key is None or method is None:
        continue
    if method == "initialize":
        caps = {"comments.send": True, "replies.list": True, "send.entities": True}
        if mode == "nonliteral":
            caps["comments.send"] = {"unreviewed": True}
        write(key, result={"api_version": "1.0.0", "plugin_version": "0.0.1", "capabilities": caps})
    elif method in ("account.start", "account.stop", "ping", "shutdown"):
        write(key, result={})
        if method == "account.start":
            print(json.dumps({"jsonrpc": "2.0", "method": "status", "params": {
                "account_id": "owner", "state": "connected",
                "me": {"id": "41", "display_name": "Fixture owner"}}}), flush=True)
        if method == "shutdown":
            break
    else:
        with (state / "trace").open("a", encoding="utf-8") as trace:
            trace.write(json.dumps({"method": method, "params": params}) + "\n")
        if method == "replies.list":
            assert params["chat_id"] == channel and params["message_id"] == "8"
            if mode == "duplicate-root":
                print('{"jsonrpc":"2.0","id":%d,"result":{"messages":[],"thread_chat_id":"%s","thread_root_message_id":"302","thread_root_message_id":"301"}}' % (key, discussion), flush=True)
                continue
            result = {"messages": [], "thread_chat_id": discussion}
            if mode != "legacy":
                result["thread_root_message_id"] = root
            write(key, result=result)
        elif method == "messages.send":
            assert params["chat_id"] == channel and params["comment_to"] == "8"
            assert params["comment_review"] == {"thread_chat_id": discussion, "root_message_id": root}
            for key_name in ("client_id", "reply_to", "topic_id", "silent", "schedule_at"):
                assert key_name not in params
            if mode == "held":
                (state / "held").touch()
                limit = time.monotonic() + 8
                while not (state / "release").exists() and time.monotonic() < limit:
                    time.sleep(.005)
                assert (state / "release").exists()
            if mode == "lost":
                write(key, error={"code": -32006, "message": "Synthetic unknown",
                                  "data": {"code": "NETWORK", "reason": "outcome_unknown"}})
                continue
            msg = {"chat_id": discussion, "id": "302", "direction": "out", "sent_at": "2026-01-01T00:00:00Z",
                   "text": params["text"], "reply_to": {"chat_id": discussion, "message_id": root}}
            if "entities" in params:
                msg["entities"] = params["entities"]
            if mode == "wrong-root":
                msg["reply_to"]["message_id"] = "303"
            elif mode == "wrong-discussion":
                msg["chat_id"] = "-1000000000723"
            elif mode == "wrong-text":
                msg["text"] = params["text"] + " extra"
            elif mode == "extra-formatting":
                msg["entities"].append({"type": "spoiler", "offset": 2, "length": 5})
            elif mode == "duplicate-formatting":
                msg["entities"].append(msg["entities"][0])
            elif mode == "missing-formatting":
                msg["entities"].clear()
            elif mode in ("detected-url", "duplicate-url", "split-surrogate"):
                if mode == "split-surrogate":
                    span = {"type": "url", "offset": 9, "length": 1}
                else:
                    prefix, url = params["text"].split("https://", 1)
                    span = {"type": "url", "offset": len(prefix.encode("utf-16-le")) // 2,
                            "length": len("https://" + url)}
                msg["entities"].append(span)
                if mode == "duplicate-url":
                    msg["entities"].append(span)
            elif mode == "silent-receipt":
                msg["silent"] = True
            elif mode == "effect-receipt":
                msg["effect_id"] = "12"
            elif mode == "button-receipt":
                msg["buttons"] = []
            elif mode == "bot-receipt":
                msg["via_bot_id"] = "12"
            write(key, result={"message": msg})
        else:
            raise AssertionError(method)
