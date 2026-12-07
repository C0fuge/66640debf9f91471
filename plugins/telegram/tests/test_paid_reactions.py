import asyncio
import gzip
import json
from types import SimpleNamespace
from unittest.mock import AsyncMock

import pytest
from contact_hub_sdk import errors as rpc, types as dto
from telethon import functions, types as tl
from telethon.extensions import BinaryReader

from stub import NOW, row
from telegram_plugin import paid_reactions as paid, reaction_effects as effects


def fixture(monkeypatch, *, receipt=True):
    client = AsyncMock()
    client._sender = object()
    client.get_me.return_value = tl.User(100, is_self=True, access_hash=7)
    client.get_input_entity.return_value = tl.InputPeerChannel(9, 8)
    client.get_messages.return_value = row(4, tl.PeerChannel(9), post=True)
    full = tl.ChannelFull(9, "", 0, 0, 0, tl.ChatPhotoEmpty(), tl.PeerNotifySettings(), [], 0,
                          paid_reactions_available=True)
    channel = tl.Channel(9, "Channel", tl.ChatPhotoEmpty(), NOW, broadcast=True, access_hash=8)
    client.return_value = tl.messages.ChatFull(full, [channel], [])
    account = SimpleNamespace(id="a", running=True, state="connected", data={"client": client})
    plugin = SimpleNamespace(accounts={"a": account}, capabilities={"paid.react": True})
    async def original(guard, request, *, mutation):
        decoded = BinaryReader(bytes(request)).tgread_object()
        assert type(decoded) is functions.messages.SendPaidReactionRequest
        assert decoded.count == 3 and decoded.msg_id == 4 and decoded.peer == tl.InputPeerChannel(9, 8)
        assert type(decoded.private) is tl.PaidReactionPrivacyAnonymous
        guard.state["dispatched"] = True
        if not receipt:
            return tl.UpdatesTooLong()
        state = tl.MessageReactions([tl.ReactionCount(tl.ReactionPaid(), 3)],
            top_reactors=[tl.MessageReactor(3, my=True, anonymous=True)])
        return tl.Updates([tl.UpdateMessageReactions(tl.PeerChannel(9), 4, state)], [], [], NOW, 1)
    send = AsyncMock(side_effect=original)
    monkeypatch.setattr(paid.raw_transport, "raw", send)
    params = dto.ReactionsPaidParams(account_id="a", chat_id="-1000000000009", message_id="4", count=3, anonymous=True)
    return plugin, account, client, params, send


def test_original_paid_receipt_and_missing_receipt_never_reads_or_retries(monkeypatch):
    async def exercise():
        plugin, account, client, params, send = fixture(monkeypatch)
        result = await paid.paid(plugin, account, client, params)
        assert result.message.reactions[0].my_count == 3
        assert client.get_messages.await_count == 1 and send.await_count == 1
        plugin, account, client, params, send = fixture(monkeypatch, receipt=False)
        with pytest.raises(rpc.Internal) as error:
            await paid.paid(plugin, account, client, params)
        assert error.value.data["outcome"] == "unknown"
        assert send.await_count == 1 and client.get_messages.await_count == 1
    asyncio.run(exercise())


def test_explicit_amount_anonymity_and_current_eligibility(monkeypatch):
    async def exercise():
        for count, anonymous in [(True, True), (0, True), (3, None), (3, 1)]:
            plugin, account, client, params, send = fixture(monkeypatch)
            params.count, params.anonymous = count, anonymous
            with pytest.raises(rpc.InvalidParams):
                await paid.paid(plugin, account, client, params)
            send.assert_not_awaited()
        plugin, account, client, params, send = fixture(monkeypatch)
        client.get_messages.return_value.post = False
        with pytest.raises(rpc.NotSupported):
            await paid.paid(plugin, account, client, params)
        send.assert_not_awaited()
    asyncio.run(exercise())


def test_actual_stars_amount_and_fractional_balance():
    async def exercise():
        client = AsyncMock()
        client.get_me.return_value = tl.User(100, is_self=True, access_hash=7)
        client.return_value = tl.payments.StarsStatus(tl.StarsAmount(12, 0), [], [])
        assert (await paid.balance(client)).balance == 12
        assert type(client.call_args.args[0]) is functions.payments.GetStarsStatusRequest
        client.return_value.balance.nanos = 1
        assert (await paid.balance(client)).balance is None
    asyncio.run(exercise())


def test_shape_tgs_bounded_no_external_or_expression_content():
    shape = {"v": "5.7", "w": 128, "h": 128, "fr": 30, "ip": 0, "op": 60,
             "layers": [{"ty": 4, "shapes": []}]}
    assert json.loads(effects.shape_json(gzip.compress(json.dumps(shape).encode()))) == shape
    for altered in [{**shape, "assets": [{"p": "https://invalid"}]},
                    {**shape, "layers": [{"ty": 5}]}, {**shape, "x": "expression"},
                    {**shape, "op": 181}]:
        with pytest.raises(rpc.NotSupported):
            effects.shape_json(gzip.compress(json.dumps(altered).encode()))
    with pytest.raises(rpc.NotSupported):
        effects.shape_json(gzip.compress(b" " * (effects.JSON_LIMIT + 1)))


