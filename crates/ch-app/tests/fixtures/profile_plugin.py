"""Synthetic profile NDJSON peer; no SDK, network, credentials or sessions."""
import json
import os
import sys

mode = sys.argv[1]
pending = {}


def write(frame):
    print(json.dumps({"jsonrpc": "2.0", **frame}), flush=True)


def record(frame):
    with open(os.environ["CH_PINNED_TRACE"], "a", encoding="utf-8") as trace:
        trace.write(json.dumps(frame) + "\n")


def finish(frame):
    key, params = frame["id"], frame["params"]
    if frame["method"] in ("profile.get", "contacts.info"):
        profile = {"user_id": params.get("user_id", "native-self"), "display_name": "",
                   "first_name": "Literal <user> 😀", "bio": "<script>not markup</script>",
                   "birthday": "--02-03", "common_chats_count": 18446744073709551615,
                   "status": {"state": "future-state", "last_seen_at": "1969-12-31T23:59:59.999Z"},
                   "avatar_path": "/fixture/private/avatar", "ext": {"token": "private-secret", "access_hash": "secret"}}
        result = {"profile": profile}
        if mode == "foreign-profile":
            profile["user_id"] = "foreign"
        elif mode == "invalid-id":
            profile["user_id"] = "local:provisional"
        elif mode == "malformed":
            profile["display_name"] = None
        elif mode == "missing-profile":
            result = {}
        elif mode == "null-profile":
            result["profile"] = None
        elif mode == "invalid-birthday":
            profile["birthday"] = "February 3"
        elif mode == "minimal":
            result["profile"] = {"user_id": profile["user_id"], "display_name": "Observed"}
        elif mode == "unavailable":
            write({"id": key, "error": {"code": -32000, "message": "No user profile", "data": {"code": "NOT_FOUND"}}})
            return
        write({"id": key, "result": result})
        return

    write({"id": key, "result": {"messages": [], "next_cursor": None}})


def handle(frame):
    method, key, params = frame.get("method"), frame.get("id"), frame.get("params", {})
    if method == "$/cancelRequest":
        record({"cancel": params["id"]})
        if mode == "hold-ignore-cancel":
            return
        request = pending.pop(params["id"], None)
        if request is not None:
            write({"id": request["id"], "error": {"code": -32000, "message": "fixture read cancelled",
                    "data": {"code": "CANCELLED"}}})
        return
    if key is None or method is None:
        return
    if method == "initialize":
        write({"id": key, "result": {"api_version": "1.0.0", "plugin_version": "0.0.1",
                "capabilities": {"pins.list": True, "profile": mode != "unsupported", "contacts.info": mode != "unsupported"}}})
    elif method == "account.start":
        record({"start": params["account_id"], "ghost": params["ghost"]})
        write({"id": key, "result": {}})
    elif method in ("ping", "account.stop", "shutdown"):
        write({"id": key, "result": {}})
    elif method == "messages.fetch_recent" and params.get("chat_id") == "fixture-release":
        for request in list(pending.values()):
            pending.pop(request["id"], None)
            finish(request)
        write({"id": key, "result": {"messages": []}})
    elif method in ("pins.list", "profile.get", "contacts.info"):
        record({"method": method, "id": key, "params": params})
        if mode in ("hold", "hold-ignore-cancel"):
            pending[key] = frame
        else:
            finish(frame)
    else:
        raise AssertionError(method)


for line in sys.stdin:
    handle(json.loads(line))
