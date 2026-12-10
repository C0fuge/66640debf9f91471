"""Subprocess injection point used only by synthetic wire tests."""
import asyncio
import os
import sys
from datetime import UTC, datetime, timedelta
from types import SimpleNamespace

from contact_hub_sdk import Forbidden, NotFound, NotSupported, PluginError, types as T
from max_plugin.plugin import MaxPlugin

assert "pymax" not in sys.modules
STAMP = datetime(2026, 1, 1, tzinfo=UTC)


class OfflineClient:
    def __init__(self, account, store, settings, event):
        self.account, self.store, self.event = account, store, event
        self.closed = asyncio.Event()
        self.scenario = os.environ.get("CH_MAX_TEST_SCENARIO", "normal")
        self.me = 1

    async def connect(self, mode, interactive):
        self.store.identity["attempts"] = self.store.identity.get("attempts", 0) + 1
        self.store.save_identity()
        if self.scenario == "slow":
            await asyncio.Event().wait()
        if self.scenario == "reconnect" and self.store.identity["attempts"] == 1:
            raise ConnectionError("synthetic-private-token-do-not-log")
        if self.scenario == "early-events":
            await self.event("message", self.msg("200", "during login", "in"))
        if interactive:
            if mode == "qr":
                await self.account.auth.qr("max://synthetic-qr")
            else:
                await self.account.auth.ask("phone", title="Synthetic phone")
                await self.account.auth.ask("code", title="Synthetic code")
            await self.account.auth.ask("password", title="Synthetic password")
            self.store.identity["mode"] = mode
            self.store.save_identity()
            session = {"token": "synthetic-token", "phone": "+15550000001",
                       "device_id": self.store.identity["device_id"]}
            await self.store.save_session(SimpleNamespace(model_dump=lambda **_: session))

    async def snapshot(self):
        if self.scenario == "typing-events":
            for _ in range(1001):
                await self.event("typing", ("2", "42", datetime.now(UTC) + timedelta(seconds=6)))
        if self.scenario in {"overflow-events", "overflow-pending-discovery"}:
            for index in range(1001):
                # Match PyMax's dispatcher: callback exceptions do not fail login.
                try:
                    await self.event("message", self.msg(str(2000 + index), "during snapshot", "in"))
                except Exception:
                    pass
            if self.scenario == "overflow-pending-discovery":
                try:
                    await asyncio.Event().wait()
                finally:
                    self.store.identity["snapshot_cancelled"] = True
                    self.store.save_identity()
        return (T.Contact(id="1", display_name="Synthetic self"),
                [T.Contact(id="2", display_name="Synthetic peer")],
                [T.Conversation(id="10", kind="dm", peer_user_id="2")],
                [self.msg("20", "incoming", "in")])

    def msg(self, mid, text, direction="out"):
        return T.Message(id=mid, chat_id="10", direction=direction, sent_at=STAMP,
                         sender_id="1" if direction == "out" else "2", text=text,
                         ext={"max": {"message_type": "USER", "has_attachments": False}})

    async def wait_closed(self):
        await self.closed.wait()

    def leave_adapter(self):
        from max_plugin.adapter import PyMaxAdapter
        from max_plugin.settings import Settings

        if not hasattr(self, "_leave_adapter"):
            native = PyMaxAdapter(self.account, self.store, Settings(30, None), self.event)
            native.client = SimpleNamespace(_app=SimpleNamespace(invoke=self.invoke_leave))
            native.me = self.me
            native._profile_active = True
            self._leave_adapter = native
        return self._leave_adapter

    async def invoke_leave(self, opcode, payload):
        from pymax.protocol import Opcode

        if self.scenario.startswith("join-"):
            return self.invoke_join(opcode, payload)
        if self.scenario.startswith("create-"):
            return self.invoke_create(opcode, payload)
        row = {"id": -10, "type": "CHAT", "status": "ACTIVE", "owner": 2,
               "participants": {"1": 0, "2": 0}, "title": "Reviewed MAX group", "restrictions": 0}
        if opcode == Opcode.CHAT_INFO:
            assert payload == {"chatIds": [-10]}
            count = self.store.identity.get("leave_reads", 0) + 1
            self.store.identity["leave_reads"] = count
            if self.scenario == "leave-changed" and count >= 2:
                row["title"] = "Changed MAX group"
            if self.store.identity.get("leave_writes") and self.scenario != "leave-unconfirmed":
                row.update(status="LEFT", participants={"2": 0})
            self.store.save_identity()
            return SimpleNamespace(payload={"chats": [row]})
        assert opcode == Opcode.CHAT_LEAVE and payload == {"chatId": -10}
        self.store.identity["leave_writes"] = self.store.identity.get("leave_writes", 0) + 1
        self.store.save_identity()
        return SimpleNamespace(payload={})

    def invoke_join(self, opcode, payload):
        from pymax.protocol import Opcode

        joined = bool(self.store.identity.get("join_writes")) and self.scenario == "join-active"
        row = {"id": -10, "type": "CHANNEL", "status": "ACTIVE", "owner": 2,
               "participants": {"1": 0, "2": 0} if joined else {"2": 0},
               "title": "Reviewed MAX channel", "description": "Observed preview text", "restrictions": 0}
        if opcode == Opcode.CHAT_INFO:
            assert payload == {"chatIds": [-10]}
            return SimpleNamespace(payload={"chats": [row]})
        assert payload == {"link": "join/Synthetic"}
        if opcode == Opcode.LINK_INFO:
            count = self.store.identity.get("join_reads", 0) + 1
            self.store.identity["join_reads"] = count
            if self.scenario == "join-changed" and count >= 2:
                row["title"] = "Changed MAX channel"
        else:
            assert opcode == Opcode.CHAT_JOIN
            self.store.identity["join_writes"] = self.store.identity.get("join_writes", 0) + 1
            if self.scenario == "join-active":
                row["participants"]["1"] = 0
            elif self.scenario == "join-pending":
                row["joinRequestTime"] = 1767225600000
            else:
                row["id"] = -11
        self.store.save_identity()
        return SimpleNamespace(payload={"chat": row})

    async def preview_group_join(self, link):
        return await self.leave_adapter().preview_group_join(link)

    def invoke_create(self, opcode, payload):
        from pymax.protocol import Opcode

        identity = self.store.identity
        if opcode == Opcode.CONTACT_INFO:
            assert payload == {"contactIds": [2]}
            identity["create_reads"] = identity.get("create_reads", 0) + 1
            changed = self.scenario == "create-changed" and identity["create_reads"] > 1
            result = {"contacts": [{"id": 2, "updateTime": 2 if changed else 1, "flags": 512,
                                    "accountStatus": 0, "names": [{"type": "ONEME", "firstName": "Peer"}]}]}
        else:
            row = {"id": -10, "type": "CHAT", "status": "ACTIVE", "owner": 1,
                   "participants": {"1": 0, "2": 0}, "participantsCount": 2,
                   "title": "Reviewed MAX group", "restrictions": 0}
            if opcode == Opcode.MSG_SEND:
                message = payload["message"]
                assert type(message["cid"]) is int and message["cid"] > 0
                assert message["attaches"] == [{"_type": "CONTROL", "event": "new", "chatType": "CHAT",
                                               "title": row["title"], "userIds": [2]}]
                identity["create_writes"] = identity.get("create_writes", 0) + 1
                if self.scenario == "create-ack-mismatch":
                    row["participants"] = {"1": 0, "3": 0}
                result = {"chat": row}
            else:
                assert opcode == Opcode.CHAT_INFO and payload == {"chatIds": [-10]}
                identity["create_gets"] = identity.get("create_gets", 0) + 1
                if self.scenario == "create-read-mismatch":
                    row["participants"] = {"1": 0, "3": 0}
                result = {"chats": [row]}
        self.store.save_identity()
        return SimpleNamespace(payload=result)

    async def preview_group_creation(self, user_id):
        return await self.leave_adapter().preview_group_creation(user_id)

    async def create_group(self, title, users, dispatch, *, reviewed=None):
        return await self.leave_adapter().create_group(title, users, dispatch, reviewed=reviewed)

    async def get_created_group(self, chat_id, selected):
        return await self.leave_adapter().get_created_group(chat_id, selected)

    async def join_group(self, link, dispatch, *, reviewed=None):
        return await self.leave_adapter().join_group(link, dispatch, reviewed=reviewed)

    async def get_chat(self, chat_id, *, review_leave=False):
        return await self.leave_adapter().get_chat(chat_id, review_leave=review_leave)

    async def leave_group(self, chat_id, dispatch, *, reviewed=None):
        return await self.leave_adapter().leave_group(chat_id, dispatch, reviewed=reviewed)

    async def close(self):
        self.store.identity["close_count"] = self.store.identity.get("close_count", 0) + 1
        self.store.save_identity()
        self.closed.set()

    async def send_read_receipt(self, chat_id, message_id, dispatch):
        assert (chat_id, message_id) == (10, 20)
        dispatch()
        return 2

    async def recent(self, chat_id, limit):
        if self.scenario == "typing-events":
            await self.event("typing", ("2", str(chat_id), datetime.now(UTC) + timedelta(seconds=6)))
        if self.scenario == "recent-pending":
            self.store.identity["recent_calls"] = self.store.identity.get("recent_calls", 0) + 1
            self.store.save_identity()
            await self.event("conversation", T.Conversation(id="10", kind="dm", title="Recent pending"))
            try:
                await asyncio.Event().wait()
            finally:
                self.store.identity["recent_cancelled"] = self.store.identity.get("recent_cancelled", 0) + 1
                self.store.save_identity()
        if self.scenario == "recent-generation":
            self.account.data["max"].generation += 1
        if chat_id == 99:
            return []
        return [self.msg("20", "old"), self.msg("22", "new"), self.msg("21", "middle")][:limit]

    async def profile(self, user_id):
        self.store.identity["profile_reads"] = self.store.identity.get("profile_reads", 0) + 1
        self.store.save_identity()
        if self.scenario == "profile-pending":
            await asyncio.Event().wait()
        if self.scenario == "profile-network":
            raise ConnectionError("synthetic-private-profile-marker")
        if self.scenario == "profile-generation":
            self.account.data["max"].generation += 1
        return T.Profile(user_id=str(user_id + 1 if self.scenario == "profile-foreign" else user_id),
                         display_name="Original <name> 😀", first_name="Original", last_name="<name> 😀",
                         bio="Literal profile <bio>", phone="15550000001")

    async def send(self, chat_id, text, reply_to):
        count = self.store.identity.get("send_count", 0) + 1
        self.store.identity["send_count"] = count
        self.store.save_identity()
        if text == "uncertain":
            raise ConnectionError("synthetic-private-token-do-not-log")
        message = self.msg(str(100 + count), text)
        if reply_to is not None:
            if self.scenario == "reply-pending":
                await self.event("conversation", T.Conversation(id="10", kind="dm", title="Reply pending"))
                await asyncio.Future()
            if self.scenario != "reply-missing":
                message.reply_to = T.ReplyRef(message_id=str(reply_to), chat_id="99" if self.scenario == "reply-foreign" else str(chat_id))
        if text == "live":
            await self.event("message", self.msg("200", "live incoming", "in"))
            await self.event("conversation", T.Conversation(id="10", kind="dm", title="Updated"))
            await self.event("deleted", ("10", ["19"]))
        return message

    async def deletion_preflight(self, chat_id, message_ids, revoke):
        self.store.identity["delete_reads"] = self.store.identity.get("delete_reads", 0) + 1
        self.store.save_identity()
        if chat_id == 99 or 404 in message_ids:
            raise NotFound(kind="message")
        if revoke and 20 in message_ids:
            raise Forbidden("Synthetic incoming message")
        if self.scenario == "delete-generation":
            self.account.data["max"].generation += 1
        if self.scenario == "delete-read-error":
            raise ConnectionError("synthetic-private-delete-marker")
        if self.scenario == "delete-read-pending":
            await self.event("conversation", T.Conversation(id="10", kind="dm", title="Preflight pending"))
            await asyncio.Event().wait()

    async def delete(self, chat_id, message_ids, revoke):
        self.store.identity["delete_count"] = self.store.identity.get("delete_count", 0) + 1
        self.store.save_identity()
        if self.scenario == "delete-pending":
            await self.event("conversation", T.Conversation(id="10", kind="dm", title="Deletion dispatched"))
            await asyncio.Event().wait()
        if self.scenario == "delete-uncertain":
            raise ConnectionError("synthetic-private-delete-marker")
        if self.scenario == "delete-partial":
            raise PluginError("Synthetic partial acknowledgment")

    async def edit_preflight(self, chat_id, message_id):
        self.store.identity["edit_reads"] = self.store.identity.get("edit_reads", 0) + 1
        self.store.save_identity()
        if chat_id not in {0, 11}:
            raise NotSupported("Synthetic unsupported dialog")
        if message_id == 20:
            raise Forbidden("Synthetic incoming message")
        if self.scenario == "edit-read-error":
            raise ConnectionError("synthetic-private-edit-marker")
        if self.scenario == "edit-generation":
            self.account.data["max"].generation += 1
        if self.scenario == "edit-read-pending":
            await self.event("conversation", T.Conversation(id=str(chat_id), kind="dm", title="Edit preflight pending"))
            await asyncio.Event().wait()
        return SimpleNamespace(chat_id=chat_id, message_id=message_id)

    def edit(self, target, text):
        if self.scenario == "edit-prepare":
            raise Forbidden("Synthetic expired edit window")
        return self._edit(target, text)

    async def _edit(self, target, text):
        self.store.identity["edit_count"] = self.store.identity.get("edit_count", 0) + 1
        self.store.save_identity()
        if self.scenario == "edit-pending":
            await self.event("conversation", T.Conversation(id=str(target.chat_id), kind="dm", title="Edit dispatched"))
            await asyncio.Event().wait()
        if self.scenario == "edit-unknown":
            raise ConnectionError("synthetic-private-edit-marker")
        if self.scenario == "edit-post-generation":
            self.account.data["max"].generation += 1
        return T.Message(id=str(target.message_id), chat_id=str(target.chat_id), sender_id="1",
                         direction="out", sent_at=STAMP, text="wrong" if self.scenario == "edit-malformed" else text,
                         edited=True)


plugin = MaxPlugin(OfflineClient, retry_delay=0.01)
scenario = os.environ.get("CH_MAX_TEST_SCENARIO")
if scenario in {"without-profile", "without-contacts.info"}:
    omitted = scenario.removeprefix("without-")
    plugin.capabilities = {key: value for key, value in plugin.capabilities.items() if key != omitted}
plugin.run()
