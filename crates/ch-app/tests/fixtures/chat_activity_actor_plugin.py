"""Fake native peer for the original Host's inbound activity path."""
from datetime import datetime, timedelta, timezone
import json
import sys


def send(frame):
    print(json.dumps({"jsonrpc": "2.0", **frame}), flush=True)


def activity(number, account, user, chat, *, topic=None, action="typing", expired=False):
    key = f"activity-{number}"
    shift = timedelta(minutes=-1 if expired else 1)
    send({"id": key, "method": "presence", "params": {
        "account_id": account, "chat_id": chat, "topic_id": topic,
        "user_id": user, "action": action,
        "expires_at": (datetime.now(timezone.utc) + shift).isoformat(),
    }})
    for line in sys.stdin:
        response = json.loads(line)
        if response.get("id") == key:
            assert response.get("result") == {}, response
            return
        assert response.get("method") == "ping", response
        send({"id": response["id"], "result": {}})
    raise AssertionError("activity acknowledgement missing")


for line in sys.stdin:
    call = json.loads(line)
    key, method, params = call.get("id"), call.get("method"), call.get("params")
    if key is None or method is None:
        continue
    if method == "initialize":
        send({"id": key, "result": {"api_version": "1.0.0", "plugin_version": "0.0.1",
                                   "capabilities": {"messages.get": True}}})
    elif method in ("account.start", "account.stop", "ping", "shutdown"):
        send({"id": key, "result": {}})
        if method == "account.start":
            send({"method": "status", "params": {"account_id": params["account_id"],
                                                  "state": "connected", "me": {"id": "41", "display_name": "Self Fixture"}}})
        if method == "shutdown":
            break
    elif method == "messages.get":
        account = params["account_id"]
        if params["message_id"] == "9":
            assert account == "owner"
            activity(1, account, "45", "-1000000000043", topic="50")
            send({"id": key, "result": {"message": None}})
            continue
        activity(1, account, "42", "-35")
        if account == "owner":
            activity(2, account, "45", "-1000000000043", topic="50")
            activity(3, account, "43", "-35")  # Cached only on the other Telegram account.
            activity(4, account, "41", "-35")  # Self remains generic if sent by an older plugin.
            activity(5, account, "44", "-35")  # Unsafe first word and no username.
            activity(6, account, "42", "-1000000000043", topic="51")  # Topic absent.
            activity(7, account, "42", "-36")  # Broadcast.
            activity(8, account, "42", "-35", action="cancel")
            activity(9, account, "42", "-35", expired=True)
            activity(10, account, "45", "-35", topic="50")  # Parent is not a forum.
            activity(11, account, "45", "-1000000000043", topic="52")  # Hidden.
        send({"id": key, "result": {"message": None}})
    else:
        raise AssertionError(f"Unexpected outbound RPC: {method}")
