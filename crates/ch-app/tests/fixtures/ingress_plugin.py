"""Isolated stdlib file admission fixture using only its temporary account and trace."""
import hashlib
import json
import os
from pathlib import Path
import sys

roots = {}
sequence = 0


def write(frame):
    print(json.dumps({"jsonrpc": "2.0", **frame}), flush=True)


for line in sys.stdin:
    frame = json.loads(line)
    method = frame.get("method")
    if method is None:
        continue
    key = frame.get("id")
    p = frame.get("params", {})
    if method == "initialize":
        capabilities = json.loads(os.environ["CH_FIXTURE_CAPS"])
        file_capability = capabilities.get("send.file")
        promised = isinstance(file_capability, dict) and file_capability.get("source_release") == "on_success"
        layout = capabilities.get("send.album", {}).get("layout")
        api = "1.18.0" if layout == "single_message" else "1.17.0" if layout == "grouped_messages" else "1.2.0" if promised else "1.0.0"
        if capabilities.get("send.schedule_album") is True:
            api = "1.20.0"
        elif capabilities.get("send.schedule_file") is True:
            api = "1.19.0"
        write({"id": key, "result": {"api_version": api, "plugin_version": "0.0.1",
               "capabilities": capabilities}})
    elif method == "account.start":
        roots[p["account_id"]] = Path(p["state_dir"]).parent / "uploads"
        write({"id": key, "result": {}})
        write({"id": f"status-{key}", "method": "status",
               "params": {"account_id": p["account_id"], "state": "connected"}})
    elif method == "messages.send_file":
        path = Path(p["path"])
        assert path.name == "bytes" and path.parent.parent == roots[p["account_id"]]
        limit = 128 * 1024 if p["kind"] == "video_note" else 4096
        with path.open("rb") as data:
            content = data.read(limit + 1)
        assert len(content) <= limit
        sequence += 1
        trace = {k: v for k, v in p.items() if k != "path"}
        if p["kind"] == "video_note":
            trace["bodyHash"] = hashlib.sha256(content).hexdigest()
        else:
            trace["body"] = content.hex() if p["kind"] == "voice" else content.decode("ascii")
        with open(os.environ["CH_FIXTURE_TRACE"], "a", encoding="utf-8") as out:
            out.write(json.dumps(trace) + "\n")
        if Path(os.environ["CH_FIXTURE_TRACE"]).with_name("lose-reply").is_file():
            sys.exit(0)
        message = {"id": f"fixture-{sequence}", "chat_id": p["chat_id"],
                   "topic_id": p.get("topic_id"), "direction": "out", "sent_at": "2026-01-01T00:00:00.000Z",
                   "text": p.get("caption", ""), "media": {"kind": p["kind"],
                   "filename": p.get("filename"), "bytes": len(content)}}
        if "schedule_at" in p:
            message.update(id=str(800 + sequence), sent_at=p["schedule_at"], is_scheduled=True)
            message["media"]["has_spoiler"] = p.get("spoiler", False)
            if "reply_to" in p and not Path(os.environ["CH_FIXTURE_TRACE"]).with_name("missing-scheduled-file-reply").is_file():
                message["reply_to"] = p["reply_to"]
            if Path(os.environ["CH_FIXTURE_TRACE"]).with_name("wrong-scheduled-file-date").is_file():
                message["sent_at"] = "2026-01-01T00:00:00.000Z"
        if p["kind"] in {"voice", "video_note"}:
            message["media"].update(duration=p["duration"], mime=p["mime"])
            if "reply_to" in p:
                message["reply_to"] = p["reply_to"]
        write({"id": key, "result": {"message": message}})
    elif method == "messages.send_album":
        trace = {"caption": p.get("caption"), "files": []}
        if "silent" in p:
            trace["silent"] = p["silent"]
        if "reply_to" in p:
            trace["replyTo"] = p["reply_to"]["message_id"]
        if "schedule_at" in p:
            trace["scheduleAt"] = p["schedule_at"]
        attachments = []
        messages = []
        reverse_ids = Path(os.environ["CH_FIXTURE_TRACE"]).with_name("mixed-watermark").is_file()
        if layout == "grouped_messages":
            trace["topicId"] = p.get("topic_id")
        for index, item in enumerate(p["items"], 1):
            path = Path(item["path"])
            assert path.name == "bytes" and path.parent.parent == roots[p["account_id"]]
            with path.open("rb") as data:
                content = data.read(4097)
            assert len(content) <= 4096
            kind = item["kind"]
            traced = {"kind": kind, "bytes": content.hex()}
            if layout == "grouped_messages":
                traced["filename"] = item["filename"]
            trace["files"].append(traced)
            attachments.append({"id": f"{kind}:{-index}", "media": {"kind": kind}})
            native_id = (203 - index) if reverse_ids else (200 + index)
            messages.append({"id": str(native_id), "chat_id": p["chat_id"], "topic_id": p.get("topic_id"),
                             "direction": "out", "sent_at": "2026-01-01T00:00:00.000Z",
                             "text": p.get("caption") if index == 1 else "", "grouped_id": "-23",
                             "media": {"kind": kind}})
        with open(os.environ["CH_FIXTURE_TRACE"], "a", encoding="utf-8") as out:
            out.write(json.dumps(trace) + "\n")
        if Path(os.environ["CH_FIXTURE_TRACE"]).with_name("lose-reply").is_file():
            sys.exit(0)
        if layout == "single_message":
            messages = [{"id": "100", "chat_id": p["chat_id"],
                         "direction": "out", "sent_at": "2026-01-01T00:00:00.000Z", "text": p.get("caption"),
                         "ext": {"max": {"attachments": attachments}}}]
        if "replyTo" in trace:
            for message in messages:
                message["reply_to"] = {"message_id": trace["replyTo"]}
        if "schedule_at" in p:
            for message in messages:
                message.update(sent_at=p["schedule_at"], is_scheduled=True)
            if Path(os.environ["CH_FIXTURE_TRACE"]).with_name("partial-scheduled-album").is_file():
                messages.pop()
        write({"id": key, "result": {"messages": messages}})
    elif method in ("ping", "shutdown", "account.stop"):
        write({"id": key, "result": {}})
    elif key is not None:
        write({"id": key, "error": {"code": -32601, "message": "unknown fixture method"}})
