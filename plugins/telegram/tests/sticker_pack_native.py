"""Pinned TL constructors/codecs with synthetic installed-pack transport only."""
from telethon import functions, types as tl
from telethon.extensions import BinaryReader

from sticker_stub import StickerStub, pack_info, pack_response


def codec(value):
    with BinaryReader(bytes(value)) as reader:
        return reader.tgread_object()


class Native:
    def __init__(self):
        self.me, self.self_reads, self.calls, self.hook = 100, 0, [], None
        self.list_result = tl.messages.AllStickers(13, [pack_info(71), pack_info()])
        self.detail_result = pack_response()

    async def get_me(self):
        self.self_reads += 1
        return codec(tl.User(self.me, is_self=True, access_hash=777))

    async def __call__(self, request):
        request = codec(request)
        self.calls.append(request)
        assert request.hash == 0
        if type(request) is functions.messages.GetAllStickersRequest:
            value = codec(self.list_result)
        else:
            assert type(request) is functions.messages.GetStickerSetRequest
            assert type(request.stickerset) is tl.InputStickerSetID
            assert (request.stickerset.id, request.stickerset.access_hash) == (70, 71)
            value = codec(self.detail_result)
        return await self.hook(request, value) if self.hook is not None else value


class PackStub(StickerStub):
    def __init__(self, *args):
        super().__init__(*args)
        self.native = Native()
        if self.mode == 121:
            self.native.list_result.sets[-1].masks = True
        if self.mode == 122:
            self.native.detail_result.set.id = 99
        async def hook(request, value):
            if self.mode == 123:
                raise ConnectionError("private-native-error")
            if self.mode == 124:
                self.native.me = 101
            return value
        self.native.hook = hook

    async def get_me(self, **kwargs):
        assert kwargs == {}
        return await self.native.get_me()

    async def __call__(self, request):
        if isinstance(request, (functions.messages.GetAllStickersRequest, functions.messages.GetStickerSetRequest)):
            return await self.native(request)
        return await super().__call__(request)
