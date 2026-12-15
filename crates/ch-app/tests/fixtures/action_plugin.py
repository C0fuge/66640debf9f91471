"""Synthetic NDJSON plugin for application-action ownership and failure tests.

No SDK, platform network, credentials, real sessions or external state.
"""
import json
import os
import sys
from pathlib import Path

mode = sys.argv[1]
caps = {key: True for key in ("edit", "delete", "delete.for_me", "pin", "unpin", "send.entities", "messages.get", "polls.vote", "polls.close")}
if mode.startswith("without-"):
    caps[mode.removeprefix("without-")] = False
if mode.startswith("create-poll-"):
    caps["polls.create"] = {"max_options": 4}
    if mode.startswith("create-poll-mode-"):
        caps["polls.create"].update(anonymous=True, multiple=True, quiz=True)
    caps["topics"] = True
text_schedule = mode.startswith("text-schedule-")
if text_schedule and mode != "text-schedule-unsupported":
    caps["send.schedule"] = {"fixture": True} if mode == "text-schedule-params" else True
text_count = 0
silent_disabled = Path(os.environ["CH_ACTION_TRACE"] + ".silent-off") if mode.startswith("text-silent-") else None
if silent_disabled is not None:
    if silent_disabled.exists():
        if silent_disabled.read_text(encoding="utf-8") == "params":
            caps["send.silent"] = {"fixture": True}
    elif mode != "text-silent-unsupported":
        caps["send.silent"] = True
sequence = 0


def write(frame):
    print(json.dumps({"jsonrpc": "2.0", **frame}), flush=True)


def echo(method, params):
    global sequence
    sequence += 1
    key = f"event-{sequence}"
    write({"id": key, "method": method, "params": params})
    for raw in sys.stdin:
        frame = json.loads(raw)
        if frame.get("id") == key and "method" not in frame:
            assert "error" not in frame, frame
            with open(os.environ["CH_ACTION_TRACE"], "a", encoding="utf-8") as trace:
                trace.write(json.dumps({"echo": sequence}) + "\n")
            return
        handle(frame)


