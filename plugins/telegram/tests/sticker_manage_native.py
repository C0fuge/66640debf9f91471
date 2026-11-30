"""Actual pinned TL pack/favorite/send transport, synthetic independent accounts."""
import copy

from telethon import functions, types as tl, errors as tg
from telethon.extensions import BinaryReader

from sticker_stub import StickerStub, pack_info, pack_response, sticker
from sticker_favorites_native import Native as Favorites, bool_codec
from sticker_send_native import Native as Sender
from stub import NOW


def codec(value):
    with BinaryReader(bytes(value)) as reader:
        return reader.tgread_object()


WRITES = (functions.messages.InstallStickerSetRequest, functions.messages.UninstallStickerSetRequest,
          functions.messages.FaveStickerRequest, functions.messages.SendMediaRequest)


class Native:
    def __init__(self):
        self.me, self.self_reads, self.reads, self.calls = 100, 0, 0, []
        self.installed, self.archived = False, False
        self.hook, self.error, self.keep, self.defect = None, None, False, None
        self.install_ack, self.uninstall_ack = tl.messages.StickerSetInstallResultSuccess(), True
        self.favorite, self.sender = Favorites(), Sender()

    async def get_me(self, **kwargs):
        assert kwargs == {}
        self.self_reads += 1
        return codec(tl.User(self.me, is_self=True, access_hash=777))

    async def __call__(self, request):
        request = codec(request); self.calls.append(request)
        if type(request) is functions.messages.GetStickerSetRequest:
            assert request.hash == 0 and type(request.stickerset) is tl.InputStickerSetID
            assert (request.stickerset.id, request.stickerset.access_hash) == (70, 71)
            self.reads += 1
            result = pack_response()
            result.set.installed_date, result.set.archived = NOW if self.installed else None, self.archived
            if self.defect == "pre-count" or self.reads > 1 and self.defect == "post-count": result.set.count += 1
            if self.reads > 1 and self.defect == "post-hash": result.set.access_hash += 1
            if self.reads > 1 and self.defect == "post-empty": result = tl.messages.StickerSetNotModified()
            result = codec(result)
        elif type(request) in (functions.messages.InstallStickerSetRequest, functions.messages.UninstallStickerSetRequest):
            assert type(request.stickerset) is tl.InputStickerSetID
            assert (request.stickerset.id, request.stickerset.access_hash) == (70, 71)
            if self.error is not None: raise self.error
            desired = type(request) is functions.messages.InstallStickerSetRequest
            if desired: assert request.archived is False
            if not self.keep: self.installed, self.archived = desired, False
            result = codec(self.install_ack) if desired else bool_codec(self.uninstall_ack) if type(self.uninstall_ack) is bool else self.uninstall_ack
        elif type(request) is functions.messages.GetAllStickersRequest:
            assert request.hash == 0
            result = codec(tl.messages.AllStickers(13, [pack_info()] if self.installed and not self.archived else []))
        elif type(request) is functions.messages.GetRecentStickersRequest:
            assert request.hash == 0 and request.attached is False
            result = codec(tl.messages.RecentStickers(12, [], [sticker()], [1]))
        elif type(request) in (functions.messages.GetFavedStickersRequest, functions.messages.FaveStickerRequest):
            result = await self.favorite(request)
        elif type(request) is functions.messages.SendMediaRequest:
            result = await self.sender(request)
        else:
            raise AssertionError(type(request))
        return await self.hook(request, result) if self.hook is not None else result


class ManageStub(StickerStub):
    def __init__(self, *args):
        super().__init__(*args)
        self.native = Native()
        if self.mode in (132, 138): self.native.installed = True
        if self.mode == 131:
            self.native.install_ack = tl.messages.StickerSetInstallResultArchive([tl.StickerSetNoCovered(pack_info(90))])
        if self.mode == 132: self.native.uninstall_ack = False
        if self.mode == 133: self.native.error = ConnectionError("private-management-error")
        if self.mode in (134, 135):
            self.native.error = tg.StickersetInvalidError(None)
            if self.mode == 135: self.native.error.data = {"outcome": "unknown"}
        if self.mode == 136: self.native.keep = True
        async def hook(request, result):
            if self.mode == 137 and type(request) in WRITES: self.native.me = 101
            return result
        self.native.hook = hook

    async def get_me(self, **kwargs):
        return await self.native.get_me(**kwargs)

    async def __call__(self, request):
        if isinstance(request, (functions.messages.GetAllStickersRequest, functions.messages.GetStickerSetRequest, functions.messages.GetFavedStickersRequest, *WRITES)):
            return await self.native(request)
        return await super().__call__(request)
