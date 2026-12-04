"""Synthetic original profile-photo peer; no SDK, sessions or messenger network."""
import json
import os
import sys

mode = sys.argv[1]
cache = None
pending = {}
self_id = "opaque" if mode == "nonnumeric-self" else "1"


def send(**value):
    print(json.dumps({"jsonrpc": "2.0", **value}), flush=True)


def photo(request):
    p = request["params"]
    assert p == {"account_id": "owner", "user_id": p["user_id"], "limit": 1}
    assert p["user_id"] in ("1", "2")
    path = os.path.join(cache, "photo.png")
    if mode == "foreign-path":
        path = os.path.join(os.path.dirname(cache), "outside.png")
    send(id=request["id"], result={"paths": [] if mode == "empty" else [path]})


for line in sys.stdin:
    request = json.loads(line)
    method, rid, p = request.get("method"), request.get("id"), request.get("params", {})
    with open(os.environ["CH_PROFILE_PHOTOS_TRACE"], "a", encoding="utf-8") as trace:
        trace.write(json.dumps(request) + "\n")
    if rid is None:
        continue
    if method == "initialize":
        caps = {"profile": True, "contacts.info": True, "lookup.username": True, "lookup.phone": True,
                "contacts.edit": True, "blocked": True, "common_chats": True,
                "profile.photos": {} if mode == "object-cap" else mode != "no-cap"}
        send(id=rid, result={"api_version": "1.11.0", "capabilities": caps})
    elif method == "account.start":
        cache = p["cache_dir"]
        send(id=rid, result={})
        status = {"account_id": "owner", "state": "connected"}
        if mode != "unknown-self":
            status["me"] = {"id": self_id, "display_name": "Synthetic self"}
        send(method="status", params=status)
    elif method in ("profile.get", "contacts.info"):
        user = p.get("user_id", self_id)
        if mode == "foreign-own" and method == "profile.get":
            user = "3"
        send(id=rid, result={"profile": {"user_id": user, "display_name": "Literal <person>",
                                      "is_blocked": False, "is_contact": False}})
    elif method in ("lookup.username", "lookup.phone"):
        contact = {"id": "2", "display_name": "Literal <lookup>", "is_contact": False,
                   "is_bot": mode == "bot", "is_deleted": mode == "deleted"}
        if mode == "unknown-bot":
            contact.pop("is_bot")
        if mode == "unknown-deleted":
            contact.pop("is_deleted")
        send(id=rid, result={"contact": contact})
    elif method == "profile.photos":
        if mode in ("hold", "malformed-hold", "unknown-error"):
            pending[rid] = request
            if mode == "malformed-hold":
                send(id=rid, result={"paths": ["/first", "/second"]})
            if mode == "unknown-error":
                send(id=rid, error={"code": -32603, "message": "Synthetic", "data": {"code": "FUTURE_CODE"}})
        elif mode == "refused":
            send(id=rid, error={"code": -32001, "message": "Synthetic unsupported", "data": {"code": "NOT_SUPPORTED"}})
        else:
            photo(request)
    elif method == "messages.fetch_recent":
        action = p.get("chat_id")
        if action == "release":
            for held in list(pending.values()):
                photo(held)
            pending.clear()
        elif action == "self-aba":
            for value in ("3", self_id):
                send(method="status", params={"account_id": "owner", "state": "connected", "me": {"id": value}})
        elif action == "delete":
            send(method="messages.deleted", params={"account_id": "owner", "chat_id": "chat", "message_ids": ["message"]})
        send(id=rid, result={"messages": []})
    else:
        send(id=rid, result={})
    if method == "shutdown":
        break
