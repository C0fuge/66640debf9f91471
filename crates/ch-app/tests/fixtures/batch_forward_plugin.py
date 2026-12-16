"""Isolated ordinary-forward peer using exact request IDs."""
import json
import os
import sys

mode = sys.argv[1]
forward_count = 0
pending = None


def write(frame):
    print(json.dumps({"jsonrpc": "2.0", **frame}), flush=True)


def acknowledge(request_id, index, params):
    write({"id": request_id, "result": {"messages": [{
        "id": str(40 + index), "chat_id": params["to_chat_id"],
        "direction": "out", "sent_at": "2026-01-01T00:00:00Z", "text": "synthetic forward",
    }]}})


for line in sys.stdin:
    frame = json.loads(line)
    method, request_id = frame.get("method"), frame.get("id")
    params = frame.get("params", {})
    if method == "initialize":
        capabilities = {"forward": True}
        if mode == "drop_author":
            capabilities["forward.drop_author"] = True
        elif mode == "drop_author_params":
            capabilities["forward.drop_author"] = {}
        write({"id": request_id, "result": {
            "api_version": "1.0.0", "plugin_version": "0.0.1",
            "capabilities": capabilities,
        }})
    elif method in ("account.start", "account.stop", "ping", "shutdown"):
        write({"id": request_id, "result": {}})
        if method == "account.start":
            write({"method": "status", "params": {
                "account_id": params["account_id"], "state": "connected",
                "me": {"id": "1", "display_name": "Fixture owner"},
            }})
    elif method == "messages.forward":
        assert pending is None
        forward_count += 1
        with open(os.environ["CH_FORWARD_TRACE"], "a", encoding="utf-8") as trace:
            trace.write(json.dumps(params) + "\n")
        if mode == "refused" and forward_count == 1:
            write({"id": request_id, "error": {
                "code": -32005, "message": "Fixture refusal", "data": {"code": "FORBIDDEN"},
            }})
        elif mode in ("hold", "lost", "malformed") and forward_count == 2:
            pending = (request_id, forward_count, params)
        else:
            acknowledge(request_id, forward_count, params)
    elif method == "messages.fetch_recent":
        assert pending is not None
        assert params["chat_id"] == "fixture-release" and params["limit"] == 1
        write({"id": request_id, "result": {"messages": []}})
        if mode == "lost":
            sys.exit(0)
        if mode == "malformed":
            write({"id": pending[0], "result": {"messages": [{
                "id": "42", "chat_id": "unreviewed", "direction": "out",
                "sent_at": "2026-01-01T00:00:00Z",
            }]}})
        else:
            acknowledge(*pending)
        pending = None
    elif request_id is not None:
        raise AssertionError(f"Unexpected fixture method: {method}")
