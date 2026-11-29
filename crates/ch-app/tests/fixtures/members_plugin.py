"""Synthetic member-read NDJSON peer: no SDK, sessions or network."""
import json
import os
import sys

mode = sys.argv[1]
pending = {}
holding = mode == "hold"


def write(frame):
    print(json.dumps({"jsonrpc": "2.0", **frame}), flush=True)


def record(frame):
    with open(os.environ["CH_PINNED_TRACE"], "a", encoding="utf-8") as trace:
        trace.write(json.dumps(frame) + "\n")


def finish(frame):
    if frame["method"] == "members.list":
        member = {"user": {"id": "native-user", "display_name": "Literal <member> 😀", "is_bot": False,
                          "avatar_path": "/fixture/private/avatar", "phone": "synthetic-private-phone",
                          "ext": {"access_hash": "private-secret"}},
                  "role": "admin", "rank": "Literal <rank>", "joined_at": "1969-12-31T23:59:59.999Z",
                  "invited_by": "private-inviter", "ext": {"rights": "private-rights"}}
        result = {"members": [member], "next_cursor": "opaque-next", "total": 18446744073709551615}
        if mode == "minimal":
            result = {"members": [{"user": {"id": "deleted-user"}, "role": "left"}]}
        elif mode == "empty":
            result = {"members": [], "next_cursor": "empty-page-next"}
        elif mode == "unknown-role":
            member["role"] = "future-role"
        elif mode == "local-user":
            member["user"]["id"] = "local:provisional"
        elif mode == "duplicate":
            result["members"].append(member)
        elif mode == "oversized":
            result["members"].append({"user": {"id": "second-user"}, "role": "member"})
        elif mode == "missing-members":
            result.pop("members")
        elif mode == "null-members":
            result["members"] = None
        elif mode == "invalid-total":
            result["total"] = -1
        elif mode == "empty-cursor":
            result["next_cursor"] = ""
        elif mode == "long-cursor":
            result["next_cursor"] = "x" * 4097
        elif mode == "forbidden":
            write({"id": frame["id"], "error": {"code": -32003, "message": "Members unavailable",
                   "data": {"code": "FORBIDDEN"}}})
            return
    elif frame["method"] == "profile.get":
        result = {"profile": {"user_id": "native-self", "display_name": "Observed"}}
    else:
        result = {"messages": []}
    write({"id": frame["id"], "result": result})


def handle(frame):
    global holding
    method, key, params = frame.get("method"), frame.get("id"), frame.get("params", {})
    if method == "$/cancelRequest":
        record({"cancel": params["id"]})
        return  # Real peer deliberately ignores cancellation until explicit release.
    if method is None or key is None:
        return
    if method == "initialize":
        write({"id": key, "result": {"api_version": "1.0.0", "plugin_version": "0.0.1",
              "capabilities": {"members": mode != "unsupported", "pins.list": True, "profile": True}}})
    elif method == "account.start":
        record({"start": params["account_id"], "ghost": params["ghost"]})
        write({"id": key, "result": {}})
    elif method in ("ping", "account.stop", "shutdown"):
        write({"id": key, "result": {}})
    elif method == "messages.fetch_recent" and params.get("chat_id") == "fixture-release":
        holding = False
        for request in list(pending.values()):
            pending.pop(request["id"])
            finish(request)
        write({"id": key, "result": {"messages": []}})
    elif method in ("members.list", "pins.list", "profile.get"):
        record({"method": method, "params": params})
        if holding:
            pending[key] = frame
        else:
            finish(frame)
    else:
        raise AssertionError(method)


for line in sys.stdin:
    handle(json.loads(line))
