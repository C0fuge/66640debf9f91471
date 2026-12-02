"""Synthetic ADR0069 frames through real SDK and pinned sender/result receive.

No network, account creation, high-level Telegram helper or own-update ingestion.
"""
import asyncio
import copy
import json
import struct
from dataclasses import replace
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import AsyncMock

from contact_hub_sdk.transport import encode_frame
from contact_hub_sdk.wire import to_wire
from telethon import functions, types as tl
from telethon.extensions import BinaryReader
from telethon.tl.types import MsgsAck

from group_photo_upload_native import Harness as PhotoHarness
from group_metadata_native import codec
from stub import NOW
from telegram_plugin import group_create as create_module, group_create_wire as wire, group_photo_upload

CREATE = functions.messages.CreateChatRequest
SELF = functions.users.GetUsersRequest
USER = functions.users.GetFullUserRequest
TTL = functions.messages.GetDefaultHistoryTTLRequest
FULL = functions.messages.GetFullChatRequest
DIALOG = functions.messages.GetPeerDialogsRequest


class Native:
    def __init__(self):
        self.owner, self.owner_hash, self.chosen, self.contact_hash = 100, 1, 17, 77
        self.title, self.ttl, self.cid = "Reviewed 🦊", 0, 81
        self.raw_requests, self.creates, self.calls = [], [], []
        self.user = tl.User(17, access_hash=77, first_name="Chosen", last_name="Contact", username="chosen", contact=True)
        self.full_user = tl.UserFull(17, tl.PeerSettings(), tl.PeerNotifySettings(), 0)
        self.own = tl.User(100, access_hash=1, first_name="Creator", is_self=True)
        self.combined, self.with_creator = False, False
        self.missing, self.reject = [], None
        self.before, self.ack_hook, self.full_hook, self.dialog_hook, self.after_write = None, None, None, None, None

    def entity(self):
        return tl.Chat(self.cid, self.title, tl.ChatPhotoEmpty(), 2, NOW, 1, creator=True)

    def roster(self):
        return tl.ChatParticipants(self.cid, [tl.ChatParticipantCreator(100), tl.ChatParticipant(17, 100, NOW)], 1)

    def service(self):
        return tl.MessageService(id=31, peer_id=tl.PeerChat(self.cid), date=NOW,
            from_id=tl.PeerUser(100), action=tl.MessageActionChatCreate(self.title, [100, 17] if self.with_creator else [17]), out=True)

    async def body(self, original):
        if type(original) is MsgsAck:
            # Original receive sends a transport acknowledgement on raw RPCError.
            # This is not a content request or a second CreateChat.
            return None
        request = codec(original)
        self.calls.append(request)
        self.raw_requests.append(bytes(original))
        if self.before:
            await self.before(request)
        if type(request) is SELF:
            assert request.id == [tl.InputUserSelf()]
            return struct.pack("<Ii", 0x1cb5c415, 1) + bytes(self.own)
        if type(request) is USER:
            assert request.id == tl.InputUser(17, 77)
            return bytes(tl.users.UserFull(copy.deepcopy(self.full_user), [], [copy.deepcopy(self.user)]))
        if type(request) is TTL:
            return bytes(tl.DefaultHistoryTTL(self.ttl))
        if type(request) is CREATE:
            self.creates.append(request)
            assert request.users == [tl.InputUser(17, 77)] and request.title == self.title
            assert type(request.ttl_period) is int and request.ttl_period == self.ttl
            if self.reject is not None:
                code, text = self.reject
                return bytes(tl.RpcError(code, text))
            update = tl.UpdateNewMessage(self.service(), 1, 1)
            updates = (tl.UpdatesCombined([update], [], [self.entity()], NOW, 1, 1) if self.combined
                else tl.Updates([update], [], [self.entity()], NOW, 1))
            result = tl.messages.InvitedUsers(updates, copy.deepcopy(self.missing))
            if self.ack_hook:
                result = self.ack_hook(result)
            body = bytes(result)
            if self.after_write:
                self.after_write(self)
            return body
        if type(request) is FULL:
            assert request.chat_id == self.cid
            full = tl.ChatFull(self.cid, "", self.roster(), tl.PeerNotifySettings(), ttl_period=self.ttl or None)
            result = tl.messages.ChatFull(full, [self.entity()], [])
            if self.full_hook:
                result = self.full_hook(result)
            return bytes(result)
        if type(request) is DIALOG:
            assert request.peers == [tl.InputDialogPeer(tl.InputPeerChat(self.cid))]
            dialog = tl.Dialog(tl.PeerChat(self.cid), 31, 0, 0, 0, 0, 0, 0, tl.PeerNotifySettings(), ttl_period=self.ttl or None)
            result = tl.messages.PeerDialogs([dialog], [], [self.entity()], [], tl.updates.State(1, 0, NOW, 1, 0))
            if self.dialog_hook:
                result = self.dialog_hook(result)
            return bytes(result)
        raise AssertionError(type(request).__name__)