def handle(frame):
    global text_count
    method, params, key = frame.get("method"), frame.get("params", {}), frame.get("id")
    if method is None or key is None:
        return
    if method == "initialize":
        write({"id": key, "result": {"api_version": "1.0.0", "plugin_version": "0.0.1", "capabilities": caps}})
        return
    if method in ("ping", "account.start", "account.stop", "shutdown"):
        write({"id": key, "result": {}})
        connected_text = silent_disabled is not None and (mode != "text-silent-offline" or silent_disabled.exists())
        if method == "account.start" and (mode.startswith("create-poll-") or connected_text or text_schedule):
            write({"method": "status", "params": {"account_id": params["account_id"], "state": "connected",
                  "me": {"id": "1", "display_name": "Fixture owner"}}})
        if method == "shutdown" and (silent_disabled is not None or text_schedule):
            sys.exit(0)
        return
    with open(os.environ["CH_ACTION_TRACE"], "a", encoding="utf-8") as trace:
        trace.write(json.dumps({"method": method, "params": params}) + "\n")
    if method == "messages.send" and text_schedule:
        assert caps["send.schedule"] is True and "silent" not in params
        if mode == "text-schedule-lost":
            write({"id": key, "error": {"code": -32006, "message": "Fixture lost final response",
                                       "data": {"code": "NETWORK", "reason": "outcome_unknown"}}})
            return
        scheduled = {"id": "42", "chat_id": params["chat_id"], "direction": "out",
                     "sent_at": params["schedule_at"], "text": params["text"], "is_scheduled": True}
        for field in ("topic_id", "reply_to", "entities"):
            if field in params:
                scheduled[field] = params[field]
        if mode == "text-schedule-immediate":
            scheduled["is_scheduled"] = False
        elif mode == "text-schedule-wrong-date":
            scheduled["sent_at"] = "2026-01-01T00:00:00Z"
        elif mode == "text-schedule-wrong-topic":
            scheduled["topic_id"] = "foreign"
        elif mode == "text-schedule-photo":
            scheduled["media"] = {"kind": "photo"}
        elif mode == "text-schedule-forward":
            scheduled["forward_from"] = {"chat_id": "original-source", "message_id": "33"}
        elif mode == "text-schedule-good":
            scheduled["link_preview"] = {"url": "https://example.test", "title": "Fixture preview",
                                         "media": {"kind": "photo"}}
        write({"id": key, "result": {"message": scheduled}})
        return
    if method == "messages.send" and silent_disabled is not None:
        assert "silent" not in params or (params["silent"] is True and "send.silent" in caps), params
        text_count += 1
        if mode == "text-silent-lost":
            write({"id": key, "error": {"code": -32006, "message": "Fixture lost final response",
                                       "data": {"code": "NETWORK", "reason": "outcome_unknown"}}})
            return
        message = {"id": str(70 + text_count), "chat_id": params["chat_id"], "direction": "out",
                   "sent_at": "2026-11-01T00:00:00.000Z", "text": params["text"]}
        for field in ("topic_id", "reply_to", "silent"):
            if field in params:
                message[field] = params[field]
        write({"id": key, "result": {"message": message}})
        return
    if mode in ("denied", "unknown"):
        write({"id": key, "error": {"code": -32000, "message": "sensitive fixture payload", "data": {
            "code": "FORBIDDEN" if mode == "denied" else "NETWORK", "reason": "sensitive fixture payload"}}})
        return
    if method == "polls.create" and mode.startswith("create-poll-"):
        if mode == "create-poll-lost":
            write({"id": key, "error": {"code": -32006, "message": "Fixture lost final response", "data": {"code": "NETWORK"}}})
            return
        question = "Foreign" if mode == "create-poll-foreign" else params["question"]
        poll = {"id": "fixture-poll", "question": question, "anonymous": params.get("anonymous", True),
                "multiple": params.get("multiple", False),
                "quiz": params.get("quiz", False) and mode != "create-poll-mode-wrong",
                "options": [{"id": str(index), "text": option} for index, option in enumerate(params["options"])]}
        if mode == "create-poll-mode-key":
            poll["options"][0]["correct"] = True
        if mode == "create-poll-mode-explanation":
            poll["solution"] = "Contradictory explanation"
        message = {"id": "created-poll", "chat_id": params["chat_id"], "direction": "out", "sender_id": "1",
                   "sent_at": "2026-11-01T00:00:00.000Z", "poll": poll}
        if "topic_id" in params:
            message["topic_id"] = params["topic_id"]
        write({"id": key, "result": {"message": message}})
        return
    if method in ("polls.vote", "polls.close", "messages.get"):
        poll = {"id": "poll", "question": "Literal <question>", "options": [
            {"id": "a", "text": "First", "chosen": "a" in params.get("option_ids", []), "votes": 1},
            {"id": "b", "text": "Second", "chosen": "b" in params.get("option_ids", [])}],
            "closed": method == "polls.close", "total_voters": 1}
        message = {"id": params["message_id"], "chat_id": params["chat_id"], "direction": "out",
                   "sent_at": "2026-11-01T00:00:00.000Z", "poll": poll}
        if mode.startswith("wrong-"):
            if mode == "wrong-poll":
                poll["id"] = "foreign"
            else:
                message[{"wrong-id": "id", "wrong-chat": "chat_id", "wrong-topic": "topic_id"}[mode]] = "foreign"
        if mode == "no-poll":
            message.pop("poll")
        result = {} if mode == "missing" else {"message": None if mode == "null-message" else message}
        event = ("messages.upsert", {"account_id": params["account_id"], "messages": [message]})
    elif method == "messages.edit":
        message = {"id": params["message_id"], "chat_id": params["chat_id"], "direction": "out",
                   "sent_at": "2026-11-01T00:00:00.000Z", "text": params["text"], "entities": params["entities"],
                   "edited": True, "edited_at": "2026-11-02T00:00:00.000Z"}
        if params["message_id"] == "topic-message":
            message["topic_id"] = "closed"
        if mode.startswith("caption-"):
            assert params["message_id"] == "photo" and "path" not in params
            message["media"] = {"kind": "video" if mode == "caption-wrong-attachment" else "photo"}
            message["grouped_id"] = "album"
        result = {"message": message}
        event = ("message.edited", {"account_id": params["account_id"], "message": message})
        if mode == "missing":
            result = {}
        elif mode.startswith("wrong-"):
            message[{"wrong-id": "id", "wrong-chat": "chat_id", "wrong-topic": "topic_id"}[mode]] = "foreign"
    elif method == "messages.delete":
        result = {}
        event = ("messages.deleted", {"account_id": params["account_id"], "chat_id": params["chat_id"], "message_ids": params["message_ids"]})
    elif method in ("messages.pin", "messages.unpin"):
        result = {}
        message = {"id": params["message_id"], "chat_id": params["chat_id"], "direction": "out",
                   "sent_at": "2026-11-01T00:00:00.000Z", "is_pinned": method == "messages.pin"}
        if params["message_id"] == "topic-message":
            message["topic_id"] = "closed"
        event = ("messages.upsert", {"account_id": params["account_id"], "messages": [message]})
    else:
        raise AssertionError(method)
    if mode == "before":
        echo(*event)
    write({"id": key, "result": result})
    if mode == "after":
        echo(*event)


for line in sys.stdin:
    handle(json.loads(line))
