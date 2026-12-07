import asyncio
import stat
import struct
from datetime import datetime, timezone
from pathlib import Path
from types import SimpleNamespace

import pytest
from contact_hub_sdk import errors as rpc, types as dto
from telethon import functions, types as tl
from telethon.extensions import BinaryReader

from sticker_stub import JPEG
from telegram_plugin import saved_gifs
from telegram_plugin.plugin import TelegramPlugin


def box(kind, data):
    return struct.pack(">I4s", 8 + len(data), kind) + data


# A synthetic box sequence for the container checks, not a decodable movie.
CLIP = box(b"ftyp", b"isom\x00\x00\x00\x00mp41") + box(b"moov", box(b"mvhd", b"header")) + box(b"mdat", b"media")


def round_trip(value):
    with BinaryReader(bytes(value)) as reader:
        return reader.tgread_object()


def document(identifier=80, *, thumb=None):
    return tl.Document(identifier, -71, b"reference", datetime(2026, 1, 1, tzinfo=timezone.utc),
                       "video/mp4", len(CLIP), 2,
                       [tl.DocumentAttributeAnimated(), tl.DocumentAttributeVideo(1.25, 160, 90)],
                       thumbs=[] if thumb is None else [thumb])


class Client:
    def __init__(self, *responses):
        self.responses = list(responses)
        self.requests, self.downloads = [], []
        self._sender = SimpleNamespace(_connection=object())
        self.me = (100, 1)
        self.payload = CLIP
        self.entered, self.release = None, None

    async def get_me(self):
        return tl.User(self.me[0], is_self=True, access_hash=self.me[1])

    async def __call__(self, request):
        self.requests.append(round_trip(request))
        return round_trip(self.responses.pop(0))

    async def download_file(self, location, *, file, file_size, dc_id):
        self.downloads.append((round_trip(location), file_size, dc_id))
        if self.entered is not None:
            self.entered.set()
            await self.release.wait()
        file.write(self.payload)


def owner(plugin, tmp_path, client, identifier="a"):
    account = SimpleNamespace(id=identifier, running=True, state="connected", plugin=plugin,
                              cache_dir=tmp_path / identifier,
                              data={"client": client, "chat_settings_self_key": client.me})
    plugin.accounts[identifier] = account
    saved_gifs.activate(account)
    return account


def test_original_saved_list_and_per_account_thumb_clip_cache(tmp_path):
    async def exercise():
        plugin = TelegramPlugin()
        assert plugin.capabilities.get("gifs") is True
        assert plugin.capabilities.get("gifs.search") is True
        assert plugin.capabilities.get("gifs.send") is True
        client = Client(tl.messages.SavedGifs(9, [document(80, thumb=tl.PhotoCachedSize("m", 16, 16, JPEG)),
                                               document(81), tl.DocumentEmpty(82)]))
        account = owner(plugin, tmp_path, client)
        listed = await plugin.gif_list(account, dto.GifsListParams(account_id=account.id, limit=1))
        assert len(client.requests) == 1 and type(client.requests[0]) is functions.messages.GetSavedGifsRequest
        assert client.requests[0].hash == 0 and client.downloads == []
        assert len(listed.gifs) == 1 and listed.next_cursor is None
        item = listed.gifs[0]
        assert (item.width, item.height, item.duration, item.mime, item.thumb_path, item.path) == (160, 90, 2, "video/mp4", None, None)
        params = dto.GifParams(account_id=account.id, gif_id=item.id)
        other = owner(plugin, tmp_path, Client(), "b")
        with pytest.raises(rpc.NotFound):
            await plugin.gif_clip(other, dto.GifParams(account_id=other.id, gif_id=item.id))
        with pytest.raises(rpc.NotFound):
            await plugin.gif_clip(account, dto.GifParams(account_id=account.id, gif_id="80"))
        thumb = Path((await plugin.gif_thumb(account, params)).path)
        assert thumb.suffix == ".jpg" and thumb.read_bytes() == JPEG and client.downloads == []
        clip = Path((await plugin.gif_clip(account, params)).path)
        assert clip.suffix == ".mp4" and clip.read_bytes() == CLIP
        for path in (thumb, clip):
            assert path.parent == account.cache_dir / "telegram-media" and stat.S_IMODE(path.stat().st_mode) == 0o600
        (location, size, dc_id), = client.downloads
        assert type(location) is tl.InputDocumentFileLocation
        assert (location.id, location.access_hash, location.file_reference, location.thumb_size, size, dc_id) == (80, -71, b"reference", "", len(CLIP), 2)
        saved_gifs.invalidate(account)
        saved_gifs.activate(account)
        with pytest.raises(rpc.NotFound):
            await plugin.gif_thumb(account, params)
        assert len(client.downloads) == 1
    asyncio.run(exercise())


