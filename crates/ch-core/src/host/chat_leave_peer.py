"""Cloud-only isolated original leave peer. No real account or network client."""
import json
import os
import sys

MODE = os.environ.get("CH_TEST_LEAVE_MODE", "valid")
MAX_PROFILE = MODE.startswith("max-")
LOG = os.environ["CH_TEST_LEAVE_LOG"]
held = {}
CHAT = "-42"


def emit(raw):
    print(raw, flush=True)


def response(rid, result):
    return json.dumps({"jsonrpc": "2.0", "id": rid, "result": result}, separators=(",", ":"))


def result(rid, method, params):
    if method == "messages.send":
        return {"message": {"id": "11", "chat_id": params["chat_id"], "direction": "out", "sent_at": "2026-01-01T00:00:00.000Z", "text": "Synthetic"}}
    if method == "group.preview_join_by_link":
        return {"chat_id": "-1000000000042", "title": "Synthetic", "about": "", "kind": "supergroup", "state": "eligible", "can_join": True}
    if method == "chats.leave":
        assert set(params) == {"account_id", "chat_id", "delete", "review"}
        assert params["delete"] is False and set(params["review"]) == {"proof_id", "read_id"}
        return {"chat_leave": {"version": 1, **params["review"]}}
    metadata = {"version": 1, "can_leave": True, "kind": "basicGroup", "peer_label": "Synthetic group", "proof_id": format(rid, "064x"), "read_id": rid}
    if MODE == "unavailable":
        metadata.update(can_leave=False, kind=None, peer_label=None, proof_id=None, read_id=None)
    elif MODE == "wrong_read":
        metadata["read_id"] = rid + 1
    elif MODE == "bad_kind":
        metadata["kind"] = "dm"
    namespace = "max" if MAX_PROFILE and MODE != "max-foreign" else "telegram"
    value = {"conversation": {"id": CHAT, "kind": "group", "title": "Synthetic group", "is_forum": False, "ext": {namespace: {"chat_leave": metadata, "unrelated": "preserved"}}}}
    if MODE == "wrong_chat":
        value["conversation"]["id"] = "-43"
    elif MODE == "missing_metadata":
        value["conversation"]["ext"]["telegram"].pop("chat_leave")
    return value


def variant(rid, method, params, action):
    if action in {"cancelled", "timeout", "network"}:
        numeric, code = {"cancelled": (-32800, "CANCELLED"), "timeout": (-32007, "TIMEOUT"), "network": (-32006, "NETWORK")}[action]
        return json.dumps({"jsonrpc": "2.0", "id": rid, "error": {"code": numeric, "message": "Synthetic", "data": {"code": code}}})
    value = result(rid, method, params)
    if action == "new_boundary":
        value["conversation"]["ext"]["telegram"]["chat_leave"]["proof_id"] = "c" * 64
    elif action == "bare":
        value = {}
    elif action in {"wrong_kind", "wrong_proof"}:
        value["chat_leave"]["proof_id"] = "b" * 64
    elif action == "wrong_read":
        value["chat_leave"]["read_id"] += 1
    raw = response(rid, value)
    if action == "duplicate":
        raw = raw.replace(f'"id":{rid}', f'"id":{rid},"id":{rid}')
    elif action == "alias":
        raw = raw.replace(f'"id":{rid}', f'"id":{rid}.0')
    elif action == "exponent":
        raw = raw.replace(f'"id":{rid}', f'"id":{rid}e0')
    elif action == "mixed":
        raw = raw.replace('"result":', '"method":"foreign","result":')
    elif action == "nested_duplicate":
        raw = raw.replace('"version":1', '"version":1,"version":1')
    return raw


for line in sys.stdin:
    request = json.loads(line)
    method = request.get("method")
    if method is None or "id" not in request:
        continue
    rid = request["id"]
    params = request.get("params", {})
    control = method == "chats.get" and params.get("fixture_setup") is True
    with open(LOG, "a", encoding="utf-8") as target:
        target.write(json.dumps({"method": "fixture_control" if control else method, "id": rid}) + "\n")
    if control:
        action = params["action"]
        if action == "barrier":
            pass
        elif action == "retained_read_alias":
            emit('{"jsonrpc":"2.0","id":' + str(params["read_id"]) + 'e0,"method":"foreign","result":{}}')
        elif action == "cross_family":
            emit('{"jsonrpc":"2.0","id":' + str(params["first"]) + ',"id":' + str(params["second"]) + 'e0,"method":"foreign","result":{}}')
        else:
            entries = [(key, value) for key, value in held.items() if value[0] == params["phase"] and ("request_id" not in params or key == params["request_id"])]
            original, (original_method, original_params) = entries[0]
            emit(variant(original, original_method, original_params, action))
            if action in {"release", "new_boundary"}:
                held.pop(original)
        emit(response(rid, {}))
    elif method == "initialize":
        caps = {"chat.get": True, "chat.leave": {"review_profile": 1, "delete": False, "kinds": ["basicGroup", "supergroup", "broadcast"]}, "group.join_by_link": True, "group.join_by_link.preview": True}
        version = "1.12.0" if MODE == "old" else "1.13.0"
        if MAX_PROFILE:
            caps["chat.leave"] = {"review_profile": 2, "delete": False, "kinds": ["basicGroup", "broadcast"]}
            version = "1.17.0"
        if MODE == "truthy":
            caps["chat.leave"] = True
        emit(response(rid, {"api_version": version, "capabilities": caps}))
    elif method == "account.start":
        emit(response(rid, {}))
        emit(json.dumps({"jsonrpc": "2.0", "method": "status", "params": {"account_id": "owner", "state": "connected", "me": {"id": "1", "display_name": "Synthetic self"}}}))
    elif method in {"chats.get", "chats.leave", "group.preview_join_by_link", "messages.send"}:
        held[rid] = (method, params)
    else:
        emit(response(rid, {}))
        if method == "shutdown":
            break
