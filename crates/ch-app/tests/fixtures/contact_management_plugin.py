"""Synthetic actual NDJSON user-control peer: no sessions, SDK or messenger."""
import json
import os
import sys
mode = sys.argv[1]
pending = {}
blocked = {"peer", "listed-second", "listed-third"}
contact_member = mode in ("existing", "hidden-existing")


def send(value):
    print(json.dumps({"jsonrpc": "2.0", **value}), flush=True)


def trace(value):
    with open(os.environ["CH_USERS_TRACE"], "a", encoding="utf-8") as stream:
        stream.write(json.dumps(value) + "\n")


def status(account, me="self"):
    body = {"account_id": account, "state": "connected"}
    if me is not None:
        body["me"] = {"id": me}
    send({"method": "status", "params": body})


def finish(frame):
    global contact_member
    method, p, key = frame["method"], frame["params"], frame["id"]
    if method in ("lookup.username", "lookup.phone"):
        user = "self" if mode == "self-result" else "peer"
        result = {"contact": {"id": user, "display_name": "Literal <contact>", "first_name": "Native name", "last_name": "", "username": "observed-alias",
                              "phone": None, "is_contact": contact_member, "is_deleted": mode == "deleted-result", "is_bot": False,
                              "avatar_path": "/fixture/private/avatar", "ext": {"credential": "private-secret"}}}
        if mode == "unknown-membership":
            result["contact"].pop("is_contact")
        if mode == "empty-result":
            result = {}
        if mode in ("conversation", "both-result", "bad-kind"):
            result["conversation"] = {"id": "group", "kind": "dm" if mode == "bad-kind" else "group", "title": "Literal <group>", "avatar_path": "/fixture/private/photo"}
            if mode != "both-result":
                result.pop("contact")
        if mode == "bad-id":
            result["contact"]["id"] = "local:invented"
        send({"id": key, "result": result})
    elif method == "contacts.set":
        if mode in ("denied", "hidden-existing"):
            send({"id": key, "error": {"code": -32005, "message": "Private native refusal", "data": {"code": "NOT_SUPPORTED"}}})
            return
        if mode == "unknown-marker":
            send({"id": key, "error": {"code": -32005, "message": "Private native uncertainty", "data": {"code": "FORBIDDEN", "outcome": "unknown"}}})
            return
        contact_member = p["add"]
        send({"id": key, "result": [] if mode == "bad-empty" else {"extension": "allowed"}})
    elif method in ("contacts.info", "profile.get"):
        user = p.get("user_id", "self")
        profile = {"user_id": user, "display_name": "Literal <user>", "is_blocked": user in blocked,
                   "phone": "private-phone", "is_contact": contact_member, "avatar_path": "/fixture/private/avatar", "ext": {"token": "private-secret"}}
        if mode == "unknown-membership":
            profile.pop("is_contact")
        if mode == "unknown-blocked":
            profile.pop("is_blocked")
        send({"id": key, "result": {"profile": profile}})
    elif method == "contacts.common_chats":
        chats = [{"id": "group", "kind": "group", "title": "Literal <group>", "is_forum": False,
                  "avatar_path": "/fixture/private/photo", "ext": {"token": "private-secret"}}]
        if mode == "bad-common":
            chats[0]["kind"] = "private"
        send({"id": key, "result": {"conversations": chats[:p["limit"]]}})
    elif method == "blocked.list":
        if mode == "non-user":
            send({"id": key, "error": {"code": -32000, "message": "Private non-user peer detail", "data": {"code": "NOT_SUPPORTED"}}})
            return
        cursor = p.get("cursor")
        if mode == "infinite":
            index = int(cursor or "0")
            ids, next_cursor = ["listed-" + str(index)], str(index + 1)
        elif cursor is None:
            ids, next_cursor = [user for user in ("peer", "listed-second") if user in blocked][:p["limit"]], "A"
            if mode == "empty-more":
                ids = []
        elif cursor == "A":
            ids, next_cursor = ["peer" if mode == "duplicate-page" else "listed-third"], "B"
        else:
            ids, next_cursor = [], None
        if mode == "list-self":
            ids = ["self"]
        rows = [{"id": user, "display_name": "Literal <blocked>", "username": "observed",
                 "phone": "private-phone", "avatar_path": "/fixture/private/avatar", "ext": {"token": "private-secret"}} for user in ids]
        if mode == "minimal":
            rows = [{"id": user} for user in ids]
        send({"id": key, "result": {"contacts": rows, "next_cursor": next_cursor}})
    elif method == "blocked.set":
        if mode == "unknown-marker":
            send({"id": key, "error": {"code": -32005, "message": "Private user mutation detail", "data": {"code": "FORBIDDEN", "outcome": "unknown"}}})
            return
        if mode == "denied":
            send({"id": key, "error": {"code": -32005, "message": "Private user mutation detail", "data": {"code": "FORBIDDEN"}}})
            return
        if p["blocked"]:
            blocked.add(p["user_id"])
        else:
            blocked.discard(p["user_id"])
        send({"id": key, "result": [] if mode == "bad-empty" else {"extension": "allowed"} if mode == "extended-empty" else {}})
    else:
        raise AssertionError(method)


for line in sys.stdin:
    frame = json.loads(line)
    method, key, params = frame.get("method"), frame.get("id"), frame.get("params", {})
    if method == "$/cancelRequest":
        trace({"cancel": params["id"]})
        continue  # Do not pretend the native operation settled.
    if key is None:
        continue
    if method == "initialize":
        caps = {name: True for name in ("profile", "contacts.info", "common_chats", "blocked", "lookup.username", "lookup.phone", "contacts.edit")}
        if mode == "no-caps":
            caps.update(common_chats=False, blocked=False, **{"contacts.edit": False})
        send({"id": key, "result": {"api_version": "1.0.0", "plugin_version": "0.0.1", "capabilities": caps}})
    elif method == "account.start":
        send({"id": key, "result": {}})
        status(params["account_id"], None if mode == "unknown-self" else "self")
    elif method in ("ping", "account.stop", "shutdown"):
        send({"id": key, "result": {}})
    elif method == "messages.fetch_recent":
        if params["chat_id"] == "fixture-release":
            for held in list(pending.values()):
                pending.pop(held["id"])
                finish(held)
        elif params["chat_id"] == "fixture-new-self":
            status(params["account_id"], "different-self")
        elif params["chat_id"] == "fixture-restore-self":
            status(params["account_id"], "self")
        send({"id": key, "result": {"messages": []}})
    else:
        trace({"method": method, "params": params})
        if mode == "hold:" + method:
            pending[key] = frame
        else:
            finish(frame)
