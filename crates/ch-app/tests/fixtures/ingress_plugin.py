"""Isolated stdlib file admission fixture using only its temporary account and trace."""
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
        api = "1.18.0" if "send.album" in capabilities else "1.2.0" if promised else "1.0.0"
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
        with path.open("rb") as data:
            content = data.read(4097)
        assert len(content) <= 4096
        sequence += 1
        trace = {k: v for k, v in p.items() if k != "path"}
        trace["body"] = content.decode("ascii")
        with open(os.environ["CH_FIXTURE_TRACE"], "a", encoding="utf-8") as out:
            out.write(json.dumps(trace) + "\n")
        if Path(os.environ["CH_FIXTURE_TRACE"]).with_name("lose-reply").is_file():
            sys.exit(0)
        write({"id": key, "result": {"message": {"id": f"fixture-{sequence}", "chat_id": p["chat_id"],
               "topic_id": p.get("topic_id"), "direction": "out", "sent_at": "2026-01-01T00:00:00.000Z",
               "text": p.get("caption", ""), "media": {"kind": p["kind"],
               "filename": p.get("filename"), "bytes": len(content)}}}})
    elif method == "messages.send_album":
        trace = {"caption": p.get("caption"), "files": []}
        attachments = []
        for index, item in enumerate(p["items"], 1):
            path = Path(item["path"])
            assert path.name == "bytes" and path.parent.parent == roots[p["account_id"]]
            with path.open("rb") as data:
                content = data.read(4097)
            assert len(content) <= 4096
            kind = item["kind"]
            trace["files"].append({"kind": kind, "bytes": content.hex()})
            attachments.append({"id": f"{kind}:{-index}", "media": {"kind": kind}})
        with open(os.environ["CH_FIXTURE_TRACE"], "a", encoding="utf-8") as out:
            out.write(json.dumps(trace) + "\n")
        if Path(os.environ["CH_FIXTURE_TRACE"]).with_name("lose-reply").is_file():
            sys.exit(0)
        write({"id": key, "result": {"messages": [{"id": "100", "chat_id": p["chat_id"],
               "direction": "out", "sent_at": "2026-01-01T00:00:00.000Z", "text": p.get("caption"),
               "ext": {"max": {"attachments": attachments}}}]}})
    elif method in ("ping", "shutdown", "account.stop"):
        write({"id": key, "result": {}})
    elif key is not None:
        write({"id": key, "error": {"code": -32601, "message": "unknown fixture method"}})
