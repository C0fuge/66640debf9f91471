"""Isolated ADR0070 raw-wire peer: stdlib only, synthetic data, no network."""
import json
import os
import sys

MODE = os.environ.get("CH_TEST_JOIN_MODE", "valid")
# Explicit test rendezvous: the following control frame must traverse the same
# Host writer before this original response is released. No elapsed-time guess.
BARRIER = MODE.startswith("barrier_")
MODE = MODE.removeprefix("barrier_")
MAX_PROFILE = MODE.startswith("max_")
LOG = os.environ["CH_TEST_JOIN_LOG"]
CHAT = "-42" if MAX_PROFILE else "-1000000000042"
held = None
held_many = []
setup_phase = None
setup_id = None
setup_reply = None


def emit(rid, raw):
    global setup_reply
    if rid == setup_id:
        assert setup_reply is None
        setup_reply = raw
    else:
        print(raw, flush=True)


def send(rid, result):
    emit(rid, json.dumps({"jsonrpc": "2.0", "id": rid, "result": result}))


def preview():
    result = {"chat_id": CHAT, "title": "Synthetic", "about": "", "kind": "supergroup", "state": "eligible", "can_join": True}
    if MAX_PROFILE:
        result["kind"] = "broadcast"
    if MODE == "already":
        result.update(state="already_member", can_join=False)
    elif MODE.startswith("unavailable") and MODE != "unavailable_id":
        result.update(state="unavailable", can_join=False, chat_id=None, kind=None,
                      title=None if MODE.endswith("null") else "Synthetic", about=None if MODE.endswith("null") else "")
    elif MODE == "false_eligible":
        result["can_join"] = False
    elif MODE == "true_already":
        result["state"] = "already_member"
    elif MODE == "missing_about":
        result.pop("about")
    elif MODE == "unknown_state":
        result["state"] = "ELIGIBLE"
    elif MODE == "partial":
        result["chat_id"] = None
    elif MODE == "unavailable_id":
        result.update(state="unavailable", can_join=False)
    return result


def conversation():
    if MAX_PROFILE:
        return {"conversation": {"id": CHAT, "kind": "channel", "title": "Synthetic", "about": "",
                "ext": {"max": {"group_metadata": {"kind": "broadcast", "can_edit_title": False,
                                                               "can_edit_about": False}, "group_join_member": "1"}}}}
    result = {"conversation": {"id": CHAT, "kind": "group", "title": "Synthetic", "about": "", "is_forum": False,
        "is_scam": False, "is_restricted": False,
        "ext": {"telegram": {"group_metadata": {"kind": "supergroup", "can_edit_title": False, "can_edit_about": False},
                              "exported_invite": "https://t.me/+SyntheticPrivateBearer"}}}}
    if MODE == "wrong_title":
        result["conversation"]["title"] = "Different"
    elif MODE == "wrong_kind":
        result["conversation"]["kind"] = "channel"
    elif MODE == "wrong_metadata":
        result["conversation"]["ext"]["telegram"]["group_metadata"]["kind"] = "basicGroup"
    return result


def refusal(rid):
    return {"jsonrpc": "2.0", "id": rid, "error": {"code": -32602, "message": "This action did not join the group.",
        "data": {"code": "INVALID_PARAMS", "group_join": {"version": 1, "outcome": "not_performed", "basis": "not_dispatched", "retry_safe": False}}}}


def generic(rid, variant="valid"):
    error = {"code": -32602, "message": "https://t.me/+SyntheticPrivateBearer", "data": {"code": "INVALID_PARAMS", "fixture_extra": {"nested": [{"safe": True}]}}}
    if variant == "missing_data":
        error.pop("data")
    elif variant == "null_data":
        error["data"] = None
    elif variant == "missing_code":
        error["data"].pop("code")
    elif variant == "unknown_code":
        error["data"]["code"] = "UNKNOWN_SYNTHETIC_CODE"
    elif variant == "pair":
        error["code"] = -32005
    elif variant == "float_code":
        error["code"] = -32602.0
    raw = json.dumps({"jsonrpc": "2.0", "id": rid, "error": error}, separators=(",", ":"))
    if variant == "nested_duplicate":
        raw = raw.replace('"safe":true', '"safe":true,"safe":false')
    return raw


def phase_result(phase):
    if phase == "group.preview_join_by_link":
        return preview()
    if phase == "chats.get":
        return conversation()
    return {"chat_id": CHAT, "pending": MODE == "max_pending"}