class Queue:
    def __init__(self, h):
        self.h = h

    def append(self, state):
        if type(state.request) is MsgsAck:
            self.h.transport_acks.append(state)
            return
        self.h.sent_states.append(state)
        self.h.spawn(self.h.receive(state))


class Harness(PhotoHarness):
    @classmethod
    async def create(cls):
        h = await super().create()
        h.native = Native()
        h.transport_acks = []
        h.sender._send_queue = Queue(h)
        h.sender._connection = SimpleNamespace(_connected=True, _reader=object(), _writer=object(),
            _send_task=object(), _recv_task=object())
        h.sender._reconnecting = False
        h.sender._send_loop_handle, h.sender._recv_loop_handle, h.sender._state = object(), object(), object()
        h.account.conversations_upsert = AsyncMock(side_effect=AssertionError("No native upsert"))
        h.account.data["chat_settings_self_key"] = (100, 1)
        h.client._mb_entity_cache.extend([h.native.user], [])
        # Creation pins the manifest loaded by the SDK's real initialize path.
        # The inherited photo fixture's "." is the runner's working directory.
        h.plugin.init_params = replace(h.plugin.init_params, api_version="1.9.0",
            plugin_dir=str(Path(__file__).resolve().parents[1]))
        h.plugin.core_api_version = (1, 9, 0)
        h.plugin._initialized = False
        assert wire.pinned()
        h.waiters[9] = asyncio.Event()
        await h.conn._dispatch(encode_frame({"jsonrpc": "2.0", "id": 9, "method": "initialize",
            "params": to_wire(h.plugin.init_params)}))
        initialized = await h.wait(9)
        assert initialized["result"]["api_version"] == "1.9.0"
        assert initialized["result"]["capabilities"]["group.create"] is True
        assert create_module.supported(h.plugin)
        # Raw hook composition must preserve existing API1.8 upload authority.
        assert group_photo_upload.supported(h.plugin)
        return h

    async def receive(self, state):
        try:
            body = await self.native.body(state.request)
            mid = len(self.native.raw_requests) + 100
            state.msg_id = mid
            self.sender._pending_state[mid] = state
            outer = BinaryReader(struct.pack("<Iq", 0xf35c6d01, mid) + body).tgread_object()
            await self.sender._handle_rpc_result(type("Envelope", (), {"obj": outer})())
        except BaseException as exc:
            if not state.future.done():
                state.future.set_exception(exc)

    async def write(self, data):
        msg = json.loads(data)
        self.frames.append(msg)
        assert "method" not in msg, "No source callback/events/upserts are permitted"
        rid = msg.get("id")
        self.responses[rid] = msg
        if rid in self.waiters:
            self.waiters[rid].set()

    def intent(self, method=create_module.PREVIEW):
        result = {"account_id": self.account.id, "title": self.native.title}
        result.update({"user_id": "17"} if method == create_module.PREVIEW else {"user_ids": ["17"], "kind": "group"})
        return result

    async def begin(self, method=create_module.PREVIEW, params=None, *, raw=None):
        rid, self.next_id = self.next_id, self.next_id + 1
        self.waiters[rid] = asyncio.Event()
        frame = {"jsonrpc": "2.0", "id": rid, "method": method,
            "params": self.intent(method) if params is None else params}
        await self.conn._dispatch(raw if raw is not None else (json.dumps(frame, ensure_ascii=True) + "\n").encode())
        return rid

    async def call(self, method=create_module.PREVIEW, params=None):
        return await self.wait(await self.begin(method, params))
