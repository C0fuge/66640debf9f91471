"""Synthetic ADR0073 peer for real isolated Host transport tests; no SDK/network."""
import json
import os
import sys

MODE = os.environ.get("CH_TEST_OWN_PROFILE_MODE", "valid")
LOG = os.environ["CH_TEST_OWN_PROFILE_LOG"]
held = {}
names = {"first_name": "Original", "last_name": "Last", "bio": "Bio"}


def emit(value):
    print(value if isinstance(value, str) else json.dumps(value, separators=(",", ":")), flush=True)


def response(rid, result):
    return {"jsonrpc": "2.0", "id": rid, "result": result}


def profile():
    return {"user_id": "1", "display_name": names["first_name"],
            "first_name": names["first_name"],
            "last_name": names["last_name"] or None, "bio": names["bio"] or None}


def read_result(rid):
    value = profile()
    can_edit = MODE != "readonly"
    metadata = {"version": 1, "can_edit": can_edit,
                "proof_id": f"{rid:064x}" if can_edit else None,
                "read_id": rid if can_edit else None,
                "fields": dict(names) if can_edit else None}
    if MODE == "proof_reuse":
        metadata["proof_id"] = "a" * 64
    value["ext"] = {"telegram": {"profile_update": metadata}}
    return {"profile": value}


def complete(rid, action):
    request = held[rid]
    params = request["params"]
    if request["method"] == "profile.get":
        value = response(rid, read_result(rid))
    elif request["method"] == "profile.photos":
        value = response(rid, {"paths": []})
    else:
        review = params["review"]
        if action in ("refused", "server_refused", "unmarked", "wrong_pair", "unknown_code"):
            detail = {"version": 1, **review,
                      "phase": "server_refused" if action == "server_refused" else "before_remote",
                      "retry_safe": False}
            data = {"code": "INVALID_PARAMS" if action == "server_refused" else "NOT_SUPPORTED"}
            numeric = -32602 if action == "server_refused" else -32001
            if action != "unmarked":
                data["profile_update"] = detail
            if action == "wrong_pair":
                numeric = -32603
            if action == "unknown_code":
                data["code"] = "FUTURE_CODE"
            value = {"jsonrpc": "2.0", "id": rid,
                     "error": {"code": numeric, "message": "Synthetic refusal", "data": data}}
        else:
            for key in names:
                if key in params:
                    names[key] = params[key]
            value = response(rid, {"profile": profile(), "profile_update": {"version": 1, **review}})
            if action == "wrong_self":
                value["result"]["profile"]["user_id"] = "2"
            if action == "wrong_fields":
                value["result"]["profile"]["bio"] = "Wrong"
            if action == "wrong_tuple":
                value["result"]["profile_update"]["read_id"] += 1
    if action.startswith("read_"):
        own = value["result"]["profile"]
        metadata = own["ext"]["telegram"]["profile_update"]
        if action == "read_wrong_self":
            own["user_id"] = "2"
        elif action == "read_wrong_id":
            metadata["read_id"] += 1
        elif action == "read_contradiction":
            own["first_name"] = "Contradiction"
        elif action == "read_missing":
            del metadata["fields"]
        elif action == "read_false_bad":
            metadata["can_edit"] = False
    if action == "foreign_id":
        value["id"] += 100000
    raw = json.dumps(value, separators=(",", ":"))
    if action == "duplicate":
        raw = raw.replace(f'"id":{rid}', f'"id":{rid},"id":{rid}')
    elif action == "alias":
        raw = raw.replace(f'"id":{rid}', f'"id":"{rid}"')
    elif action == "nested_duplicate":
        raw = raw.replace('"read_id":', '"read_id":null,"read_id":')
    elif action == "mixed":
        raw = raw.replace('"result":', '"method":"foreign","result":')
    emit(raw)
    if action in ("valid", "refused", "server_refused"):
        held.pop(rid)


for line in sys.stdin:
    request = json.loads(line)
    method = request.get("method")
    if method is None or "id" not in request:
        continue
    rid = request["id"]
    params = request.get("params", {})
    with open(LOG, "a", encoding="utf-8") as target:
        target.write(json.dumps({"method": method, "id": rid, "params": params}) + "\n")
    if method == "initialize":
        cap = {"review_profile": 1, "fields": ["first_name", "last_name", "bio"]}
        if MODE == "bool_cap":
            cap = True
        elif MODE == "extra_cap":
            cap["extra"] = True
        emit(response(rid, {"api_version": "1.11.0" if MODE == "old_api" else "1.12.0",
                            "capabilities": {"profile": True, "profile.edit": cap,
                                             "profile.photos": True, "chat.get": True}}))
    elif method == "account.start":
        emit(response(rid, {}))
        emit({"jsonrpc": "2.0", "method": "status", "params": {"account_id": "owner",
              "state": "connected", "me": {"id": "1", "display_name": "Synthetic self"}}})
    elif method == "profile.get":
        assert params == {"account_id": "owner"}
        if MODE == "hold_reads":
            held[rid] = request
        else:
            emit(response(rid, read_result(rid)))
    elif method in ("profile.update", "profile.photos"):
        held[rid] = request
    elif (method == "chats.get" and params.get("account_id") == "fixture-control"
          and params.get("chat_id") == "-42"
          and params.get("fixture_own_profile_control") is True):
        action = params["action"]
        if action == "eof":
            sys.stdout.flush()
            with open(os.devnull, "w") as sink:
                os.dup2(sink.fileno(), sys.stdout.fileno())
        elif action == "old_alias":
            emit(json.dumps(response(params["request_id"], read_result(params["request_id"]))))
        elif action == "cross":
            emit('{"jsonrpc":"2.0","id":' + str(params["first"]) + ',"id":'
                 + str(params["second"]) + 'e0,"method":"foreign","result":{}}')
        elif action != "barrier":
            complete(params["request_id"], action)
        emit(response(rid, {}))
    else:
        emit(response(rid, {}))
        if method == "shutdown":
            break
