"""Synthetic App/Core/Host peer. No SDK imports, account data or network."""
import json
import os
import sys

MODE = sys.argv[1]
held = {}
accounts = {}
proofs = set()
cache = {}


def send(**value):
    print(json.dumps({"jsonrpc": "2.0", **value}, separators=(",", ":")), flush=True)


def names(account):
    return accounts.setdefault(account, {"first_name": "Original <literal>", "last_name": "", "bio": "x" * 100 if MODE == "long" else ""})


def profile(account, user="1"):
    value = names(account)
    return {"user_id": user, "display_name": value["first_name"],
            "first_name": value["first_name"], "last_name": value["last_name"] or None,
            "bio": value["bio"] or None, "is_blocked": False, "is_contact": False}


def read(request):
    p, rid = request["params"], request["id"]
    account = p["account_id"]
    value = profile(account, p.get("user_id", "1"))
    if "user_id" not in p:
        editable = MODE != "readonly"
        value["ext"] = {"telegram": {"profile_update": {
            "version": 1, "can_edit": editable,
            "proof_id": f"{rid:064x}" if editable else None,
            "read_id": rid if editable else None,
            "fields": dict(names(account)) if editable else None}}}
        if editable:
            proofs.add((account, f"{rid:064x}", rid))
    send(id=rid, result={"profile": value})


def final(request, malformed=False):
    p, rid = request["params"], request["id"]
    account, review = p["account_id"], p["review"]
    assert (account, review["proof_id"], review["read_id"]) in proofs
    if MODE == "refused":
        send(id=rid, error={"code": -32602, "message": "Synthetic refusal", "data": {
            "code": "INVALID_PARAMS", "profile_update": {"version": 1, **review,
            "phase": "server_refused", "retry_safe": False}}})
        return
    if MODE == "unmarked" and malformed:
        send(id=rid, error={"code": -32603, "message": "private synthetic detail", "data": {"code": "INTERNAL"}})
        return
    for key in names(account):
        if key in p:
            names(account)[key] = p[key]
    result = {"profile": profile(account), "profile_update": {"version": 1, **review}}
    if malformed:
        result["profile_update"]["read_id"] += 1
    send(id=rid, result=result)


for line in sys.stdin:
    request = json.loads(line)
    method, rid, p = request.get("method"), request.get("id"), request.get("params", {})
    with open(os.environ["CH_OWN_PROFILE_APP_TRACE"], "a", encoding="utf-8") as target:
        target.write(json.dumps(request) + "\n")
    if rid is None:
        continue
    if method == "initialize":
        caps = {"profile": True, "profile.edit": {"review_profile": 1, "fields": ["first_name", "last_name", "bio"]},
                "contacts.info": True, "contacts.edit": True, "blocked": True,
                "lookup.username": True, "lookup.phone": True, "profile.photos": True}
        if MODE == "no-cap":
            del caps["profile.edit"]
        send(id=rid, result={"api_version": "1.12.0", "capabilities": caps})
    elif method == "account.start":
        account = p["account_id"]
        cache[account] = p["cache_dir"]
        send(id=rid, result={})
        status = {"account_id": account, "state": "connected"}
        if MODE != "unknown-self":
            status["me"] = {"id": "1", "display_name": "Synthetic self"}
        send(method="status", params=status)
    elif method == "profile.get":
        if MODE == "hold-reads":
            held[rid] = request
        else:
            read(request)
    elif method == "contacts.info":
        read(request)
    elif method in ("lookup.username", "lookup.phone"):
        send(id=rid, result={"contact": {"id": "2", "display_name": "Other literal",
                                      "is_contact": False, "is_bot": False, "is_deleted": False}})
    elif method == "profile.photos":
        send(id=rid, result={"paths": [os.path.join(cache[p["account_id"]], "photo.png")]})
    elif method == "profile.update":
        if MODE in ("hold-final", "malformed-final", "unmarked"):
            held[rid] = request
            if MODE != "hold-final":
                final(request, malformed=True)
        else:
            final(request)
    elif method == "messages.fetch_recent":
        if p.get("chat_id") == "release":
            for request in list(held.values()):
                if request["method"] == "profile.get":
                    read(request)
                else:
                    final(request)
            held.clear()
        elif p.get("chat_id") == "self-aba":
            for user in ("3", "1"):
                send(method="status", params={"account_id": p["account_id"], "state": "connected", "me": {"id": user}})
        send(id=rid, result={"messages": []})
    else:
        send(id=rid, result={})
    if method == "shutdown":
        break
