"""Synthetic raw-wire subprocess. No SDK, application, native or network imports."""
import json
import os
import sys

MODE = os.environ.get("CH_TEST_CREATE_MODE", "valid")
LOG = os.environ["CH_TEST_CREATE_LOG"]
held = None
last_preview = None


def send(rid, result):
    print(json.dumps({"jsonrpc": "2.0", "id": rid, "result": result}), flush=True)


def refuse(rid):
    return {"jsonrpc": "2.0", "id": rid, "error": {
        "code": -32602, "message": "The group was not created.",
        "data": {"code": "INVALID_PARAMS", "group_create": {
            "version": 1, "outcome": "not_created", "basis": "not_dispatched", "retry_safe": False}}}}


def generic_error(rid, variant="valid"):
    # No group_create detail in ANY of these generic settlement regressions.
    error = {"code": -32602, "message": "Synthetic failure", "data": {
        "code": "INVALID_PARAMS", "fixture_extra": {"nested": [1, True, None, {"safe": "value"}]}}}
    if variant == "pair":
        error["code"] = -32005
    elif variant == "missing_data":
        error.pop("data")
    elif variant == "null_data":
        error["data"] = None
    elif variant == "string_data":
        error["data"] = "INVALID_PARAMS"
    elif variant == "array_data":
        error["data"] = [{"code": "INVALID_PARAMS"}]
    elif variant == "missing_data_code":
        error["data"].pop("code")
    elif variant == "null_data_code":
        error["data"]["code"] = None
    elif variant == "number_data_code":
        error["data"]["code"] = -32602
    elif variant == "bool_data_code":
        error["data"]["code"] = True
    elif variant == "object_data_code":
        error["data"]["code"] = {"code": "INVALID_PARAMS"}
    elif variant == "unknown_data_code":
        error["code"] = -32603
        error["data"]["code"] = "UNKNOWN_SYNTHETIC_CODE"
    elif variant == "fractional_code":
        error["code"] = -32602.0
    elif variant == "string_code":
        error["code"] = "-32602"
    elif variant == "missing_code":
        error.pop("code")
    elif variant == "missing_message":
        error.pop("message")
    elif variant == "null_message":
        error["message"] = None
    elif variant != "valid":
        raise AssertionError(variant)
    return json.dumps({"jsonrpc": "2.0", "id": rid, "error": error}, separators=(",", ":"))


