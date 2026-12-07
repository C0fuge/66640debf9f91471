"""Synthetic original-catalog checks with real pinned TL request constructors."""
import asyncio
import gzip

import pytest
from contact_hub_sdk import errors as rpc, types as dto
from telethon import functions as fn, types as tl

from test_saved_gifs import Client, document, owner, round_trip
from telegram_plugin import raw_transport, saved_gifs
from telegram_plugin.plugin import TelegramPlugin


def test_search_uses_configured_bot_and_opaque_original_cursor(tmp_path):
    class SearchClient(Client):
        async def __call__(self, request):
            if type(request) is fn.help.GetConfigRequest:
                self.requests.append(round_trip(request))
                config = tl.Config.__new__(tl.Config)
                config.gif_search_username, config.webfile_dc_id = "fixturegifbot", 4
                return config
            if type(request) is fn.contacts.ResolveUsernameRequest:
                self.requests.append(round_trip(request))
                return round_trip(tl.contacts.ResolvedPeer(tl.PeerUser(43), [],
                    [tl.User(43, access_hash=999, bot=True, bot_info_version=0, bot_inline_placeholder="Find")]))
            return await super().__call__(request)

    def page(identifier, offset=None):
        return tl.messages.BotResults(-17, [
            tl.BotInlineMediaResult(identifier, "gif", tl.BotInlineMessageMediaAuto(""), document=document()),
        ], 0, [], next_offset=offset)

    async def run():
        plugin = TelegramPlugin()
        client = SearchClient(page("result-one", "raw-offset"), page("result-two"))
        account = owner(plugin, tmp_path, client)
        params = dto.GifsSearchParams(account_id=account.id, query="cats")
        first = await plugin.gif_search(account, params)
        assert len(first.gifs) == 1 and first.next_cursor != "raw-offset"
        assert isinstance(client.requests[-1].peer, tl.InputPeerEmpty)
        assert client.requests[-1].query == "cats" and client.requests[-1].offset == ""
        assert client.requests[-2].username == "fixturegifbot"
        params.cursor = first.next_cursor
        params.query = "dogs"
        with pytest.raises(rpc.InvalidParams):
            await plugin.gif_search(account, params)
        params.query = "cats"
        second = await plugin.gif_search(account, params)
        assert len(second.gifs) == 1 and second.next_cursor is None
        assert client.requests[-1].offset == "raw-offset" and client.downloads == []
        with pytest.raises(rpc.NotFound):
            await plugin.gif_clip(account, dto.GifParams(account_id=account.id, gif_id=first.gifs[0].id))

    asyncio.run(run())


def test_original_gif_ack_requires_request_random_id_and_intended_document(tmp_path, monkeypatch):
    class SendClient(Client):
        async def get_input_entity(self, peer):
            return tl.InputPeerUser(peer.user_id, 77)

    async def run():
        plugin = TelegramPlugin()
        client = SendClient(tl.messages.SavedGifs(0, [document()]))
        account = owner(plugin, tmp_path, client)
        listed = await plugin.gif_list(account, dto.GifsListParams(account_id=account.id))
        params = dto.GifsSendParams(account_id=account.id, chat_id="18", gif_id=listed.gifs[0].id)
        requests = []
        ack_doc = document()

        async def confirmed(guard, request, *, mutation):
            assert mutation
            guard.state["dispatched"] = True
            response = round_trip(request)
            requests.append(response)
            sent = tl.Message(7, tl.PeerUser(18), ack_doc.date, "",
                out=True, from_id=tl.PeerUser(100), media=tl.MessageMediaDocument(document=ack_doc))
            return round_trip(tl.Updates([tl.UpdateMessageID(7, request.random_id), tl.UpdateNewMessage(sent, 3, 1)],
                [], [], ack_doc.date, 1))

        monkeypatch.setattr(raw_transport, "raw", confirmed)
        response = await plugin.gif_send(account, params)
        assert response.message.id == "7" and response.message.media.kind == "gif"
        assert type(requests[0]) is fn.messages.SendMediaRequest and requests[0].media.id.id == 80
        ack_doc = document(81)
        with pytest.raises(rpc.NetworkError) as failure:
            await plugin.gif_send(account, params)
        assert failure.value.data.get("outcome") == "unknown" and len(requests) == 2

    asyncio.run(run())


def test_custom_emoji_installed_pack_tokens_and_exact_documents(tmp_path):
    audio_free_asset = gzip.compress(b'{"w":100,"h":100,"fr":30,"ip":0,"op":30,"layers":[]}')
    emoji_pack = tl.StickerSet(5, 6, "Fixture pack", "fixture", 1, 0, emojis=True)
    asset = tl.Document(83, 84, b"fixture", document().date, "application/x-tgsticker",
        len(audio_free_asset), 2, [tl.DocumentAttributeCustomEmoji("✳", tl.InputStickerSetID(5, 6), free=True)])

    class EmojiClient(Client):
        async def __call__(self, request):
            if type(request) is fn.messages.GetCustomEmojiDocumentsRequest:
                self.requests.append(round_trip(request))
                return [round_trip(asset)]
            return await super().__call__(request)

    async def run():
        plugin = TelegramPlugin()
        client = EmojiClient(tl.messages.AllStickers(0, [emoji_pack]), tl.messages.StickerSet(emoji_pack, [], [], [asset]))
        client.payload = audio_free_asset
        account = owner(plugin, tmp_path, client)
        catalog = await plugin.emoji_packs(account, dto.EmojiPacksParams(account_id=account.id))
        assert catalog.packs[0].kind == "emoji" and catalog.packs[0].id != "5"
        pack = await plugin.emoji_pack(account, dto.EmojiPackParams(account_id=account.id, pack_id=catalog.packs[0].id))
        assert pack.stickers[0].id == "83" and pack.stickers[0].format == "animated"
        assert client.downloads == []
        files = await plugin.emoji_files(account, dto.EmojiCustomFilesParams(account_id=account.id, ids=["83"]))
        assert list(files.files) == ["83"]
        assert client.downloads[0][0].id == 83
        saved_gifs.invalidate(account)
        saved_gifs.activate(account)
        with pytest.raises(rpc.NotFound):
            await plugin.emoji_pack(account, dto.EmojiPackParams(account_id=account.id, pack_id=catalog.packs[0].id))

    asyncio.run(run())
