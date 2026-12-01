"""Synthetic Python-SDK dialog fixture; only temporary state, no network or credentials."""
import asyncio
import json
import os
import sys
from datetime import UTC, datetime

from contact_hub_sdk import NetworkError, NotSupported, Plugin, method, types as T

MODE = sys.argv[1]


def trace(name, params):
    with open(os.environ["CH_FLAGS_TRACE"], "a", encoding="utf-8") as stream:
        stream.write(json.dumps({"method": name, "params": params}) + "\n")


class ChatFlags(Plugin):
    capabilities = {"chat.get": True, "chat.flags": True, "chat.pin": True, "chat.mark_unread": True, "chat.archive": True, "chat.mute": True, "auto_delete": True}

    def __init__(self):
        super().__init__()
        self.flags = {}
        self.settings = {}
        self.release = asyncio.Event()

    def get_capabilities(self):
        caps = dict(self.capabilities)
        if MODE.startswith("without-"):
            caps[MODE.removeprefix("without-")] = False
        if MODE == "object-caps":
            caps = {key: {} for key in caps}
        return caps

    async def on_account_start(self, account):
        account.spawn(account.status("connected"))

    @method("messages.fetch_recent")
    async def history(self, account, params):
        if params.chat_id == "fixture-self":
            await account.status("connected", me=T.Contact(id="different-self"), ack=True)
        if params.chat_id == "fixture-release":
            self.release.set()
        return {"messages": []}

    @method("messages.send")
    async def send(self, account, params):
        raise NotSupported("This fixture only exercises chat preferences")

    @method("chats.get")
    async def get(self, account, params: T.ChatsGetParams):
        trace("chats.get", {"account_id": account.id, "chat_id": params.chat_id})
        if MODE == "hold-read":
            await self.release.wait()
        pinned, unread, archived = self.flags.get((account.id, params.chat_id), (False, False, True))
        conversation = {"id": params.chat_id, "kind": "group", "pinned": pinned, "marked_unread": unread,
                        "title": "must not replace title", "unread_count": 999, "muted": False, "archived": archived}
        if MODE in ("sparse", "partial", "missing-archive"):
            conversation.pop("archived")
        if MODE in ("sparse", "partial"):
            conversation.pop("marked_unread")
        if MODE == "sparse":
            conversation.pop("pinned")
        if MODE == "archive-only":
            conversation.pop("pinned")
            conversation.pop("marked_unread")
        if MODE == "wrong-id":
            conversation["id"] = "foreign"
        if MODE == "wrong-kind":
            conversation["kind"] = "private"
        if MODE == "missing":
            return {}
        if MODE == "null":
            return {"conversation": None}
        if MODE == "invalid-flag":
            conversation["pinned"] = "false"
        if MODE.startswith("settings") or MODE.startswith("without-chat.mute") or MODE.startswith("without-auto_delete"):
            muted, end, seconds = self.settings.get((account.id, params.chat_id), (False, datetime.fromtimestamp(0, UTC), 86400))
            state = "inherited" if MODE == "settings-inherited" else "unknown" if MODE == "settings-unknown" else "explicit"
            conversation.update(auto_delete_seconds=seconds, ext={"telegram":{"chat_settings": {
                "mute_state":state,"can_set_mute":MODE not in ("settings-readonly", "settings-unknown"),
                "can_set_auto_delete":MODE != "settings-readonly"}}})
            if state == "explicit":
                conversation.update(muted=muted, mute_until=end.isoformat())
            else:
                conversation.pop("muted", None)
        return {"conversation": conversation}

    @method("chats.set_flags")
    async def set(self, account, params: T.ChatsSetFlagsParams):
        changed = {key: getattr(params, key) for key in ("pinned", "marked_unread", "archived", "muted", "mute_until") if getattr(params, key) is not None}
        trace("chats.set_flags", {"account_id": account.id, "chat_id": params.chat_id, **{key: value.isoformat() if isinstance(value, datetime) else value for key, value in changed.items()}})
        if MODE in ("hold-write", "settings-hold-write"):
            await self.release.wait()
        old = self.flags.get((account.id, params.chat_id), (False, False, True))
        pinned = params.pinned if params.pinned is not None else old[0]
        unread = params.marked_unread if params.marked_unread is not None else old[1]
        archived = params.archived if params.archived is not None else old[2]
        self.flags[(account.id, params.chat_id)] = (pinned, unread, archived)
        if params.muted is not None:
            old = self.settings.get((account.id, params.chat_id), (False, datetime.fromtimestamp(0, UTC), 86400))
            self.settings[(account.id, params.chat_id)] = (params.muted, params.mute_until or datetime.fromtimestamp(0, UTC), old[2])
        if MODE == "settings-unknown-write":
            raise NetworkError("sensitive fixture payload")
        if MODE == "settings-malformed-write":
            return {"unexpected": True}
        if MODE == "lost-write":
            await asyncio.Event().wait()
        if MODE == "unknown":
            raise NetworkError("sensitive fixture payload")
        if MODE == "malformed-write":
            return []
        if MODE == "event":
            await account.conversations_upsert([T.Conversation(id=params.chat_id, kind="group", **changed)], ack=True)
        return {}

    @method("chats.set_auto_delete")
    async def timer(self, account, params: T.ChatsSetAutoDeleteParams):
        trace("chats.set_auto_delete", {"account_id":account.id,"chat_id":params.chat_id,"seconds":params.seconds})
        if MODE == "settings-hold-write":
            await self.release.wait()
        old = self.settings.get((account.id, params.chat_id), (False, datetime.fromtimestamp(0, UTC), 86400))
        self.settings[(account.id, params.chat_id)] = (*old[:2], params.seconds)
        if MODE == "settings-unknown-write":
            raise NetworkError("sensitive fixture payload")
        return {}


ChatFlags().run()
