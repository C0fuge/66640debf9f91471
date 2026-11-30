"""Synthetic transport, actual pinned TL request/result and Bool decoding."""
import copy
import struct

from telethon import errors as tg, functions, types as tl
from telethon.extensions import BinaryReader

from sticker_stub import StickerStub, sticker


def codec(value):
    return BinaryReader(bytes(value)).tgread_object()


def bool_codec(value):
    return BinaryReader(struct.pack("<I", 0x997275b5 if value else 0xbc799737)).tgread_bool()


class Native:
    def __init__(self):
        self.rows, self.calls, self.reads, self.me = [sticker()], [], 0, 100
        self.rows[0].video_thumbs = [tl.VideoSize("f", 512, 256, 7)]
        self.hook, self.write_error, self.confirmed = None, None, True
        self.keep, self.refresh_references = False, False

    async def get_me(self, **kwargs):
        assert kwargs == {"input_peer": True}
        return codec(tl.InputPeerUser(self.me, 1000))

    async def __call__(self, request):
        request = codec(request)
        self.calls.append(request)
        if isinstance(request, functions.messages.GetFavedStickersRequest):
            assert request.hash == 0
            self.reads += 1
            rows = copy.deepcopy(self.rows)
            if self.refresh_references:
                for row in rows:
                    row.file_reference = b"observed-reference-" + str(self.reads).encode()
            result = codec(tl.messages.FavedStickers(123, [tl.StickerPack("🙂", [row.id for row in rows])], rows))
        else:
            assert isinstance(request, functions.messages.FaveStickerRequest)
            assert isinstance(request.id, tl.InputDocument)
            if self.write_error is not None:
                raise self.write_error
            if not self.keep:
                self.rows = [row for row in self.rows if row.id != request.id.id]
                if not request.unfave:
                    added = sticker(request.id.id, mime="video/webm" if request.id.id == 81 else "image/webp")
                    added.access_hash, added.file_reference = request.id.access_hash, request.id.file_reference
                    self.rows.append(added)
            result = bool_codec(self.confirmed)
        return await self.hook(request, result) if self.hook is not None else result


class FavoriteStub(StickerStub):
    def __init__(self, *args):
        super().__init__(*args)
        self.favorite_native = Native()
        if self.mode == 91:
            self.favorite_native.rows = []
        if self.mode == 95:
            self.favorite_native.confirmed = False
        if self.mode == 96:
            self.favorite_native.write_error = tg.StickerIdInvalidError(None)
        if self.mode == 97:
            self.favorite_native.write_error = ConnectionError("private-lost-favorite")
        if self.mode == 98:
            self.favorite_native.keep = True
        if self.mode == 99:
            error = tg.StickerIdInvalidError(None)
            error.data = {"outcome": "unknown"}
            self.favorite_native.write_error = error
        async def alter(request, result):
            if isinstance(request, functions.messages.GetFavedStickersRequest):
                if self.mode == 92:
                    return codec(tl.messages.FavedStickersNotModified())
                if self.mode == 93:
                    result.stickers.append(copy.deepcopy(result.stickers[0]))
                if self.mode == 94:
                    result.packs[0].documents = [999]
            return result
        self.favorite_native.hook = alter

    async def __call__(self, request):
        if isinstance(request, (functions.messages.GetFavedStickersRequest, functions.messages.FaveStickerRequest)):
            return await self.favorite_native(request)
        return await super().__call__(request)
