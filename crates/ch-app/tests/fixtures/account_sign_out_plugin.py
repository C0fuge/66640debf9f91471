"""Synthetic framed ADR0077 App peer; stdlib only, isolated CI. No Telegram/file cleanup claim."""
import json
import os
import sys

MODE = os.environ.get("CH_TEST_SIGN_OUT_MODE", "valid")
LOG = os.environ["CH_TEST_SIGN_OUT_LOG"]
held = {}
bundles = {}
callbacks = {}
starts = {}
next_start = 1
next_callback = 1


def note(value):
    with open(LOG, "a", encoding="utf-8") as target:
        target.write(json.dumps(value) + "\n")


def emit(value):
    print(value if isinstance(value, str) else json.dumps(value, separators=(",", ":")), flush=True)


def result(rid, value):
    return {"jsonrpc": "2.0", "id": rid, "result": value}


def preview(rid):
    yes = MODE != "readonly"
    return {"version": 1, "can_sign_out": yes,
            "self": {"user_id": "1", "display_name": "Synthetic self"} if yes else None,
            "proof_id": f"{rid:064x}" if yes else None, "read_id": rid if yes else None}


def callback(final, key=None, action=None):
    global next_callback
    rid = f"p-{next_callback}"
    next_callback += 1
    review = final["params"]["review"]
    account = final["params"]["account_id"]
    if key is None:
        frame = {"jsonrpc": "2.0", "id": rid, "method": "status",
                 "params": {"account_id": account, "state": "auth_required", "reconnecting": False}}
        callbacks[rid] = (final, None)
    else:
        params = {"account_id": account, "key": key,
                  "sign_out": {**review, "final_id": final["id"]}}
        if action == "wrong_tuple":
            params["sign_out"]["final_id"] += 1
        elif action == "unknown_key":
            params["key"] = "foreign"
        elif action == "core_key":
            params["account_id"] = "owner/settings"
        frame = {"jsonrpc": "2.0", "id": rid, "method": "secrets.delete", "params": params}
        callbacks[rid] = (final, key)
    raw = json.dumps(frame, separators=(",", ":"))
    if action == "callback_duplicate":
        raw = raw.replace('"read_id":', '"read_id":null,"read_id":')
    elif action == "callback_escaped":
        raw = raw.replace('"final_id":', '"final\\u005fid":null,"final_id":')
    emit(raw)


def advance(final):
    account = final["params"]["account_id"]
    remaining = final.setdefault("fixture_remaining", [key for key in
        ("api_hash", "proxy_username", "proxy_password") if key in bundles[account]])
    if remaining:
        callback(final, remaining.pop(0))
    else:
        callback(final)


def complete(rid, action):
    request = held[rid]
    if request["method"] == "account.preview_sign_out":
        value = result(rid, preview(rid))
        if action == "wrong_self":
            value["result"]["self"]["user_id"] = "2"
        elif action == "wrong_read":
            value["result"]["read_id"] += 1
        elif action == "missing_nullable":
            del value["result"]["proof_id"]
    elif request["method"] == "account.stop":
        value = result(rid, {})
    elif action in ("complete", "wrong_tuple", "unknown_key", "core_key", "callback_duplicate", "callback_escaped"):
        if action == "complete":
            advance(request)
        else:
            callback(request, "api_hash", action)
        return
    elif action == "fake_status":
        callback(request)
        return
    else:
        value = result(rid, {"sign_out": {"version": 1, **request["params"]["review"]}})
        if action == "empty":
            value["result"] = {}
        elif action == "wrong_ack":
            value["result"]["sign_out"]["read_id"] += 1
    raw = json.dumps(value, separators=(",", ":"))
    if action == "duplicate":
        raw = raw.replace(f'"id":{rid}', f'"id":{rid},"id":{rid}')
    elif action == "alias":
        raw = raw.replace(f'"id":{rid}', f'"id":"{rid}"')
    elif action == "nested_duplicate":
        raw = raw.replace('"read_id":', '"read_id":null,"read_id":')
    elif action == "foreign_id":
        raw = raw.replace(f'"id":{rid}', f'"id":{rid + 100000}')
    emit(raw)