def test_explicit_native_thumb_and_invalid_clip_leave_no_partial_file(tmp_path):
    async def exercise():
        plugin = TelegramPlugin()
        client = Client(tl.messages.SavedGifs(9, [document(thumb=tl.PhotoSize("m", 20, 20, len(JPEG)))]))
        account = owner(plugin, tmp_path, client)
        result = await plugin.gif_list(account, dto.GifsListParams(account_id=account.id))
        params = dto.GifParams(account_id=account.id, gif_id=result.gifs[0].id)
        client.payload = JPEG
        thumb = await plugin.gif_thumb(account, params)
        assert Path(thumb.path).read_bytes() == JPEG
        (location, size, dc_id), = client.downloads
        assert (location.id, location.thumb_size, size, dc_id) == (80, "m", len(JPEG), 2)
        client.payload = CLIP[:-1]
        with pytest.raises(rpc.Unavailable):
            await plugin.gif_clip(account, params)
        client.payload = b"X" + CLIP[1:]
        with pytest.raises(rpc.NotSupported):
            await plugin.gif_clip(account, params)
        assert list(Path(thumb.path).parent.iterdir()) == [Path(thumb.path)]
    asyncio.run(exercise())


def test_not_modified_and_duplicate_are_not_a_successful_empty_catalog(tmp_path):
    async def exercise():
        plugin = TelegramPlugin()
        client = Client(tl.messages.SavedGifs(9, [document()]), tl.messages.SavedGifsNotModified(),
                        tl.messages.SavedGifs(10, [document(), document()]), tl.messages.SavedGifs(11, []))
        account = owner(plugin, tmp_path, client)
        params = dto.GifsListParams(account_id=account.id)
        catalog = account.data["saved_gif_catalog"]
        await plugin.gif_list(account, params)
        original = catalog.references
        for _ in range(2):
            with pytest.raises(rpc.Unavailable):
                await plugin.gif_list(account, params)
            assert catalog.references is original and len(original) == 1
        assert (await plugin.gif_list(account, params)).gifs == []
        assert catalog.references == {}
    asyncio.run(exercise())


def test_lost_caller_cannot_release_busy_download_or_publish_bytes(tmp_path):
    async def exercise():
        plugin = TelegramPlugin()
        client = Client(tl.messages.SavedGifs(9, [document()]))
        account = owner(plugin, tmp_path, client)
        result = await plugin.gif_list(account, dto.GifsListParams(account_id=account.id))
        params = dto.GifParams(account_id=account.id, gif_id=result.gifs[0].id)
        client.entered, client.release = asyncio.Event(), asyncio.Event()
        caller = asyncio.create_task(plugin.gif_clip(account, params))
        await asyncio.wait_for(client.entered.wait(), 1)
        caller.cancel()
        with pytest.raises(rpc.Cancelled):
            await caller
        assert len(account.data["saved_gif_tasks"]) == 1 and len(plugin._saved_gif_jobs) == 1
        with pytest.raises(rpc.Unavailable):
            await plugin.gif_clip(account, params)
        client.release.set()
        await saved_gifs.drain(account)
        assert plugin._saved_gif_jobs == {} and not account.cache_dir.exists()
        assert len(client.downloads) == 1
    asyncio.run(exercise())
