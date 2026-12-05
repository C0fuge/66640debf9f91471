"""Synthetic layer233 server driven by real SDK initialization/raw MTProtoSender.

No network, helper call, entity-cache adoption, events or own-update ingestion.
"""
import asyncio
import copy
import struct
from dataclasses import replace
from datetime import UTC, datetime, timedelta
from pathlib import Path
from contact_hub_sdk.transport import encode_frame
from contact_hub_sdk.wire import to_wire
from telethon import functions, types as tl
from telethon.tl.types import MsgsAck
from group_create_native import Harness as CreationHarness
from group_metadata_native import codec
from stub import NOW
from telegram_plugin import group_join as join_module, group_join_wire as wire

SELF = functions.users.GetUsersRequest
CHECK = functions.messages.CheckChatInviteRequest
FULL = functions.channels.GetFullChannelRequest
PARTICIPANT = functions.channels.GetParticipantRequest
IMPORT = functions.messages.ImportChatInviteRequest
DIALOG = functions.messages.GetPeerDialogsRequest
NOTIFY = functions.account.GetNotifySettingsRequest
LINK = "https://t.me/+Synthetic_Only-123"


class Native:
    def __init__(self):
        self.cid, self.access_hash, self.title, self.about = 81, -77, "Reviewed 🦊", "Original about"
        self.own = tl.User(100, access_hash=1, first_name="Original", is_self=True)
        self.joined, self.form, self.combined, self.reject = False, "peek", False, None
        self.before, self.ack_hook, self.full_hook, self.check_hook, self.after_write = None, None, None, None, None
        self.calls, self.raw_requests, self.imports = [], [], []
        self.expires = datetime.now(UTC).replace(microsecond=0) + timedelta(seconds=300)
        self.entity_hook = None

    def entity(self):
        row = tl.Channel(self.cid, self.title, tl.ChatPhotoEmpty(), NOW,
            megagroup=True, left=not self.joined, access_hash=self.access_hash)
        return self.entity_hook(row) if self.entity_hook else row

    def full(self):
        return tl.ChannelFull(self.cid, self.about, 0, 0, 0, tl.PhotoEmpty(0), tl.PeerNotifySettings(), [], 1)

    def service(self):
        return tl.MessageService(id=31, peer_id=tl.PeerChannel(self.cid), date=NOW,
            from_id=tl.PeerUser(100), action=tl.MessageActionChatJoinedByLink(17), out=True)

    async def body(self, original):
        if type(original) is MsgsAck:
            return None
        request = codec(original)
        self.calls.append(request)
        self.raw_requests.append(bytes(original))
        if self.before:
            await self.before(request)
        if type(request) is SELF:
            assert request.id == [tl.InputUserSelf()]
            return struct.pack("<Ii", 0x1cb5c415, 1) + bytes(self.own)
        if type(request) is CHECK:
            assert request.hash == "Synthetic_Only-123"
            if self.form == "ordinary":
                result = tl.ChatInvite(self.title, tl.PhotoEmpty(0), 1, 0, megagroup=True, about=self.about)
            elif self.joined or self.form == "already":
                self.joined = True
                result = tl.ChatInviteAlready(self.entity())
            else:
                result = tl.ChatInvitePeek(self.entity(), self.expires)
            if self.check_hook:
                result = self.check_hook(result)
            return bytes(result)
        if type(request) is DIALOG:
            assert request.peers == [tl.InputDialogPeer(tl.InputPeerChannel(self.cid, self.access_hash))]
            dialog = tl.Dialog(tl.PeerChannel(self.cid), 31, 0, 0, 0, 0, 0, 0, tl.PeerNotifySettings())
            return bytes(tl.messages.PeerDialogs([dialog], [], [self.entity()], [], tl.updates.State(1, 0, NOW, 1, 0)))
        if type(request) is NOTIFY:
            assert request.peer == tl.InputNotifyPeer(tl.InputPeerChannel(self.cid, self.access_hash))
            return bytes(tl.PeerNotifySettings())
        if type(request) is FULL:
            assert request.channel == tl.InputChannel(self.cid, self.access_hash)
            result = tl.messages.ChatFull(self.full(), [self.entity()], [])
            if self.full_hook:
                result = self.full_hook(result)
            return bytes(result)
        if type(request) is PARTICIPANT:
            assert request.channel == tl.InputChannel(self.cid, self.access_hash)
            assert request.participant in (tl.InputPeerSelf(), tl.InputPeerUser(100, 1))
            return bytes(tl.channels.ChannelParticipant(tl.ChannelParticipantSelf(100, 17, NOW), [self.entity()], [self.own]))
        if type(request) is IMPORT:
            assert request.hash == "Synthetic_Only-123"
            self.imports.append(request)
            if self.reject:
                return bytes(tl.RpcError(*self.reject))
            self.joined = True
            update = tl.UpdateNewChannelMessage(self.service(), 1, 1)
            updates = (tl.UpdatesCombined([update], [], [self.entity()], NOW, 1, 1) if self.combined else
                tl.Updates([update], [], [self.entity()], NOW, 1))
            result = tl.messages.ChatInviteJoinResultOk(updates)
            if self.ack_hook:
                result = self.ack_hook(result)
            body = bytes(result)
            if self.after_write:
                self.after_write(self)
            return body
        raise AssertionError(type(request).__name__)


class Harness(CreationHarness):
    @classmethod
    async def create(cls):
        h = await super().create()
        h.native = Native()
        h.plugin.init_params = replace(h.plugin.init_params, api_version="1.10.0",
            plugin_dir=str(Path(__file__).resolve().parents[1]))
        h.plugin.core_api_version = (1, 10, 0)
        h.plugin._initialized = False
        h.waiters[8] = asyncio.Event()
        await h.conn._dispatch(encode_frame({"jsonrpc": "2.0", "id": 8, "method": "initialize",
            "params": to_wire(h.plugin.init_params)}))
        initialized = await h.wait(8)
        assert initialized["result"]["api_version"] == "1.13.0"
        assert initialized["result"]["capabilities"]["group.join_by_link"] is True
        assert initialized["result"]["capabilities"]["group.join_by_link.preview"] is True
        assert join_module.supported(h.plugin) and wire.pinned()
        return h

    def intent(self, method=join_module.PREVIEW):
        return {"account_id": self.account.id, "link": LINK}

    async def begin(self, method=join_module.PREVIEW, params=None, *, raw=None):
        return await super().begin(method, params, raw=raw)

    async def call(self, method=join_module.PREVIEW, params=None):
        return await self.wait(await self.begin(method, params))
