"""Isolated NDJSON sticker metadata peer, with no SDK, native IO or credentials."""
import json
import os
import sys

mode = sys.argv[1]
pending = {}
hold_lists = False
hold_writes = False
favorites = {"issued.animated"}
catalog_epoch = 0


def send(frame):
    print(json.dumps({"jsonrpc": "2.0", **frame}), flush=True)


def trace(frame):
    with open(os.environ["CH_STICKERS_TRACE"], "a", encoding="utf-8") as stream:
        stream.write(json.dumps(frame) + "\n")


def status(account, me="self", reconnecting=False):
    body = {"account_id": account, "state": "connected", "reconnecting": reconnecting}
    if me is not None:
        body["me"] = {"id": me}
    send({"method": "status", "params": body})


def row(index):
    return {"id": f"issued.{index}", "format": "static"}


def snapshot(source):
    rows = [{"id": "issued.static", "format": "static", "emoji": "Literal <emoji> & text", "width": 0, "height": 512},
            {"id": "issued.animated", "format": "animated"},
            {"id": "issued.video", "format": "video", "emoji": "", "width": 1, "height": 1, "premium": True,
             "path": "/private/sticker", "thumb_path": "/private/thumb", "pack_id": "private-pack", "ext": {"secret": "private-secret"}}]
    if source == "stickers.favorites":
        rows = [value for value in rows if value["id"] in favorites]
    if mode == "empty":
        rows = []
    if mode == "prefix":
        rows = [row(index) for index in range(201)]
    if mode == "duplicate":
        rows += [dict(rows[0])]
    if mode in ("late-duplicate", "late-unknown"):
        rows = [row(index) for index in range(201)]
        rows[200] = dict(rows[0]) if mode == "late-duplicate" else dict(rows[200], format="future")
    if mode == "empty-id":
        rows[0]["id"] = ""
    if mode == "wide-id":
        rows[0]["id"] = "x" * 257
    if mode == "unknown-format":
        rows[0]["format"] = "future"
    if mode == "bad-width":
        rows[0]["width"] = True
    if mode == "wide-width":
        rows[0]["width"] = 9007199254740992
    if mode == "negative-height":
        rows[0]["height"] = -1
    if mode == "wide-emoji":
        rows[0]["emoji"] = "x" * 4097
    if mode == "too-many":
        rows = [row(index) for index in range(4097)]
    if mode == "native-bytes":
        rows = [dict(row(0), ext={"secret": "x" * (192 * 1024)})]
    if mode == "projection-bytes":
        rows = [dict(row(index), emoji="x" * 700) for index in range(200)]
    if catalog_epoch:
        rows = [dict(value, id=value["id"].replace("issued.", "reissued.", 1)) for value in rows]
    result = {"stickers": rows}
    if mode == "missing":
        result.pop("stickers")
    if mode == "null":
        result["stickers"] = None
    return result


cache_dirs = {}
hold_thumbs = False
hold_clips = False


def finish(frame):
    method, key, params = frame["method"], frame["id"], frame["params"]
    if method in ("stickers.recent", "stickers.favorites"):
        if mode == "read-denied":
            send({"id": key, "error": {"code": -32005, "message": "private-secret", "data": {"code": "FORBIDDEN", "outcome": "unknown"}}})
        else:
            send({"id": key, "result": snapshot(method)})
        return
    if method in ("stickers.thumb", "stickers.clip"):
        if catalog_epoch and not params["sticker_id"].startswith("reissued."):
            trace({"preflight_refused": True})
            send({"id": key, "error": {"code": -32004, "message": "private-secret", "data": {"code": "NOT_FOUND"}}})
            return
        path = os.path.join(cache_dirs[params["account_id"]], "clip.webm" if method == "stickers.clip" else "thumbnail.png")
        if mode == "thumb-foreign":
            path = os.path.join(os.path.dirname(cache_dirs[params["account_id"]]), "outside.png")
        reply = {} if mode == "thumb-missing" else {"path": path}
        if mode == "thumb-malformed":
            reply = {"path": False}
        send({"id": key, "result": reply})
        return
    if method != "stickers.set_favorite":
        raise AssertionError(method)
    if catalog_epoch and not params["sticker_id"].startswith("reissued."):
        trace({"preflight_refused": True})
        send({"id": key, "error": {"code": -32004, "message": "private-secret", "data": {"code": "NOT_FOUND"}}})
        return
    if mode in ("denied", "unknown-marker"):
        data = {"code": "FORBIDDEN"}
        if mode == "unknown-marker":
            data["outcome"] = "unknown"
        send({"id": key, "error": {"code": -32005, "message": "private-secret", "data": data}})
        return
    actual_id = params["sticker_id"].replace("reissued.", "issued.", 1)
    if params["favorite"]:
        favorites.add(actual_id)
    else:
        favorites.discard(actual_id)
    result = {"extension": "allowed"}
    if mode == "bad-empty":
        result = False
    if mode == "null-empty":
        result = None
    if mode == "array-empty":
        result = []
    if mode == "object-extension":
        result = {"accepted": False}  # An object extension is not a negative Empty ACK.
    send({"id": key, "result": result})


for line in sys.stdin:
    frame = json.loads(line)
    method, key, params = frame.get("method"), frame.get("id"), frame.get("params", {})
    if method == "$/cancelRequest":
        trace({"cancel": params["id"]})
        continue  # Cancellation does not finish the held native operation.
    if key is None:
        continue
    if method == "initialize":
        send({"id": key, "result": {"api_version": "1.0.0", "plugin_version": "0.0.1", "capabilities": {
            "stickers.play": mode not in ("no-caps", "favorite-only", "no-play"), "stickers": mode not in ("no-caps", "favorite-only"), "stickers.favorites": mode not in ("no-caps", "recent-only")}}})
    elif method == "account.start":
        cache_dirs[params["account_id"]] = params["cache_dir"]
        send({"id": key, "result": {}})
        status(params["account_id"], None if mode == "unknown-self" else "self")
    elif method in ("account.stop", "ping", "shutdown"):
        send({"id": key, "result": {}})
    elif method == "messages.fetch_recent":
        command = params["chat_id"]
        if command == "fixture-hold-lists":
            hold_lists = True
        elif command == "fixture-hold-clips":
            hold_clips = True
        elif command == "fixture-hold-thumbs":
            hold_thumbs = True
        elif command == "fixture-hold-write":
            hold_writes = True
        elif command == "fixture-new-self":
            status(params["account_id"], "replacement-self")
        elif command == "fixture-known-self":
            status(params["account_id"], "self")
        elif command == "fixture-native-reconnect":
            catalog_epoch += 1
        elif command == "fixture-reconnecting":
            status(params["account_id"], "self", True)
        elif command == "fixture-release":
            hold_lists = hold_writes = hold_thumbs = hold_clips = False
            for held in list(pending.values()):
                pending.pop(held["id"])
                finish(held)
        send({"id": key, "result": {"messages": []}})
    else:
        trace({"method": method, "params": params})
        if (hold_lists and method in ("stickers.recent", "stickers.favorites")) or (hold_writes and method == "stickers.set_favorite") or (hold_thumbs and method == "stickers.thumb") or (hold_clips and method == "stickers.clip"):
            pending[key] = frame
        else:
            finish(frame)