def malformed(rid, phase):
    variant = MODE.removeprefix("malformed_")
    if variant.startswith("generic_"):
        return generic(rid, variant.removeprefix("generic_"))
    raw = json.dumps({"jsonrpc": "2.0", "id": rid, "result": phase_result(phase)}, separators=(",", ":"))
    if variant == "duplicate":
        return raw.replace(f'"id":{rid}', f'"id":{rid},"id":{rid}')
    if variant == "aliases":
        return raw.replace(f'"id":{rid}', f'"id":{rid}.0')
    if variant == "exponent":
        return raw.replace(f'"id":{rid}', f'"id":{rid}e0')
    if variant == "mixed":
        return raw.replace('"result":', '"method":"foreign","result":')
    if variant == "pending":
        return raw.replace('"pending":false', '"pending":true')
    if variant == "missing_chat":
        return raw.replace(f'"chat_id":"{CHAT}",', '')
    if variant == "nested":
        return generic(rid, "nested_duplicate")
    if variant.startswith("refusal_"):
        raw = json.dumps(refusal(rid), separators=(",", ":"))
        if variant == "refusal_message":
            return raw.replace("This action did not join the group.", "https://t.me/+SyntheticPrivateBearer")
        if variant == "refusal_extra":
            return raw.replace('"group_join":{', '"group_join":{"extra":true,')
        if variant == "refusal_duplicate":
            return raw.replace('"version":1', '"version":1,"version":1')
        if variant == "refusal_pair":
            return raw.replace('"code":-32602', '"code":-32005')
    raise AssertionError(variant)


for line in sys.stdin:
    request = json.loads(line)
    method = request.get("method")
    if method is None or "id" not in request:
        continue
    rid = request["id"]
    params = request.get("params", {})
    # Fixture-only control rides the same allowed read-only transport route.
    # Keep its diagnostic identity distinct from actual canonical chat reads.
    if method == "chats.get" and params.get("fixture_setup") is True:
        method = "x-fixture.setup"
    # Never record params, results, errors, URL or bearer fingerprint.
    with open(LOG, "a", encoding="utf-8") as target:
        target.write(json.dumps({"method": method, "id": rid}) + "\n")
    if method == setup_phase:
        setup_phase, setup_id = None, rid
    if method == "x-fixture.setup":
        # Only shared successful Host setup opts in. Raw negative tests and
        # App's held-frame controls keep their original response paths.
        if params["action"] == "arm":
            assert setup_phase is None and setup_id is None and setup_reply is None
            assert params["phase"] in ("group.preview_join_by_link", "group.join_by_link", "chats.get")
            setup_phase = params["phase"]
        else:
            assert params["action"] == "release"
            assert setup_phase is None and setup_id is not None and setup_reply is not None
            # Reading this later frame proves the original positive write and
            # flush settled in the same Host writer. Preserve its exact reply.
            print(setup_reply, flush=True)
            setup_id, setup_reply = None, None
        send(rid, {})
    elif method == "initialize":
        caps = {name: True for name in ("chat.get", "group.join_by_link", "group.join_by_link.preview")}
        if MAX_PROFILE:
            caps["group.join_by_link"] = {"review_profile": 2}
        if MODE == "truthy":
            caps["group.join_by_link.preview"] = {"supported": True}
        version = "1.17.0" if MAX_PROFILE else "1.9.0" if MODE == "old" else "1.10.0"
        send(rid, {"api_version": version, "capabilities": caps})
    elif method == "account.start":
        send(rid, {})
        print(json.dumps({"jsonrpc": "2.0", "method": "status", "params": {"account_id": "owner", "state": "connected", "me": {"id": "1", "display_name": "Synthetic Self"}}}), flush=True)
    elif method in ("group.preview_join_by_link", "group.join_by_link"):
        if BARRIER or MODE in ("hold_preview", "hold_two_previews") and method == "group.preview_join_by_link" or method == "group.join_by_link" and (MODE == "hold" or MODE.startswith("malformed_")):
            held = (rid, method)
            if MODE == "hold_two_previews":
                held_many.append(held)
        elif method == "group.join_by_link" and MODE == "refusal":
            emit(rid, json.dumps(refusal(rid)))
        elif method == "group.join_by_link" and MODE == "generic_error":
            emit(rid, generic(rid))
        else:
            send(rid, phase_result(method))
    elif method == "chats.get":
        action = params.get("fixture_response")
        if action == "unsent_completion":
            original = params["fixture_id"]
            if params.get("fixture_refusal"):
                print(json.dumps(refusal(original)), flush=True)
            else:
                send(original, phase_result(params["fixture_phase"]))
            send(rid, {})
        elif held is not None and action:
            parent, phase = held
            if action == "invalid_many":
                first, second = held_many
                raw = json.dumps({"jsonrpc": "2.0", "id": first[0], "result": preview()}, separators=(",", ":"))
                raw = raw.replace(f'"id":{first[0]}', f'"id":{first[0]},"id":{second[0]}e0')
                print(raw, flush=True)
            elif action == "invalid":
                print(malformed(parent, phase), flush=True)
            elif action == "foreign":
                print(json.dumps(refusal(parent + 100000)), flush=True)
            elif action == "opposite":
                print(json.dumps({"jsonrpc": "2.0", "id": parent, "method": "fixture.independent", "params": {}}), flush=True)
            elif action == "generic":
                print(generic(parent), flush=True)
                held = None
            else:
                # Correct original phase shape: a generic barrier's response is
                # independent of the held original targeted read/preview/final.
                send(parent, phase_result(phase))
                held = None
            send(rid, {})
        elif MODE == "hold_get" or MAX_PROFILE and BARRIER:
            held = (rid, method)
        else:
            send(rid, conversation())
    else:
        send(rid, {})
        if method == "shutdown":
            break
