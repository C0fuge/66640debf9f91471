"""Cloud-only isolated original profile photo peer: no SDK/network/real account."""
import json
import os
import sys

MODE = os.environ.get("CH_TEST_PHOTO_MODE", "valid")
LOG = os.environ["CH_TEST_PHOTO_LOG"]
held = {}


def emit(raw):
    print(raw, flush=True)


def response(rid, result):
    return json.dumps({"jsonrpc": "2.0", "id": rid, "result": result}, separators=(",", ":"))


def variant(rid, action):
    raw = response(rid, {"paths": ["/synthetic/account-cache/photo.jpg"]})
    if action == "empty":
        return response(rid, {"paths": []})
    if action == "error":
        return json.dumps({"jsonrpc": "2.0", "id": rid, "error": {"code": -32001, "message": "Synthetic", "data": {"code": "NOT_SUPPORTED"}}})
    if action == "no_data":
        return json.dumps({"jsonrpc": "2.0", "id": rid, "error": {"code": -32001, "message": "Synthetic"}})
    if action == "wrong_pair":
        return json.dumps({"jsonrpc": "2.0", "id": rid, "error": {"code": -32603, "message": "Synthetic", "data": {"code": "NOT_SUPPORTED"}}})
    if action == "unknown":
        return json.dumps({"jsonrpc": "2.0", "id": rid, "error": {"code": -32603, "message": "Synthetic", "data": {"code": "NEW_CODE"}}})
    if action == "two":
        return response(rid, {"paths": ["/one", "/two"]})
    if action == "extra":
        return response(rid, {"paths": [], "total": 0})
    if action == "blank":
        return response(rid, {"paths": [" "]})
    if action == "duplicate":
        return raw.replace(f'"id":{rid}', f'"id":{rid},"id":{rid}')
    if action == "alias":
        return raw.replace(f'"id":{rid}', f'"id":{rid}e0')
    if action == "string_alias":
        return raw.replace(f'"id":{rid}', f'"id":"{rid}"')
    if action == "nested_duplicate":
        return raw.replace('"paths":', '"paths":[],"paths":')
    if action == "mixed":
        return raw.replace('"result":', '"method":"foreign","result":')
    return raw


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
        cap = {} if MODE == "object_cap" else MODE != "no_cap"
        emit(response(rid, {"api_version": "1.11.0", "capabilities": {"profile.photos": cap, "chat.get": True, "send.text": True, "contacts.list": True, "group.create": True, "group.create.preview": True}}))
    elif method == "account.start":
        emit(response(rid, {}))
        emit(json.dumps({"jsonrpc": "2.0", "method": "status", "params": {"account_id": "owner", "state": "connected", "me": {"id": "1", "display_name": "Synthetic self"}}}))
    elif method == "contacts.list":
        held[rid] = request
    elif method == "profile.photos":
        assert params == {"account_id": "owner", "user_id": params["user_id"], "limit": 1}
        held[rid] = request
    elif (method == "chats.get"
          and params.get("account_id") == "fixture-control"
          and params.get("chat_id") == "-42"
          and params.get("fixture_profile_photo_control") is True):
        action = params["action"]
        if action == "eof":
            sys.stdout.flush()
            # Replace the actual pipe descriptor, not merely its Python wrapper.
            # The child and original stdin reader remain alive after real EOF.
            with open(os.devnull, "w") as sink:
                os.dup2(sink.fileno(), sys.stdout.fileno())
        elif action == "cross":
            emit('{"jsonrpc":"2.0","id":' + str(params["first"]) + ',"id":' + str(params["second"]) + 'e0,"method":"foreign","result":{}}')
        elif action == "old_alias":
            emit(variant(params["request_id"], "alias"))
        elif action != "barrier":
            original = params.get("request_id", next(iter(held)))
            if held[original]["method"] == "contacts.list" and action == "valid":
                emit(response(original, {"contacts": []}))
            else:
                emit(variant(original, action))
            if action in ("valid", "empty", "error"):
                held.pop(original, None)
        emit(response(rid, {}))
    else:
        emit(response(rid, {}))
        if method == "shutdown":
            break
