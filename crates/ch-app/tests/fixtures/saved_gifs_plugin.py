"""Synthetic saved GIF catalog peer for real App/Host and private cache tests."""
import json
from pathlib import Path
import sys

mode, trace_path = sys.argv[1:]
accounts = {}
issued = {}
generation = 0


def emit(**fields):
    print(json.dumps({"jsonrpc": "2.0", **fields}), flush=True)


for line in sys.stdin:
    frame = json.loads(line)
    method, rid, params = frame["method"], frame.get("id"), frame.get("params", {})
    if rid is None:
        continue
    if method == "initialize":
        emit(id=rid, result={"api_version": "1.16.0", "capabilities": {"gifs": True}})
    elif method == "account.start":
        account = params["account_id"]
        accounts[account] = Path(params["cache_dir"])
        emit(id=rid, result={})
        emit(method="status", params={"account_id": account, "state": "connected", "me": {"id": "1"}})
    elif method in ("account.stop", "ping", "shutdown"):
        emit(id=rid, result={})
    elif method == "messages.fetch_recent":
        assert params["chat_id"] == "fixture-reconnect"
        account = params["account_id"]
        issued.pop(account, None)
        emit(method="status", params={"account_id": account, "state": "connecting", "reconnecting": True})
        emit(method="status", params={"account_id": account, "state": "connected", "me": {"id": "1"}})
        emit(id=rid, result={"messages": []})
    elif method == "gifs.list":
        assert params["limit"] == 100
        generation += 1
        identifier = f"{generation:032x}"
        issued[params["account_id"]] = identifier
        row = {"id": identifier, "width": 160, "height": 90, "duration": 2, "mime": "video/mp4",
               "path": "/synthetic/ignored.mp4", "thumb_path": "/synthetic/ignored.png"}
        emit(id=rid, result={"gifs": [row, row] if mode == "duplicate" else [row]})
    elif method in ("gifs.thumb", "gifs.clip"):
        account = params["account_id"]
        assert params["gif_id"] == issued[account]
        with open(trace_path, "a", encoding="utf-8") as trace:
            trace.write(method + "\n")
        filename = "clip.mp4" if method == "gifs.clip" else "thumb.png"
        directory = accounts[account].parent if mode == "foreign-path" else accounts[account]
        emit(id=rid, result={"path": str(directory / filename)})
    else:
        raise AssertionError(method)
