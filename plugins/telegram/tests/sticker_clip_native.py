"""Synthetic original main files; retrieval fixtures do not assert GUI decoding."""
import gzip

from telethon import functions, types as tl
from telethon.extensions import BinaryReader

from sticker_stub import StickerStub, sticker

TGS = gzip.compress(b'{"v":"5.5.2","w":512,"h":512,"layers":[]}', mtime=0)
WEBM = b"\x1a\x45\xdf\xa3synthetic-original-webm"


def codec(value):
    with BinaryReader(bytes(value)) as reader:
        return reader.tgread_object()


class ClipStub(StickerStub):
    @property
    def payload(self):
        return TGS if self.mode == 160 else WEBM

    async def __call__(self, request):
        if type(request) is functions.messages.GetRecentStickersRequest:
            request = codec(request)
            assert request.hash == 0 and request.attached is False
            doc = sticker(mime="application/x-tgsticker" if self.mode == 160 else "video/webm")
            doc.size = len(self.payload)
            return codec(tl.messages.RecentStickers(12, [], [doc, sticker(81)], [1, 2]))
        return await super().__call__(request)

    async def download_file(self, location, *, file, file_size, dc_id, progress_callback):
        location = codec(location)
        assert type(location) is tl.InputDocumentFileLocation
        assert (location.id, location.access_hash, location.file_reference, location.thumb_size,
                dc_id, file_size) == (80, 81, b"synthetic-sticker-reference", "", 2, len(self.payload))
        file.write(self.payload)
        await progress_callback(len(self.payload), len(self.payload))
        return None