def test_original_sender_receive_owns_the_paid_receipt(monkeypatch):
    from group_create_native import Harness
    from telegram_plugin import raw_transport
    original_raw = raw_transport.raw
    async def exercise():
        harness = await Harness.create()
        try:
            plugin, account, client, params, _ = fixture(monkeypatch)
            monkeypatch.setattr(raw_transport, "raw", original_raw)
            client._sender = harness.sender
            sent = []
            async def body(request):
                decoded = BinaryReader(bytes(request)).tgread_object()
                assert type(decoded) is functions.messages.SendPaidReactionRequest
                sent.append(decoded)
                state = tl.MessageReactions([tl.ReactionCount(tl.ReactionPaid(), 3)],
                    top_reactors=[tl.MessageReactor(3, my=True, anonymous=True)])
                return bytes(tl.Updates([tl.UpdateMessageReactions(tl.PeerChannel(9), 4, state)], [], [], NOW, 1))
            harness.native.body = body
            result = await paid.paid(plugin, account, client, params)
            assert result.message.reactions[0].my_count == 3 and len(sent) == 1
            assert harness.sender._updates_queue.empty()
        finally:
            await harness.close()
    from native_case import run
    run(exercise(), timeout=6)


def test_effect_download_uses_original_reaction_document_and_exact_size(monkeypatch, tmp_path):
    from telegram_plugin.plugin import TelegramPlugin
    async def exercise():
        shape = {"w": 128, "h": 128, "fr": 30, "ip": 0, "op": 60,
                 "layers": [{"ty": 4, "shapes": [], "ks": {"p": {"k": [0, 0]}}}]}
        content = gzip.compress(json.dumps(shape).encode())
        document = tl.Document(7, 8, b"original", NOW, "application/x-tgsticker", len(content), 2, [])
        available = tl.AvailableReaction("❤️", "Heart", document, document, document, document, document)
        client = AsyncMock()
        client.get_me.return_value = tl.User(100, is_self=True, access_hash=7)
        client.return_value = tl.messages.AvailableReactions(1, [available])
        async def download(location, *, file, file_size, dc_id):
            assert location == tl.InputDocumentFileLocation(7, 8, b"original", "")
            assert file_size == len(content) and dc_id == 2
            file.write(content)
        client.download_file.side_effect = download
        account = SimpleNamespace(id="a", running=True, state="connected", data={"client": client}, cache_dir=tmp_path)
        plugin = SimpleNamespace(accounts={"a": account}, capabilities={"reactions.effects": True})
        params = dto.ReactionsEffectParams(account_id="a", key=dto.ReactionKey(emoji="❤️"))
        # Restricted local runners may deny socketpair.send (EPERM), which
        # prevents executor callbacks from waking asyncio's self-pipe. Timers
        # keep the real loop alive without replacing the actual executor/FS work.
        async def heartbeat():
            while True:
                await asyncio.sleep(0.01)
        tick = asyncio.create_task(heartbeat())
        try:
            result = await effects.effect(plugin, account, client, params)
        finally:
            tick.cancel()
            await asyncio.gather(tick, return_exceptions=True)
        from pathlib import Path
        assert json.loads(Path(result.path).read_bytes()) == shape
        assert TelegramPlugin.capabilities["reactions.effects"] is True
        assert client.download_file.await_count == 1
    from native_case import run
    run(exercise(), timeout=6)


def test_full_message_read_distinguishes_empty_from_incomplete_reactions(monkeypatch):
    from telegram_plugin import actions
    async def exercise():
        _, _, client, params, _ = fixture(monkeypatch)
        request = dto.MessagesGetParams(account_id=params.account_id, chat_id=params.chat_id, message_id=params.message_id)
        async def original(client, peer, raw):
            return raw
        assert (await actions.get(client, request, hydrate=original)).message.reactions == []
        client.get_messages.return_value.reactions = tl.MessageReactions([], min=True)
        assert (await actions.get(client, request, hydrate=original)).message.reactions is None
        client.get_messages.return_value.reactions = None
        client.get_messages.return_value.post = False
        assert (await actions.get(client, request, hydrate=original)).message.reactions is None
    asyncio.run(exercise())


def test_sdk_cancellation_during_reads_vetoes_paid_dispatch(monkeypatch):
    async def exercise():
        plugin, account, client, params, send = fixture(monkeypatch)
        context = SimpleNamespace(raw_params={"count": 3, "anonymous": True}, cancelled=False)
        monkeypatch.setattr(paid, "current_request", lambda: context)

        async def original(*_args, **_kwargs):
            context.cancelled = True
            return row(4, tl.PeerChannel(9), post=True)

        client.get_messages.side_effect = original
        with pytest.raises(rpc.Cancelled):
            await paid.paid(plugin, account, client, params)
        send.assert_not_awaited()
    asyncio.run(exercise())
