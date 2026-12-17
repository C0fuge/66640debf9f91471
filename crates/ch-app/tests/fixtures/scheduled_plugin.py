"""Isolated scheduled queue peer; no native accounts, sessions or History IO."""
import copy
import json
import os
import sys

mode, api = sys.argv[1:3]
pending = {}
hold = None
lists = 0
rows = [{"id": "7", "chat_id": "-100123", "direction": "out",
         "sent_at": "2030-01-01T00:00:00.000Z", "text": "Literal <queue>",
         "is_scheduled": True, "ext": {"telegram": {"scheduled_manageable": True}}}]
if mode in ("independent", "lost-preview"):
    photo = dict(rows[0], media={"kind": "photo"}, text=None,
                 ext={"telegram": {"scheduled_manageable": True, "scheduled_editable": False}})
    rows += [dict(photo, id="8"), dict(photo, id="9", ext={"telegram": {"scheduled_manageable": True}}),
             dict(photo, id="10", sent_at="2038-01-19T03:14:06.000Z")]
    rows[0].update(ext={"telegram": {"scheduled_manageable": True, "scheduled_editable": True}},
                   text="Linked https://example.test/queue",
                   entities=[{"type": "bold", "offset": 0, "length": 6}],
                   link_preview={"url": "https://example.test/queue"})
elif mode == "grouped":
    member = dict(rows[0], topic_id="2", grouped_id="-17", sender_id="self", media={"kind": "photo"},
                  ext={"telegram": {"scheduled_manageable": True, "scheduled_editable": False}})
    rows = [member, dict(member, id="8", media={"kind": "document"}),
            dict(member, id="9", grouped_id="0"), dict(member, id="10", grouped_id="+17"),
            dict(member, id="11", grouped_id="9223372036854775808"),
            dict(member, id="12", ext={"telegram": {"scheduled_manageable": True}}),
            dict(member, id="13", ext={"telegram": {"scheduled_manageable": True, "scheduled_editable": True}}),
            dict(member, id="14", ext={"telegram": {"scheduled_manageable": "true", "scheduled_editable": False}}),
            dict(member, id="15", media=None), dict(member, id="16", media={"kind": "video"}),
            dict(member, id="17", via_bot_id="9"), dict(member, id="18", sender_id="different"),
            dict(member, id="19", direction="in")]

elif mode in ("online", "online-self", "online-group"):
    chat_id = {"online": "120", "online-self": "100", "online-group": "-100123"}[mode]
    member = dict(rows[0], chat_id=chat_id, sender_id="100", sent_at="2038-01-19T03:14:06.000Z",
                  ext={"telegram": {"scheduled_manageable": True, "scheduled_editable": False}})
    rows = [member, dict(member, id="8", media={"kind": "photo"}, text=None),
            dict(member, id="9", grouped_id="18"), dict(member, id="10", topic_id="2"),
            dict(member, id="11", ext={"telegram": {"scheduled_manageable": True}}),
            dict(member, id="12", media={"kind": "other"}), dict(member, id="13", direction="in"),
            dict(member, id="14", sender_id="101")]


def send(frame):
    print(json.dumps({"jsonrpc": "2.0", **frame}), flush=True)


def trace(value):
    with open(os.environ["CH_SCHEDULED_TRACE"], "a", encoding="utf8") as stream:
        stream.write(json.dumps(value) + "\n")


def status(account, name="Original self"):
    send({"method": "status", "params": {"account_id": account, "state": "connected",
          "me": {"id": "100" if mode.startswith("online") else "self", "display_name": name}}})


def finish(frame):
    global rows, lists
    method, p, key = frame["method"], frame["params"], frame["id"]
    if method == "scheduled.list":
        lists += 1
        if mode == "failed-refresh" and lists > 1:
            send({"id": key, "error": {"code": -32003, "message": "Fixture refused replacement"}})
            return
        value = copy.deepcopy(rows)
        if mode == "duplicate":
            value.append(copy.deepcopy(value[0]))
        elif mode == "foreign":
            value[0]["chat_id"] = "-100999"
        elif mode == "overflow":
            value = [dict(value[0], id=str(index + 1)) for index in range(129)]
        elif mode == "big-projection":
            value = [dict(value[0], id=str(index + 1), text="x" * 4096) for index in range(40)]
        elif mode == "missing-time":
            value[0].pop("sent_at")
        elif mode == "read-only":
            value[0]["ext"]["telegram"]["scheduled_manageable"] = False
        send({"id": key, "result": {"messages": value}})
        return
    if mode in ("denied", "unknown"):
        data = {"code": "FORBIDDEN"}
        if mode == "unknown":
            data.update(reason="outcome_unknown", retry_safe=False)
        send({"id": key, "error": {"code": -32005, "message": "Fixture detail", "data": data}})
    elif mode == "bad-reply":
        send({"id": key, "result": []})
    elif method == "scheduled.edit":
        row = next(row for row in rows if row["id"] == p["message_id"])
        if "text" in p:
            row["text"] = p["text"]
            row.pop("entities", None)
            row.pop("link_preview", None)
        if mode == "lost-preview":
            row.pop("link_preview", None)
        row["sent_at"] = p["schedule_at"]
        send({"id": key, "result": {"message": row}})
    else:
        rows = [row for row in rows if row["id"] not in p["message_ids"]]
        send({"id": key, "result": {}})


for line in sys.stdin:
    frame = json.loads(line)
    method, key, p = frame.get("method"), frame.get("id"), frame.get("params", {})
    if method == "$/cancelRequest":
        trace({"cancel": p["id"]})
        continue
    if key is None:
        continue
    if method == "initialize":
        send({"id": key, "result": {"api_version": api, "plugin_version": "0.0.1",
              "capabilities": {"scheduled": True, "scheduled.edit": True}}})
    elif method == "account.start":
        send({"id": key, "result": {}})
        status(p["account_id"])
    elif method in ("ping", "account.stop", "shutdown"):
        send({"id": key, "result": {}})
    elif method == "messages.fetch_recent":
        if p["chat_id"] == "fixture-hold":
            hold = "scheduled.delete"
        elif p["chat_id"] == "fixture-self":
            status(p["account_id"], "Changed self, same ID")
        elif p["chat_id"] == "fixture-release":
            hold = None
            for held in list(pending.values()):
                pending.pop(held["id"])
                finish(held)
        send({"id": key, "result": {"messages": []}})
    else:
        trace({"method": method, "params": p})
        if method == hold:
            pending[key] = frame
        else:
            finish(frame)
