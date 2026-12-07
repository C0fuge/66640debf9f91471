"""Synthetic layer233 server driven by original SDK + real raw sender/receiver.

SOURCE ONLY locally: the combined Actions gate executes this fixture. No network,
real account, high-level destructive helper, own-update ingestion or cache write.
"""
import asyncio
import copy
import struct
import traceback
from dataclasses import replace
from pathlib import Path

from contact_hub_sdk.transport import encode_frame
from contact_hub_sdk.wire import to_wire
from telethon import functions, types as tl
from telethon.tl.types import MsgsAck
from group_create_native import Harness as CreationHarness, Native as CreationNative
from group_metadata_native import codec
from stub import NOW
from native_case import register_diagnostics
from telegram_plugin import clear_history as clear, clear_history_wire as wire

SELF = functions.users.GetUsersRequest
DIALOG = functions.messages.GetPeerDialogsRequest
DELETE = functions.messages.DeleteHistoryRequest
NOTIFY = functions.account.GetNotifySettingsRequest
FULL = functions.messages.GetFullChatRequest
CHANNEL_FULL = functions.channels.GetFullChannelRequest
PARTICIPANT = functions.channels.GetParticipantRequest


class Native(CreationNative):
    def __init__(self, kind="dm"):
        super().__init__()
        self.kind, self.boundary = kind, 31
        self.offsets, self.deletes, self.raw_deletes = [0], [], []
        self.dialog_hook, self.self_hook, self.reply_hook = None, None, None
        self.after_round, self.ordinary_calls = None, []

    @property
    def chat_id(self):
        return "17" if self.kind == "dm" else "-81" if self.kind == "basicGroup" else "-1000000000081"

    def target(self):
        return tl.InputPeerUser(17, 77) if self.kind == "dm" else tl.InputPeerChat(81) if self.kind == "basicGroup" else tl.InputPeerChannel(81, 77)

    def entity(self):
        if self.kind == "dm":
            return copy.deepcopy(self.user)
        if self.kind != "basicGroup":
            return tl.Channel(81, self.title, tl.ChatPhotoEmpty(), NOW, megagroup=True, access_hash=77, forum=self.kind == "forum")
        return tl.Chat(81, self.title, tl.ChatPhotoEmpty(), 2, NOW, 1, creator=True)

    def dialog(self):
        peer = tl.PeerUser(17) if self.kind == "dm" else tl.PeerChat(81) if self.kind == "basicGroup" else tl.PeerChannel(81)
        dialog = tl.Dialog(peer, self.boundary, 0, 0, 0, 0, 0, 0, tl.PeerNotifySettings())
        message = tl.Message(id=self.boundary, peer_id=peer, date=NOW, message="Synthetic only", from_id=tl.PeerUser(17))
        result = tl.messages.PeerDialogs([dialog], [message], [] if self.kind == "dm" else [self.entity()],
            [self.entity()] if self.kind == "dm" else [], tl.updates.State(1, 0, NOW, 1, 0))
        return self.dialog_hook(result) if self.dialog_hook else result

    async def ordinary(self, request):
        self.ordinary_calls.append(request)
        if type(request) is NOTIFY:
            return codec(tl.PeerNotifySettings())
        if type(request) is DIALOG:
            return codec(self.dialog())
        if type(request) is FULL and self.kind == "basicGroup":
            return tl.messages.ChatFull(tl.ChatFull(81, "", self.roster(), tl.PeerNotifySettings()), [self.entity()], [])
        raise AssertionError("Unexpected high-level request: " + type(request).__name__)

    async def body(self, original):
        if type(original) is MsgsAck:
            return None
        request = codec(original)
        self.calls.append(request)
        self.raw_requests.append(bytes(original))
        if self.before:
            await self.before(request)
        if type(request) is SELF:
            if request.id == [tl.InputUser(17, 0)]:
                return struct.pack("<Ii", 0x1cb5c415, 1) + bytes(self.user)
            assert request.id == [tl.InputUserSelf()]
            user = self.self_hook(copy.deepcopy(self.own)) if self.self_hook else self.own
            return struct.pack("<Ii", 0x1cb5c415, 1) + bytes(user)
        if type(request) is DIALOG:
            assert request.peers == [tl.InputDialogPeer(self.target())]
            return bytes(self.dialog())
        if type(request) is NOTIFY:
            assert request.peer == tl.InputNotifyPeer(self.target())
            return bytes(tl.PeerNotifySettings())
        if type(request) is FULL and self.kind == "basicGroup":
            assert request.chat_id == 81
            return bytes(tl.messages.ChatFull(tl.ChatFull(81, "", self.roster(), tl.PeerNotifySettings()), [self.entity()], []))
        if type(request) is CHANNEL_FULL and self.kind != "basicGroup":
            assert request.channel == tl.InputChannel(81, 77)
            full = tl.ChannelFull(81, "", 0, 0, 0, tl.PhotoEmpty(1), tl.PeerNotifySettings(), [], 0)
            return bytes(tl.messages.ChatFull(full, [self.entity()], []))
        if type(request) is PARTICIPANT:
            # A genuine optional photo-role refusal preserves ordinary group
            # metadata and is settled by this same original raw receive.
            return bytes(tl.RpcError(400, "USER_NOT_PARTICIPANT"))
        if type(request) is DELETE:
            self.deletes.append(request)
            self.raw_deletes.append(bytes(original))
            assert request.peer == self.target() and request.max_id == self.boundary
            assert request.just_clear is True and request.revoke is False
            assert request.min_date is None and request.max_date is None
            if self.reject:
                return bytes(tl.RpcError(*self.reject))
            offset = self.offsets.pop(0) if len(self.offsets) > 1 else self.offsets[0]
            result = tl.messages.AffectedHistory(1, 1, offset)
            if self.reply_hook:
                result = self.reply_hook(result)
            body = result if type(result) is bytes else bytes(result)
            if self.after_round:
                self.after_round(self)
            return body
        raise AssertionError("Unexpected raw request: " + type(request).__name__)


