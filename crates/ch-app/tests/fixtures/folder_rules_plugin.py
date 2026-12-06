"""Synthetic ADR0076 framed App peer; stdlib only, isolated CI data."""
import json
import os
import sys

MODE = os.environ.get("CH_TEST_FOLDER_RULES_MODE", "valid")
LOG = os.environ["CH_TEST_FOLDER_RULES_LOG"]
held = {}


def emit(value):
    print(value if isinstance(value, str) else json.dumps(value, separators=(",", ":")), flush=True)


def response(rid, result):
    return {"jsonrpc": "2.0", "id": rid, "result": result}


def read_result(rid):
    enabled = MODE != "readonly"
    counts = {"included": 1, "pinned": 0, "excluded": 0}
    rules = {"include_kinds": ["contacts"], "exclude_muted": False,
             "exclude_read": False, "exclude_archived": False}
    if MODE == "all_off":
        rules["include_kinds"] = []
    if MODE == "all_on":
        rules = {"include_kinds": ["contacts", "non_contacts", "groups", "channels", "bots"],
                 "exclude_muted": True, "exclude_read": True, "exclude_archived": True}
    if MODE == "no_refs":
        counts["included"] = 0
    elif MODE == "pin_refs":
        counts = {"included": 0, "pinned": 1, "excluded": 0}
    elif MODE == "exclude_refs":
        counts = {"included": 0, "pinned": 0, "excluded": 1}
    elif MODE == "max_refs":
        counts = {"included": 4096, "pinned": 4096, "excluded": 4096}
    return {"version": 1, "can_edit": enabled,
            "folder": {"folder_id": "2", "title": "Original folder", "rules": rules,
                       "reference_counts": counts} if enabled else None,
            "proof_id": ("a" * 64 if MODE == "proof_reuse" else f"{rid:064x}") if enabled else None,
            "read_id": rid if enabled else None}


def complete(rid, action):
    request = held[rid]
    params = request["params"]
    method = request["method"]
    if method == "folders.preview_rules":
        value = response(rid, read_result(rid))
        result = value["result"]
        if action == "read_wrong_folder":
            result["folder"]["folder_id"] = "3"
        elif action == "read_bad_counts":
            result["folder"]["reference_counts"]["included"] = True
        elif action == "read_fraction_counts":
            result["folder"]["reference_counts"]["included"] = 1.0
        elif action == "read_missing_counts":
            del result["folder"]["reference_counts"]
        elif action == "read_null_counts":
            result["folder"]["reference_counts"] = None
        elif action == "read_empty_expression":
            result["folder"]["rules"]["include_kinds"] = []
            result["folder"]["reference_counts"] = {"included": 0, "pinned": 0, "excluded": 1}
        elif action == "read_main_equivalent":
            result["folder"]["rules"]["include_kinds"] = ["contacts", "non_contacts", "groups", "channels", "bots"]
            result["folder"]["rules"]["exclude_archived"] = True
            result["folder"]["reference_counts"] = {"included": 0, "pinned": 0, "excluded": 0}
        elif action == "read_wrong_id":
            result["read_id"] += 1
        elif action == "read_contradiction":
            result["version"] = 2
        elif action == "read_missing":
            del result["read_id"]
        elif action == "read_overbound":
            result["folder"]["reference_counts"]["included"] = 4097
        elif action == "read_labels_overbound":
            result["folder"]["title"] = "L" * 4097
        elif action == "read_false_bad":
            result["can_edit"] = False
    elif method == "folders.list":
        value = response(rid, {"folders": [{"id": "2", "title": "Original", "kind": "custom", "matching": "telegram", "is_shared": False, "position": 0, "chat_ids": ["2"], "rules": {"include_kinds": [], "exclude_muted": False, "exclude_read": False, "exclude_archived": False, "pinned_chat_ids": [], "exclude_chat_ids": []}}]})
    elif method == "profile.photos":
        value = response(rid, {"paths": []})
    else:
        value = response(rid, {"folder_rules": {"version": 1, **params["review"]}})
        if action == "wrong_tuple":
            value["result"]["folder_rules"]["read_id"] += 1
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
        cap = {"review_profile": 1, "fields": ["include_kinds", "exclude_muted", "exclude_read", "exclude_archived"]}
        if MODE in ("bool_cap", "legacy"):
            cap = True
        elif MODE == "extra_cap":
            cap["extra"] = True
        elif MODE == "wrong_fields":
            cap["fields"].reverse()
        emit(response(rid, {"api_version": "1.14.0" if MODE == "old_api" else "1.15.0",
                            "capabilities": {"folders": True, "folders.matching": MODE != "missing_matching",
                                             "folders.rules.preview": MODE != "preview_false", "folders.rules": cap,
                                             "profile.photos": True, "profile": True, "chat.get": True, "folders.manage": True, "folders.edit": True}}))
    elif method == "account.start":
        emit(response(rid, {}))
        emit({"jsonrpc": "2.0", "method": "status", "params": {"account_id": params["account_id"], "state": "connected",
              "me": {"id": "1", "display_name": "Synthetic self"}}})
    elif method == "folders.preview_rules":
        assert set(params) == {"account_id", "folder_id"} and params["folder_id"] == "2"
        if MODE == "hold_reads":
            held[rid] = request
        else:
            emit(response(rid, read_result(rid)))
    elif method == "folders.list":
        held[rid] = request
        if MODE != "hold_legacy":
            emit(response(rid, {"folders": [{"id": "2", "title": "Original", "kind": "custom", "matching": "telegram", "is_shared": False, "position": 0, "chat_ids": ["2"], "rules": {"include_kinds": [], "exclude_muted": False, "exclude_read": False, "exclude_archived": False, "pinned_chat_ids": [], "exclude_chat_ids": []}}]}))
            held.pop(rid)
    elif method in ("folders.rename", "folders.delete", "folders.set_chats"):
        emit(response(rid, {}))
    elif method == "folders.set_rules":
        if MODE == "legacy":
            action = params.get("fixture_ack", "absent")
            body = {} if action == "absent" else {"folder_rules": None if action == "null" else {"version": 1, "proof_id": "a" * 64, "read_id": 1}}
            raw = json.dumps(response(rid, body), separators=(",", ":"))
            if action == "duplicate":
                raw = raw.replace('"read_id":1', '"read_id":1,"read_id":2')
            elif action == "escaped":
                raw = raw.replace('"read_id":1', '"read_id":1,"read\\u005fid":2')
            emit(raw)
        else:
            assert set(params) == {"account_id", "rules", "folder_id", "review"}
            assert params["folder_id"] == "2"
            assert 1 <= len(params["rules"]) <= 4
            assert set(params["rules"]) <= {"include_kinds", "exclude_muted", "exclude_read", "exclude_archived"}
            held[rid] = request
    elif method == "profile.photos":
        held[rid] = request
    elif (method == "chats.get" and params.get("account_id") == "fixture-control"
          and params.get("chat_id") == "-42" and params.get("fixture_folder_rules_control") is True):
        action = params["action"]
        if action == "eof":
            sys.stdout.flush()
            with open(os.devnull, "w") as sink:
                os.dup2(sink.fileno(), sys.stdout.fileno())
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
