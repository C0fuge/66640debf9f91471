"""Synthetic RPC bodies through the pinned production receive result decoder."""
import asyncio
import copy
import struct
from types import SimpleNamespace

from telethon import functions, types as tl
from telethon.extensions import BinaryReader
from telethon.network.mtprotosender import MTProtoSender

from group_metadata_native import Native, GroupMetadataStub, FULL, codec
from stub import NOW
from telegram_plugin import permissions_wire as wire

EDIT = functions.messages.EditChatDefaultBannedRightsRequest


def rights(mask=0, until=0):
    return BinaryReader(struct.pack("<IIi", 0x9f120418, mask, until)).tgread_object()


def wire_mask(body, mask, until=0):
    marker = struct.pack("<I", 0x9f120418)
    assert body.count(marker) == 1
    start = body.index(marker)
    return body[:start] + struct.pack("<IIi", 0x9f120418, mask, until) + body[start + 12:]


async def receive(body, request):
    # Match the actual MTProto receive result path, including the outer rpc_result
    # body extraction, request.read_result and BinaryReader's registered-class
    # dispatch. This runs on another task; no request context is propagated.
    raw_rpc = struct.pack("<Iq", 0xf35c6d01, 42) + body
    result = BinaryReader(raw_rpc).tgread_object()
    future = asyncio.get_running_loop().create_future()
    sender = SimpleNamespace(_pending_state={42: SimpleNamespace(request=request, future=future)},
        _log=SimpleNamespace(debug=lambda *args: None), _store_own_updates=lambda value: None)
    await asyncio.create_task(MTProtoSender._handle_rpc_result(sender, SimpleNamespace(obj=result)))
    return await future


class PermissionsNative(Native):
    def __init__(self, kind="supergroup"):
        super().__init__(kind)
        self.entity.default_banned_rights = rights()
        self.full_mask, self.ack_mask, self.raw_until = None, None, 0
        self.omit_ack_chats = True

    async def __call__(self, request):
        if type(request) not in (*FULL, EDIT):
            return await super().__call__(request)
        request = codec(request)
        self.calls.append(request)
        if self.request_hook is not None:
            await self.request_hook(request)
        if type(request) in FULL:
            self.full_calls += 1
            body = bytes(tl.messages.ChatFull(copy.deepcopy(self.full), [copy.deepcopy(self.entity)], []))
            if self.full_mask is not None:
                body = wire_mask(body, self.full_mask, self.raw_until)
            result = await receive(body, request)
            return await self.full_hook(result) if self.full_hook is not None else result
        assert request.peer == self.peer
        if self.reject is not None:
            raise self.reject
        self.entity.default_banned_rights = copy.deepcopy(request.banned_rights)
        event = tl.UpdateChatDefaultBannedRights(self.marked, copy.deepcopy(request.banned_rights), 1)
        body = bytes(tl.Updates([event], [], [] if self.omit_ack_chats else [copy.deepcopy(self.entity)], NOW, 1))
        if self.ack_mask is not None:
            body = wire_mask(body, self.ack_mask)
        reply = await receive(body, request)
        if self.after_write is not None:
            self.after_write(self)
        return self.reply_hook(reply) if self.reply_hook is not None else reply


class GroupPermissionsStub(GroupMetadataStub):
    def __init__(self, *args):
        super().__init__(*args)
        self.group_metadata = PermissionsNative("basicGroup" if self.mode == 241 else "supergroup")

    async def __call__(self, request):
        if type(request) is EDIT:
            return await self.group_metadata(request)
        return await super().__call__(request)
