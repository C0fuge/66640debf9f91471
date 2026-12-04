"""Synthetic ADR0072 server through real SDK + original MTProtoSender receive.

SOURCE ONLY locally; Actions runs this fixture without network or real accounts.
"""
import asyncio
import copy
import struct
from dataclasses import replace

from telethon import functions, types as tl
from telethon.tl.types import MsgsAck
from clear_history_native import Harness as ClearHarness
from group_create_native import Native as CreationNative
from group_metadata_native import codec
from stub import NOW
from telegram_plugin import profile_photos as photo, profile_photo_wire as wire

SELF = functions.users.GetUsersRequest
PHOTOS = functions.photos.GetUserPhotosRequest
FILE = functions.upload.GetFileRequest
JPEG = b"\xff\xd8\xffsynthetic-photo\xff\xd9"


class Native(CreationNative):
    def __init__(self):
        super().__init__()
        self.data = JPEG
        self.photo = tl.Photo(91, -92, b"original-reference", NOW,
            [tl.PhotoSize("m", 320, 240, len(self.data))], 4)
        self.envelope = None
        self.list_hook = self.file_hook = self.self_hook = self.user_hook = None
        self.files = []

    async def body(self, original):
        if type(original) is MsgsAck:
            return None
        request = codec(original)
        self.calls.append(request)
        self.raw_requests.append(bytes(original))
        if self.before:
            await self.before(request)
        if type(request) is SELF:
            own = request.id == [tl.InputUserSelf()]
            assert own or request.id == [tl.InputUser(17, 77)]
            value = copy.deepcopy(self.own if own else self.user)
            hook = self.self_hook if own else self.user_hook
            if hook:
                value = hook(value)
            return struct.pack("<Ii", 0x1cb5c415, 1) + bytes(value)
        if type(request) is PHOTOS:
            assert type(request.user_id) in (tl.InputUserSelf, tl.InputUser)
            assert request.offset == 0 and request.max_id == 0 and request.limit == 1
            result = copy.deepcopy(self.envelope) if self.envelope is not None else tl.photos.Photos([copy.deepcopy(self.photo)], [])
            if self.list_hook:
                result = self.list_hook(result)
            return result if type(result) is bytes else bytes(result)
        if type(request) is FILE:
            self.files.append(request)
            assert request.precise is True and request.cdn_supported is False and request.limit == photo.CHUNK
            assert request.location == tl.InputPhotoFileLocation(91, -92, b"original-reference", "m")
            value = tl.upload.File(tl.storage.FileJpeg(), 0, self.data[request.offset:request.offset + request.limit])
            if self.file_hook:
                value = self.file_hook(request, value)
            return value if type(value) is bytes else bytes(value)
        raise AssertionError("Unexpected profile-photo RPC: " + type(request).__name__)


class Harness(ClearHarness):
    @classmethod
    async def create(cls, cache_dir):
        h = await super().create()
        h.native = Native()
        h.account.params = replace(h.account.params, cache_dir=str(cache_dir))
        h.account.cache_dir = cache_dir
        h.client.session.dc_id = 4
        # Original session local numeric cache; the global entity cache is not
        # authority for this purpose and all high-level client calls stay unused.
        h.client.session.get_input_entity = lambda peer: tl.InputPeerUser(peer.user_id, 77)
        assert photo.supported(h.plugin) and wire.pinned()
        return h

    def intent(self, method=photo.METHOD):
        return {"account_id": self.account.id, "user_id": "17", "limit": 1}

    async def begin(self, method=photo.METHOD, params=None, *, raw=None):
        return await super().begin(method, params, raw=raw)

    async def call(self, method=photo.METHOD, params=None):
        return await self.wait(await self.begin(method, params))