for line in sys.stdin:
    request = json.loads(line)
    method = request.get("method")
    if method is None or "id" not in request:
        continue
    rid = request["id"]
    params = request.get("params", {})
    with open(LOG, "a", encoding="utf-8") as target:
        target.write(json.dumps({"method": method, "id": rid}) + "\n")
    if method == "initialize":
        caps = {name: True for name in ("contacts.list", "chat.get", "group.create", "group.create.preview")}
        api = "1.8.0" if MODE == "old" else "1.9.0"
        if MODE.startswith("max_"):
            del caps["contacts.list"]
            caps["group.create"] = {"kinds": ["group"], "review_profile": 2}
            api = "1.18.0"
        if MODE == "truthy":
            caps["group.create.preview"] = {"supported": True}
        send(rid, {"api_version": api, "capabilities": caps})
    elif method == "account.start":
        send(rid, {})
        if MODE.startswith("max_"):
            print(json.dumps({"jsonrpc": "2.0", "method": "contacts.upsert", "params": {
                "account_id": "owner", "contacts": [
                    {"id": "2", "display_name": "Saved Person", "is_contact": True},
                    {"id": "3", "display_name": "Noncontact", "is_contact": False},
                    {"id": "4", "display_name": "Bot", "is_contact": True, "is_bot": True},
                    {"id": "5", "display_name": "Deleted", "is_contact": True, "is_deleted": True},
                ]}}), flush=True)
        print(json.dumps({"jsonrpc": "2.0", "method": "status", "params": {
            "account_id": "owner", "state": "connected", "me": {"id": "1", "display_name": "Synthetic Self"}}}), flush=True)
    elif method == "contacts.list":
        if MODE == "hold_choices":
            held = (rid, method)
        else:
            send(rid, {"contacts": [{"id": "2", "display_name": "Synthetic Person", "is_contact": True, "is_bot": False, "is_deleted": False}]})
    elif method == "group.preview_create":
        if MODE == "hold_preview":
            held = (rid, method)
        else:
            last_preview = rid
            send(rid, {"title": params["title"], "user_id": params["user_id"], "user_label": "Synthetic Person", "kind": "basicGroup", "auto_delete_seconds": 0, "can_create": True})
    elif method == "group.create":
        if MODE in ("refusal", "rejected"):
            error = refuse(rid)
            if MODE == "rejected":
                error["error"]["code"] = -32005
                error["error"]["data"]["code"] = "FORBIDDEN"
                error["error"]["data"]["group_create"]["basis"] = "telegram_rejected"
            print(json.dumps(error), flush=True)
        elif MODE == "generic_error":
            print(generic_error(rid), flush=True)
        elif MODE == "hold" or MODE.startswith("malformed"):
            held = (rid, method)
        else:
            if MODE.startswith("max_"):
                assert params == {"account_id": "owner", "title": "Synthetic", "kind": "group",
                                  "user_ids": ["2"], "x-max-create-review-id": last_preview}
            send(rid, {"chat_id": "-42"})
    elif method == "chats.get":
        action = params.get("fixture_response")
        if held is not None and action:
            parent, phase = held
            if action == "foreign":
                print(json.dumps(refuse(parent + 100000)), flush=True)
            elif action == "invalid":
                raw = json.dumps(refuse(parent), separators=(",", ":"))
                if MODE.startswith("malformed_generic_"):
                    raw = generic_error(parent, MODE.removeprefix("malformed_generic_"))
                elif MODE == "malformed_message":
                    raw = raw.replace("The group was not created.", "Untrusted refusal")
                elif MODE == "malformed_extra":
                    raw = raw.replace('"group_create":{', '"group_create":{"extra":1,')
                elif MODE == "malformed_float":
                    raw = raw.replace('"code":-32602', '"code":-32602.0')
                elif MODE == "malformed_pair":
                    raw = raw.replace('"code":-32602', '"code":-32005')
                elif MODE == "malformed_method":
                    raw = raw.replace('"error":', '"method":"group.preview_create","error":')
                elif MODE == "malformed_success":
                    raw = json.dumps({"jsonrpc": "2.0", "id": parent, "result": {"chat_id": "-42", "unexpected": True}})
                elif MODE == "malformed_id":
                    raw = raw.replace(f'"id":{parent}', f'"id":{parent},"id":{parent}')
                else:
                    raw = raw.replace('"version":1', '"version":1,"version":1')
                print(raw, flush=True)
            elif action == "generic":
                print(generic_error(parent), flush=True)
                held = None
            else:
                if phase == "contacts.list":
                    send(parent, {"contacts": []})
                elif phase == "group.preview_create":
                    send(parent, {"title": "Synthetic", "user_id": "2", "user_label": "Synthetic Person", "kind": "basicGroup", "auto_delete_seconds": 0, "can_create": True})
                else:
                    print(json.dumps(refuse(parent)), flush=True)
                held = None
            send(rid, {})
        elif MODE == "hold_get":
            held = (rid, method)
        else:
            conversation = {"id": "-42", "kind": "group", "title": "Synthetic", "is_forum": False, "member_count": 2, "auto_delete_seconds": 0, "ext": {"unsafe": "discarded"}}
            if MODE.startswith("max_"):
                assert params == {"account_id": "owner", "chat_id": "-42", "x-max-created-group-member": "2"}
                del conversation["auto_delete_seconds"]
                conversation["ext"] = {"max": {"group_create_members": ["1", "3" if MODE == "max_mismatch" else "2"]}}
            if MODE == "wrong_title":
                conversation["title"] = "Different"
            elif MODE == "wrong_ttl":
                conversation["auto_delete_seconds"] = 60
            elif MODE == "wrong_members":
                conversation["member_count"] = 3
            elif MODE == "wrong_kind":
                conversation["kind"] = "channel"
            send(rid, {"conversation": conversation})
    else:
        send(rid, {})
        if method == "shutdown":
            break