class Harness(CreationHarness):
    def spawn(self, coro):
        if not hasattr(self, "native_failures"):
            self.native_failures = []
        task = super().spawn(coro)
        def failed(task):
            if not task.cancelled():
                error = task.exception()
                if error is not None and len(self.native_failures) < 4:
                    self.native_failures.append("".join(traceback.format_exception(error)))
        task.add_done_callback(failed)
        return task

    @classmethod
    async def create(cls, kind="dm"):
        h = await super().create()
        register_diagnostics(lambda: "Original native fixture errors:\n" + "\n".join(h.native_failures))
        h.native = Native(kind)
        h.client.side_effect = h.native.ordinary
        async def ordinary_self(**kwargs):
            return codec(h.native.own)
        async def ordinary_target(peer):
            return h.native.target()
        h.client.get_me.side_effect = ordinary_self
        h.client.get_input_entity.side_effect = ordinary_target
        h.client._mb_entity_cache.extend([h.native.user], [h.native.entity()] if kind != "dm" else [])
        h.plugin.init_params = replace(h.plugin.init_params, api_version="1.11.0", plugin_dir=str(Path(__file__).resolve().parents[1]))
        h.plugin.core_api_version = (1, 11, 0)
        h.plugin._initialized = False
        h.waiters[7] = asyncio.Event()
        await h.conn._dispatch(encode_frame({"jsonrpc": "2.0", "id": 7, "method": "initialize", "params": to_wire(h.plugin.init_params)}))
        initialized = await h.wait(7)
        assert initialized["result"]["api_version"] == "1.17.0"
        assert initialized["result"]["capabilities"]["chat.clear"] == {"revoke": False, "review_profile": 1}
        assert clear.supported(h.plugin) and wire.pinned()
        h.review_tuple = None
        return h

    def intent(self, method=clear.READ):
        params = {"account_id": self.account.id, "chat_id": self.native.chat_id, "topic_id": None}
        if method == clear.METHOD:
            params.update(revoke=False, review=copy.deepcopy(self.review_tuple))
        return params

    async def begin(self, method=clear.READ, params=None, *, raw=None):
        return await super().begin(method, params, raw=raw)

    async def call(self, method=clear.READ, params=None):
        result = await self.wait(await self.begin(method, params))
        if method == clear.READ and "result" in result:
            metadata = result["result"]["conversation"].get("ext", {}).get("telegram", {}).get("clear_history")
            if metadata and metadata["can_clear"]:
                self.review_tuple = {key: metadata[key] for key in ("proof_id", "read_id", "boundary_id")}
        return result
