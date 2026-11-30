"""Use pinned TelegramClient.get_me itself with a populated stale self cache."""
import asyncio
from types import SimpleNamespace
from unittest.mock import AsyncMock

import pytest
from contact_hub_sdk import errors as rpc, types as dto
from telethon import TelegramClient, functions, types as tl
from telethon.extensions import BinaryReader
from telethon.sessions import MemorySession

from folders_native import Native as FolderNative
from sticker_stub import JPEG, sticker
from telegram_plugin import stickers
from telegram_plugin.plugin import TelegramPlugin


class CachedClient(TelegramClient):
    def __init__(self):
        super().__init__(MemorySession(), 1, "0" * 32, request_retries=0, flood_sleep_threshold=0)
        self._mb_entity_cache.set_self_user(100, False, 123)
        self.current, self.queries, self.change = 100, [], False
        self.folder = FolderNative()
        self.download_file = AsyncMock(side_effect=self.download)

    async def __call__(self, request, **kwargs):
        request = BinaryReader(bytes(request)).tgread_object()
        self.queries.append(request)
        if isinstance(request, functions.users.GetUsersRequest):
            assert len(request.id) == 1 and type(request.id[0]) is tl.InputUserSelf
            return [BinaryReader(bytes(tl.User(self.current, is_self=True, access_hash=456))).tgread_object()]
        assert type(request) is functions.messages.GetDialogFiltersRequest
        result = await self.folder(request)
        if self.change: self.current = 101
        return result

    async def download(self, location, *, file, file_size, dc_id, progress_callback):
        assert type(location) is tl.InputDocumentFileLocation and location.id == 80
        assert file_size == len(JPEG) and dc_id == 2
        file.write(JPEG)
        await progress_callback(len(JPEG), len(JPEG))
        if self.change: self.current = 101


@pytest.mark.parametrize("kind", ["folder", "thumbnail"])
@pytest.mark.parametrize("when", ["before", "after"])
def test_actual_get_me_bypasses_old_cached_self_before_and_after_metadata(tmp_path, kind, when):
    async def run():
        client = CachedClient()
        owner = SimpleNamespace(id="a", running=True, state="connected", data={"client": client},
            cache_dir=tmp_path / "cache", progress=AsyncMock())
        plugin = TelegramPlugin()
        plugin.core_api_version = (1, 3, 0)
        plugin.capabilities.update({"folders": True, "folders.matching": True})
        plugin.accounts["a"] = owner
        catalog = stickers.catalog(owner)
        catalog.me = 100
        batch = stickers.Batch(catalog)
        token = stickers.sticker_info(sticker(cached=False), batch).id
        batch.commit({})
        async def read():
            if kind == "folder": return await plugin.folder_list(owner, dto.AccountParams(account_id="a"))
            return await plugin.sticker_thumb(owner, dto.StickerParams(account_id="a", sticker_id=token))
        try:
            if kind == "folder":
                await read()  # Establish the original folder work identity genuinely.
                client.queries.clear()
            client.current = 101 if when == "before" else 100
            client.change = when == "after"
            # Demonstrate the exact locked API branch that caused the bug: no
            # request and stale cached100, despite a different authenticated self.
            cached = await client.get_me(input_peer=True)
            assert cached.user_id == 100 and client.queries == []
            with pytest.raises(rpc.Unavailable): await read()
            fresh = [q for q in client.queries if type(q) is functions.users.GetUsersRequest]
            assert len(fresh) == (1 if when == "before" else 2)
            assert client._mb_entity_cache.self_id == 100, "cache was not healed to make the check pass"
            if kind == "thumbnail" and when == "before": client.download_file.assert_not_awaited()
            if kind == "folder": assert len(client.folder.calls) == (1 if when == "before" else 2)
        finally:
            client.session.close()
    asyncio.run(asyncio.wait_for(run(), 5))
