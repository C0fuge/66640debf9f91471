"""Isolated protocol peer: no SDK/native/application import, account or network."""
import base64
import hashlib
import json
import os
import signal
import sys
import threading
import time

mode = os.environ.get("CH_TEST_PHOTO_MODE", "valid")
log = os.environ["CH_TEST_PHOTO_LOG"]
if mode == "stubborn":
    signal.signal(signal.SIGTERM, signal.SIG_IGN)
lock = threading.Lock()
pending = {}
callback_id = 100000
held_final = None


def send(message):
    with lock:
        print(json.dumps(message, separators=(",", ":")), flush=True)


def answer(rid, result):
    send({"jsonrpc": "2.0", "id": rid, "result": result})


def record(value):
    with open(log, "a", encoding="utf-8") as target:
        target.write(json.dumps(value, separators=(",", ":")) + "\n")


def callback(request, repeated=False):
    global callback_id
    callback_id += 1
    rid = callback_id
    parent = request["id"]
    params = {"account_id": request["params"]["account_id"], "parent_request_id": parent}
    if mode == "foreign_parent":
        params["parent_request_id"] += 100
    elif mode == "missing_parent":
        params.pop("parent_request_id")
    elif mode == "foreign_account":
        params["account_id"] = "foreign"
    elif mode == "float_parent":
        params["parent_request_id"] = float(parent)
    pending[rid] = (request, repeated)
    message = {"jsonrpc": "2.0", "id": rid, "method": "sources.group_photo", "params": params}
    raw = json.dumps(message, separators=(",", ":"))
    if mode == "duplicate":
        raw = raw.replace('"parent_request_id":', '"account_id":"owner","parent_request_id":')
    elif mode == "raw_callback_cap":
        raw = raw.replace('"params":{', '"params":{' + " " * 65537)
    if mode == "raw_callback_leading_cap":
        raw = raw.replace('"params":', '"params":' + " " * 65537)
    elif mode == "raw_callback_leading_valid":
        raw = raw.replace('"params":', '"params":' + " " * 8)
    with lock:
        print(raw, flush=True)


def malformed_final(request):
    rid = request["id"]
    raw = json.dumps({"jsonrpc": "2.0", "id": rid, "result": {}}, separators=(",", ":"))
    case = mode.removeprefix("final_")
    if case == "duplicate":
        return raw.replace('"id":', f'"id":{rid},"id":', 1)
    if case == "duplicate_version":
        return raw.replace('"jsonrpc":', '"jsonrpc":"2.0","jsonrpc":', 1)
    if case == "version":
        return raw.replace('"2.0"', '"1.0"', 1)
    if case == "missing_version":
        return raw.replace('"jsonrpc":"2.0",', '', 1)
    if case == "unknown":
        return raw.replace('"result":', '"unknown":true,"result":', 1)
    if case == "body":
        return raw.replace('"result":{}', '"result":{"unexpected":true}', 1)
    if case == "error_body":
        return raw.replace('"result":{}', '"error":{"code":1.0,"message":"synthetic"}', 1)
    if case == "error_duplicate":
        return raw.replace('"result":{}', '"error":{"code":1,"message":"synthetic","data":{"code":"INTERNAL","extra":[{"x":1,"x":2}]}}', 1)
    raise AssertionError(case)


def finish(request, source):
    global held_final
    rid = request["id"]
    if request["method"] == "group.preview_photo":
        assert source["review_context"] is None and source["bytes_base64"] is None
        result = {"context": "a" * 32, "title": "Synthetic group", "kind": "supergroup",
                  "current": "present", "operation": "replace", "source": source["source"]}
        if mode == "descriptor":
            result["source"]["sha256"] = "0" * 64
        raw = json.dumps({"jsonrpc": "2.0", "id": rid, "result": result}, separators=(",", ":"))
        if mode == "preview_duplicate":
            raw = raw.replace('"context":', '"context":"' + "b" * 32 + '","context":')
        elif mode == "raw_preview_cap":
            raw = raw.replace('"result":{', '"result":{' + " " * 131073)
        if mode == "raw_preview_leading_cap":
            raw = raw.replace('"result":', '"result":' + " " * 131073)
        elif mode == "raw_preview_leading_valid":
            raw = raw.replace('"result":', '"result":' + " " * 8)
        with lock:
            print(raw, flush=True)
    else:
        assert source["review_context"] == "a" * 32
        data = base64.b64decode(source["bytes_base64"], validate=True)
        assert base64.b64encode(data).decode("ascii") == source["bytes_base64"]
        assert len(data) == source["source"]["size"]
        assert hashlib.sha256(data).hexdigest() == source["source"]["sha256"]
        record({"kind": "bytes", "hex": data.hex(), "parent": rid})
        if mode.startswith("final_"):
            # Callback bytes came from the real counted Core worker. Hold actual
            # completion until a test command arrives on this same connection.
            held_final = request
            return
        if mode in ("late", "late_long"):
            time.sleep(4 if mode == "late_long" else 2)
        elif mode in ("stuck", "stubborn"):
            return
        answer(rid, {})


for line in sys.stdin:
    request = json.loads(line)
    method = request.get("method")
    if method == "initialize":
        caps = {"chat.get": True, "group.photo": True,
                "group.photo.upload": {"source": "host_bytes_v1", "image": "png_rgb8_square_v1", "max_bytes": 1048576}}
        answer(request["id"], {"api_version": "1.8.0", "capabilities": caps})
    elif method in ("account.start", "account.stop", "ping"):
        answer(request["id"], {})
    elif method == "chats.get" and mode.startswith("final_"):
        assert held_final is not None
        command = request["params"]["fixture_photo_response"]
        if command == "invalid":
            with lock:
                print(malformed_final(held_final), flush=True)
        elif command == "valid":
            answer(held_final["id"], {})
        else:
            raise AssertionError(command)
        # Stream-order barrier: Core must process the preceding original final
        # frame before this ordinary, unrelated response can resolve the command.
        answer(request["id"], {})
    elif method == "shutdown":
        if mode == "stubborn":
            continue
        answer(request["id"], {})
        break
    elif method in ("group.preview_photo", "group.edit_photo"):
        record({"kind": "parent", "method": method, "id": request["id"]})
        if mode == "delay_callback" or (mode == "delay_final_callback" and method == "group.edit_photo"):
            time.sleep(2)
        callback(request)
    elif method == "$/cancelRequest":
        record({"kind": "cancel", "id": request["params"]["id"]})
    elif "id" in request and request["id"] in pending:
        parent, repeated = pending.pop(request["id"])
        record({"kind": "callback", "ok": "result" in request, "repeated": repeated})
        if "error" in request:
            send({"jsonrpc": "2.0", "id": parent["id"], "error": {
                "code": -32602, "message": "synthetic source refusal"}})
        elif mode == "reused" and not repeated:
            callback(parent, True)
        else:
            finish(parent, request["result"])

if mode == "stubborn":
    while True:
        time.sleep(1)
