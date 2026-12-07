"""Synthetic ADR0075 framed Host peer; stdlib only, isolated CI data."""
import fcntl
import json
import os
import sys

MODE = os.environ.get("CH_TEST_PINNED_ORDER_MODE", "valid")
LOG = os.environ["CH_TEST_PINNED_ORDER_LOG"]
held = {}


def emit(value):
    print(value if isinstance(value, str) else json.dumps(value, separators=(",", ":")), flush=True)


def response(rid, result):
    return {"jsonrpc": "2.0", "id": rid, "result": result}


def read_result(rid):
    enabled = MODE != "readonly"
    return {"version": 1, "can_reorder": enabled,
            "items": [{"chat_id": "1", "label": "Saved", "kind": "savedMessages"},
                      {"chat_id": "2", "label": "Bot", "kind": "bot"},
                      {"chat_id": "-42", "label": "Group", "kind": "basicGroup"},
                      {"chat_id": "-1000000000042", "label": "Channel", "kind": "broadcast"}]
            if enabled else [], "proof_id": ("a" * 64 if MODE == "proof_reuse" else f"{rid:064x}") if enabled else None,
            "read_id": rid if enabled else None}


def complete(rid, action):
    request = held[rid]
    params = request["params"]
    method = request["method"]
    if method == "chats.preview_pinned_order":
        value = response(rid, read_result(rid))
        result = value["result"]
        if action == "read_wrong_self":
            result["items"][0]["chat_id"] = "3"
        elif action == "read_wrong_kind":
            result["items"][2]["kind"] = "user"
        elif action == "read_duplicate_peer":
            result["items"][2]["chat_id"] = "2"
        elif action == "read_wrong_id":
            result["read_id"] += 1
        elif action == "read_contradiction":
            result["version"] = 2
        elif action == "read_missing":
            del result["read_id"]
        elif action == "read_overbound":
            result["items"] += [{"chat_id": str(10 + n), "label": "Other", "kind": "user"} for n in range(65)]
        elif action == "read_labels_overbound":
            for item in result["items"]:
                item["label"] = "L" * 32768
        elif action == "read_false_bad":
            result["can_reorder"] = False
    elif method == "profile.photos":
        value = response(rid, {"paths": []})
    else:
        value = response(rid, {"pinned_order": {"version": 1, **params["review"]}})
        if action == "wrong_tuple":
            value["result"]["pinned_order"]["read_id"] += 1
        elif action == "unmarked":
            value = {"jsonrpc": "2.0", "id": rid, "error": {"code": -32001, "message": "Synthetic error", "data": {"code": "NOT_SUPPORTED"}}}
        elif action == "empty":
            value["result"] = {}
        elif action == "false":
            value["result"] = False
        elif action == "later_state":
            value["result"] = read_result(params["review"]["read_id"])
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
    if action == "read_frame_padding":
        raw = raw[:-1] + " " * (132 * 1024) + "}"
    emit(raw)
    if action == "valid":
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
        cap = {"review_profile": 1, "folder": "inbox", "force": False}
        if MODE in ("bool_cap", "legacy"):
            cap = True
        elif MODE == "extra_cap":
            cap["extra"] = True
        elif MODE == "force_true":
            cap["force"] = True
        elif MODE == "folder_archive":
            cap["folder"] = "archive"
        emit(response(rid, {"api_version": "1.13.0" if MODE == "old_api" else "1.14.0",
                            "capabilities": {"chat.reorder_pinned.preview": MODE != "preview_false", "chat.reorder_pinned": cap,
                                             "profile.photos": True, "profile": True, "chat.get": True}}))
    elif method == "account.start":
        emit(response(rid, {}))
        emit({"jsonrpc": "2.0", "method": "status", "params": {"account_id": "owner", "state": "connected",
              "me": {"id": "1", "display_name": "Synthetic self"}}})
    elif method == "chats.preview_pinned_order":
        assert params == {"account_id": "owner", "folder_id": None}
        if MODE == "hold_reads":
            held[rid] = request
        else:
            emit(response(rid, read_result(rid)))
    elif method == "chats.reorder_pinned":
        if MODE == "legacy":
            action = params.get("fixture_ack", "absent")
            body = {} if action == "absent" else {"pinned_order": None if action == "null" else {"version": 1, "proof_id": "a" * 64, "read_id": 1}}
            raw = json.dumps(response(rid, body), separators=(",", ":"))
            if action == "duplicate":
                raw = raw.replace('"read_id":1', '"read_id":1,"read_id":2')
            elif action == "escaped":
                raw = raw.replace('"read_id":1', '"read_id":1,"read\\u005fid":2')
            emit(raw)
        else:
            assert set(params) == {"account_id", "chat_ids", "folder_id", "review"}
            assert params["folder_id"] is None and params["account_id"] == "owner"
            assert params["chat_ids"] == ["-1000000000042", "1", "-42", "2"]
            held[rid] = request
    elif method == "profile.photos":
        held[rid] = request
    elif (method == "chats.get" and params.get("account_id") == "fixture-control"
          and params.get("chat_id") == "-42" and params.get("fixture_pinned_order_control") is True):
        action = params["action"]
        if action == "eof":
            sys.stdout.flush()
            with open(os.devnull, "w") as sink:
                os.dup2(sink.fileno(), sys.stdout.fileno())
            if params.get("hold_exit") is True:
                # The Host must see stdout EOF and close stdin before the
                # test can check ownership with the original child still alive.
                sys.stdin.read()
                with open(LOG, "a", encoding="utf-8") as target:
                    target.write(json.dumps({"method": "fixture.eof_draining"}) + "\n")
                with open(LOG + ".eof", "a+b") as gate:
                    fcntl.flock(gate, fcntl.LOCK_EX)
                break
        elif action == "old_alias":
            emit(response(params["request_id"], read_result(params["request_id"])))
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
