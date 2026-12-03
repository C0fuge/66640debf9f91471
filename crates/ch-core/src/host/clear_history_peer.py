"""Cloud-only isolated ADR0071 peer. Offline synthetic account; native mode uses SDK/Telethon."""
import asyncio
import importlib.util
import json
import os
import sys
import threading

MODE = os.environ.get("CH_TEST_CLEAR_MODE", "valid")
LOG = os.environ["CH_TEST_CLEAR_LOG"]
held = {}
PROOF = "a" * 64
CHAT = "-42"


def emit(raw):
    print(raw, flush=True)


def response(rid, result):
    return json.dumps({"jsonrpc": "2.0", "id": rid, "result": result}, separators=(",", ":"))


def message(params):
    return {"id": "11", "chat_id": params.get("to_chat_id", params.get("chat_id")),
            "direction": "out", "sent_at": "2026-01-01T00:00:00.000Z", "text": "Synthetic"}


def native_error(rid):
    """Keep the real SDK/MTProto work in this owned process until it exits."""
    bridge = os.environ["CH_TEST_TELEGRAM_BRIDGE"]
    sys.path.insert(0, os.path.dirname(bridge))
    spec = importlib.util.spec_from_file_location("ordinary_send_native", bridge)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)

    def captured(frame):
        assert frame["id"] == rid and "error" in frame
        with open(LOG, "a", encoding="utf-8") as target:
            target.write(json.dumps({"method": "native_sender_held", "id": rid}) + "\n")
        emit(json.dumps(frame))

    # The helper does not close its original sender after reporting SDK waiter
    # loss. This daemon's entire event loop and held receive remain within the
    # actual Host-owned child; only its observed exit/drain can release them.
    threading.Thread(target=lambda: asyncio.run(module.retain_unmarked_send_error(
        MODE.removeprefix("native_"), rid, captured)), daemon=True).start()


def result(rid, method, params):
    if method == "messages.send":
        return {"message": message(params)}
    if method == "messages.forward":
        return {"messages": [message(params)]}
    if method == "scheduled.send_now":
        return {}
    if method == "group.preview_join_by_link":
        return {"chat_id": "-1000000000042", "title": "Synthetic", "about": "", "kind": "supergroup", "state": "eligible", "can_join": True}
    if method == "chats.clear_history":
        review = dict(params["review"])
        return {"clear_history": {"version": 1, **review}}
    meta = {"version": 1, "can_clear": True, "kind": "basicGroup", "boundary_id": "10",
            "peer_label": "Synthetic group", "proof_id": PROOF, "read_id": rid}
    if MODE == "unavailable":
        meta.update(can_clear=False, kind=None, boundary_id=None, peer_label=None, proof_id=None, read_id=None)
    elif MODE == "wrong_read":
        meta["read_id"] = rid + 1
    elif MODE == "bad_boundary":
        meta["boundary_id"] = "0"
    value = {"conversation": {"id": CHAT, "kind": "group", "title": "Synthetic group", "is_forum": False,
            "ext": {"telegram": {"clear_history": meta, "unrelated": "preserved"}}}}
    if MODE == "wrong_chat":
        value["conversation"]["id"] = "-43"
    elif MODE == "missing_metadata":
        value["conversation"]["ext"]["telegram"].pop("clear_history")
    return value


def raw_variant(rid, method, params, action):
    ordinary_errors = {"cancelled": (-32800, "CANCELLED"), "timeout": (-32007, "TIMEOUT"), "network": (-32006, "NETWORK")}
    if action in ordinary_errors:
        numeric, code = ordinary_errors[action]
        return json.dumps({"jsonrpc": "2.0", "id": rid, "error": {"code": numeric, "message": "Synthetic ordinary error", "data": {"code": code}}})
    if action == "outcome_unknown":
        return json.dumps({"jsonrpc": "2.0", "id": rid, "error": {"code": -32603, "message": "Synthetic unknown", "data": {"code": "INTERNAL", "reason": "outcome_unknown"}}})
    value = result(rid, method, params)
    if action == "new_boundary":
        value["conversation"]["ext"]["telegram"]["clear_history"]["boundary_id"] = "11"
    if action == "bare":
        value = {}
    elif action == "wrong_send_shape":
        value = {"messages": []}
    elif action == "wrong_send_method":
        value = {"messages": [message(params)]} if method == "messages.send" else {"message": message(params)}
    elif action == "wrong_send_target":
        messages = [value["message"]] if "message" in value else value["messages"]
        messages[-1]["chat_id"] = "-43"
    elif action == "wrong_tuple":
        value["clear_history"]["boundary_id"] = "11"
    elif action == "wrong_proof":
        value["clear_history"]["proof_id"] = "b" * 64
    elif action == "wrong_read":
        value["clear_history"]["read_id"] += 1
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
        phase, action = params["phase"], params["action"]
        if action == "barrier":
            pass
        elif action == "retained_read_alias":
            original = params["read_id"]
            emit('{"jsonrpc":"2.0","id":' + str(original) + 'e0,"method":"foreign","result":{}}')
        elif action == "cross_family":
            first, second = params["first"], params["second"]
            emit('{"jsonrpc":"2.0","id":' + str(first) + ',"id":' + str(second) + 'e0,"method":"foreign","result":{}}')
        else:
            entries = [(key, value) for key, value in held.items() if value[0] == phase and ("request_id" not in params or key == params["request_id"])]
            original, (original_method, original_params) = entries[0]
            emit(raw_variant(original, original_method, original_params, action))
            if action in ("release", "new_boundary"):
                held.pop(original)
        emit(response(rid, {}))
    elif method == "initialize":
        caps = {"chat.get": True, "chat.clear": {"revoke": False, "review_profile": 1}, "group.join_by_link": True, "group.join_by_link.preview": True, "forward": True, "scheduled": True}
        if MODE == "old":
            api = "1.10.0"
        else:
            api = "1.11.0"
        if MODE == "truthy":
            caps["chat.clear"] = True
        emit(response(rid, {"api_version": api, "capabilities": caps}))
    elif method == "account.start":
        emit(response(rid, {}))
        emit(json.dumps({"jsonrpc": "2.0", "method": "status", "params": {"account_id": "owner", "state": "connected",
                              "me": {"id": "1", "display_name": "Synthetic self"}}}))
    elif method in ("chats.get", "chats.clear_history", "group.preview_join_by_link", "messages.send", "messages.forward", "scheduled.send_now"):
        held[rid] = (method, params)
        if method == "messages.send" and MODE.startswith("native_"):
            native_error(rid)
    else:
        emit(response(rid, {}))
        if method == "shutdown":
            break