for line in sys.stdin:
    request = json.loads(line)
    method = request.get("method")
    rid = request.get("id")
    params = request.get("params", {})
    note({"method": method, "id": rid, "params": params})
    if method is None:
        if rid in starts:
            account = starts.pop(rid)
            assert "result" in request, "original startup status must be ingested"
            note({"startup_status_ack": account, "ok": True})
        elif rid in callbacks:
            final, key = callbacks.pop(rid)
            note({"callback": key or "auth", "ok": "result" in request, "response": request})
            if "result" in request:
                if key is None:
                    emit(result(final["id"], {"sign_out": {"version": 1, **final["params"]["review"]}}))
                else:
                    advance(final)
        continue
    if rid is None:
        continue
    if method == "initialize":
        cap = {"review_profile": 1, "scope": "current_authorization",
               "local_suspend": "disable_cleanup_on_ack", "future_auth_token": "discard"}
        if MODE in ("legacy", "bool_cap"):
            cap = True
        elif MODE == "extra_cap":
            cap["extra"] = True
        elif MODE == "wrong_policy":
            cap["local_suspend"] = "preserve"
        emit(result(rid, {"api_version": "1.15.0" if MODE == "old_api" else "1.16.0",
             "capabilities": {"sign_out": cap, "sign_out.preview": MODE != "preview_false", "chat.get": True, "profile": True}}))
    elif method == "account.start":
        account = params["account_id"]
        bundles[account] = params["secrets"]
        # The original start reply still precedes status. A committed Host
        # snapshot and actual status ingestion use distinct queues; the status
        # ACK lets fixture readiness observe real ingestion, not just one row.
        emit(result(rid, {}))
        status_id = f"startup-status-{next_start}"
        next_start += 1
        starts[status_id] = account
        emit({"jsonrpc": "2.0", "id": status_id, "method": "status", "params": {"account_id": account,
              "state": "connected", "me": {"id": "1", "display_name": "Synthetic self"}}})
    elif method == "account.preview_sign_out":
        assert params == {"account_id": params["account_id"]}
        held[rid] = request
        if MODE != "hold_reads":
            emit(result(rid, preview(rid)))
    elif method == "account.sign_out":
        if MODE == "legacy":
            emit(result(rid, {} if params.get("fixture_ack") == "absent" else {"sign_out": None}))
        else:
            assert set(params) == {"account_id", "review"}
            assert set(params["review"]) == {"proof_id", "read_id"}
            held[rid] = request
    elif method == "account.stop":
        emit({"jsonrpc": "2.0", "method": "status", "params": {
            "account_id": params["account_id"], "state": "disconnected", "reconnecting": False}})
        held[rid] = request
        if MODE != "hold_stop":
            emit(result(rid, {}))
    elif method == "chats.get" and "fixture_metadata_checkpoint" in params:
        assert "metadata-checkpoint" in bundles
        emit({"jsonrpc": "2.0", "method": "status", "params": {
            "account_id": "metadata-checkpoint", "state": "connected",
            "detail": params["fixture_metadata_checkpoint"],
            "me": {"id": "1", "display_name": "Synthetic checkpoint self"}}})
        emit(result(rid, {}))
    elif method == "chats.get" and params.get("fixture_sign_out_control") is True:
        action = params["action"]
        if action == "eof":
            sys.stdout.flush()
            with open(os.devnull, "w") as sink:
                os.dup2(sink.fileno(), sys.stdout.fileno())
        elif action == "exit":
            sys.exit(0)
        elif action != "barrier":
            complete(params["request_id"], action)
        emit(result(rid, {}))
    elif method == "chats.get" and params.get("fixture_hold") is True:
        held[rid] = request
    else:
        emit(result(rid, {}))
        if method == "shutdown":
            break
