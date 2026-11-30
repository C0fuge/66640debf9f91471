"""One genuine issued sticker attempt: TL, actual owned lifetime and SDK wire."""
import asyncio
import os
import sys
from dataclasses import replace
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import AsyncMock

import pytest
from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.registry import METHODS
from contact_hub_sdk.testing import FakeCore, schema_check
from contact_hub_sdk.wire import to_wire
from telethon import errors as tg, functions, types as tl

from sticker_send_native import Native, codec
from sticker_stub import sticker
from stub import NOW
from telegram_plugin import sticker_send as sending, stickers
from telegram_plugin.plugin import TelegramPlugin


def fixture(kind="dm", *, plugin=None, name="a"):
    native = Native(kind)
    client = AsyncMock(side_effect=native.__call__)
    client.get_me.side_effect, client.get_input_entity.side_effect, client.get_messages.side_effect = native.get_me, native.entity, native.get_messages
    client.session = SimpleNamespace(close=lambda: None)
    account = SimpleNamespace(id=name, running=True, state="connected", data={"client": client})
    plugin = plugin or TelegramPlugin()
    plugin.accounts[name] = account
    catalog = stickers.catalog(account)
    catalog.me = 100
    batch = stickers.Batch(catalog)
    token = stickers.sticker_info(sticker(), batch).id
    batch.commit({})
    return plugin, account, client, native, token


def params(token, kind="dm", *, account="a", reply=False, **extra):
    return dto.StickersSendParams(account_id=account, chat_id="100" if kind == "saved" else "17" if kind == "dm" else "-8" if kind == "group" else "-1000000000008",
        sticker_id=token, topic_id="11" if kind == "forum" else None, reply_to=dto.ReplyTarget(message_id="7") if reply else None, **extra)


async def send(fix, **kwargs):
    plugin, account, _, native, token = fix
    return await plugin.sticker_send(account, params(token, native.kind, account=account.id, **kwargs))


def writes(native):
    return [q for q in native.calls if type(q) is functions.messages.SendMediaRequest]


def test_actual_tl_absent_clear_draft_flag_roundtrips_to_false_without_setting_bit():
    request = functions.messages.SendMediaRequest(tl.InputPeerUser(17, 999),
        tl.InputMediaDocument(tl.InputDocument(80, 81, b"synthetic-reference")), "")
    assert request.clear_draft is None
    encoded = bytes(request)
    assert int.from_bytes(encoded[4:8], "little") & (1 << 7) == 0
    decoded = codec(request)
    assert decoded.clear_draft is False
    assert bytes(decoded) == encoded


@pytest.mark.parametrize("kind", ["dm", "saved", "group", "mega", "forum", "broadcast"])
@pytest.mark.parametrize("reply", [False, True])
def test_one_exact_tl_document_scope_reply_and_actual_full_message_without_io(kind, reply):
    async def run():
        fix = fixture(kind)
        plugin, owner, client, native, token = fix
        if kind in ("mega", "forum", "broadcast"): native.sender = "channel"
        original = stickers.catalog(owner).resolve(token, "d")
        async with stickers.catalog(owner).lock:
            value = to_wire(await send(fix, reply=reply))
        request, = writes(native)
        assert request.CONSTRUCTOR_ID == 0x0330e77f and request.media.CONSTRUCTOR_ID == 0xa8763ab5
        assert request.media.id.file_reference == original.file_reference and type(request.random_id) is int
        assert value["message"]["id"] == "50" and value["message"]["direction"] == "out" and value["message"]["chat_id"] == params(token, kind).chat_id
        assert value["message"].get("topic_id") == ("11" if kind == "forum" else None)
        assert value["message"]["media"]["kind"] == "sticker" and value["message"]["media"]["sticker"]["format"] == "static"
        if kind in ("mega", "forum", "broadcast"): assert value["message"]["sender_id"] == "-1000000000008"
        if reply: assert request.reply_to.reply_to_msg_id == 7 and value["message"]["reply_to"]["message_id"] == "7"
        assert len(native.reads) == int(reply)
        assert client.get_me.await_count == 2 and plugin._sticker_send_pool["accounts"] == set()
        assert stickers.catalog(owner).waiters == 0 and len(stickers.catalog(owner).entries) == 2
        client.upload_file.assert_not_awaited();client.download_file.assert_not_awaited();client.send_file.assert_not_awaited()
        assert "file_reference" not in str(value) and "client_id" not in str(value)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("short", [True, False])
@pytest.mark.parametrize("sender", ["self", "absent"])
def test_short_or_missing_full_update_requires_one_exact_id_readback_and_preserves_observed_sender(short, sender):
    async def run():
        fix = fixture()
        _, _, _, native, _ = fix
        native.short, native.with_full, native.sender = short, False, sender
        value = to_wire(await send(fix))
        assert len(native.reads) == 1 and native.reads[0][1] == 50 and len(writes(native)) == 1
        assert value["message"].get("sender_id") == ("100" if sender == "self" else None)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("change", ["service", "ttl", "ttl-bool", "media-ttl", "foreign"])
def test_nonordinary_ephemeral_or_foreign_reply_refuses_before_send(change):
    async def run():
        fix = fixture()
        fix[3].reply_defect = change
        with pytest.raises(rpc.PluginError) as caught: await send(fix, reply=True)
        assert not caught.value.data.get("outcome") and not writes(fix[3])
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("option", ["silent", "schedule", "quote-text", "quote-offset"])
def test_optional_presence_never_silently_changes_or_loses_requested_behavior(option):
    async def run():
        fix = fixture()
        plugin, owner, client, native, token = fix
        p = params(token)
        if option == "silent": p.silent = False
        elif option == "schedule": p.schedule_at = NOW
        else: p.reply_to = dto.ReplyTarget(message_id="7", quote_text="" if option == "quote-text" else None, quote_offset=0 if option == "quote-offset" else None)
        with pytest.raises(rpc.NotSupported): await plugin.sticker_send(owner, p)
        assert native.calls == [] and client.get_me.await_count == 0
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("right", [None, False, "invalid"])
def test_broadcast_posting_right_is_observed_not_guessed(right):
    async def run():
        fix = fixture("broadcast")
        fix[3].rights = None if right is None else tl.ChatAdminRights(post_messages=False)
        if right == "invalid":
            async def malformed(request, value):
                if type(request) is functions.channels.GetChannelsRequest: value.chats[0].admin_rights = tl.ChatAdminRights(post_messages=1)
                return value
            fix[3].hook = malformed
        with pytest.raises(rpc.PluginError) as caught: await send(fix)
        assert not caught.value.data.get("outcome") and not writes(fix[3])
    asyncio.run(asyncio.wait_for(run(), 5))


def test_broadcast_creator_and_signature_profile_self_are_valid_without_sender_substitution():
    async def run():
        for sender in ("channel", "absent", "self"):
            fix = fixture("broadcast");fix[3].creator, fix[3].rights, fix[3].sender = True, None, sender
            value = to_wire(await send(fix))
            assert value["message"]["direction"] == "out" and len(writes(fix[3])) == 1
            assert value["message"].get("sender_id") == ("100" if sender == "self" else "-1000000000008")
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("change", ["min", "foreign", "monoforum", "topicless", "closed", "deleted", "short", "foreign-topic"])
def test_bounded_actual_channel_and_topic_topology_refuses_before_send(change):
    async def run():
        fix=fixture("mega" if change=="topicless" else "forum")
        async def alter(request,value):
            if type(request) is functions.channels.GetChannelsRequest:
                if change=="min":value.chats[0].min=True
                elif change=="foreign":value.chats[0].id=9
                elif change=="monoforum":value.chats[0].monoforum=True
                elif change=="topicless":value.chats[0].forum=True
            elif type(request) is functions.messages.GetForumTopicsByIDRequest:
                if change=="closed":value.topics[0].closed=True
                elif change=="deleted":value.topics=[tl.ForumTopicDeleted(11)]
                elif change=="short":value.topics[0].short=True
                elif change=="foreign-topic":value.topics[0].peer=tl.PeerChannel(9)
            return value
        fix[3].hook=alter
        with pytest.raises(rpc.PluginError) as caught:await send(fix)
        assert not caught.value.data.get("outcome") and not writes(fix[3])
    asyncio.run(asyncio.wait_for(run(),5))


def test_actual_cached_input_peer_self_does_not_replace_fresh_authenticated_send_self():
    async def run():
        from test_fresh_native_self import CachedClient
        fix=fixture();plugin,owner,_,native,token=fix;client=CachedClient();owner.data["client"]=client
        try:
            client.current=101
            assert (await client.get_me(input_peer=True)).user_id==100 and client.queries==[]
            with pytest.raises(rpc.Unavailable):await plugin.sticker_send(owner,params(token))
            assert len(client.queries)==1 and type(client.queries[0]) is functions.users.GetUsersRequest
            assert not writes(native) and client._mb_entity_cache.self_id==100
        finally:client.session.close()
    asyncio.run(asyncio.wait_for(run(),5))


@pytest.mark.parametrize("defect", ["id", "peer", "doc", "mime", "sender", "out", "post", "reply", "topic", "ttl", "view-once", "saved", "empty", "duplicate", "unmatched", "mask"])
def test_full_confirmation_defects_are_unknown_never_fake_success_or_second_send(defect):
    async def run():
        fix = fixture()
        native = fix[3]
        async def alter(request, result):
            if type(request) is not functions.messages.SendMediaRequest: return result
            raw = result.updates[1].message
            if defect == "id": raw.id = 51
            elif defect == "peer": raw.peer_id = tl.PeerUser(18)
            elif defect == "doc": raw.media.document.id = 81
            elif defect == "mime": raw.media.document.mime_type = "video/webm"
            elif defect == "sender": raw.from_id = tl.PeerUser(101)
            elif defect == "out": raw.out = False
            elif defect == "post": raw.post = True
            elif defect == "reply": raw.reply_to = tl.MessageReplyHeader(reply_to_msg_id=7)
            elif defect == "topic": raw.reply_to = tl.MessageReplyHeader(reply_to_msg_id=11, forum_topic=True)
            elif defect == "ttl": raw.ttl_period = 3
            elif defect == "view-once": raw.media.ttl_seconds = 2147483647
            elif defect == "saved": raw.saved_peer_id = tl.PeerUser(18)
            elif defect == "empty": result.updates[1].message = tl.MessageEmpty(50)
            elif defect == "duplicate": result.updates.append(result.updates[0])
            elif defect == "unmatched": result.updates[0].random_id += 1
            else: raw.media.document.attributes[0].mask = True
            if defect == "id": native.result = None  # Exact-ID readback is genuinely absent.
            return result
        native.hook = alter
        with pytest.raises(rpc.PluginError) as caught: await send(fix)
        assert caught.value.data["outcome"] == "unknown" and caught.value.data["retry_safe"] is False and len(writes(native)) == 1
        assert "synthetic" not in str(caught.value)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("mode", ["definite", "marked", "transport", "readback"])
def test_trusted_refusal_and_postdispatch_unknown_priority_are_distinct(mode):
    async def run():
        fix = fixture();native = fix[3]
        if mode in ("definite", "marked"):
            native.error = tg.StickerIdInvalidError(None)
            if mode == "marked": native.error.data = {"outcome": "unknown"}
        elif mode == "transport": native.error = ConnectionError("private-secret")
        else: native.short, native.reply_defect = True, "readback-error"
        with pytest.raises(rpc.PluginError) as caught: await send(fix)
        assert (caught.value.data.get("outcome") == "unknown") is (mode != "definite") and len(writes(native)) == 1
        assert "private-secret" not in str(caught.value)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("change", ["owner", "client", "catalog", "caps", "self", "run"])
def test_original_controls_after_actual_send_cannot_be_healed_by_current_replacements(change):
    async def run():
        fix = fixture();plugin, owner, client, native, _ = fix
        async def altered(request, value):
            if type(request) is functions.messages.SendMediaRequest:
                if change == "owner": plugin.accounts[owner.id] = SimpleNamespace(id=owner.id)
                elif change == "client": owner.data["client"] = AsyncMock()
                elif change == "catalog": stickers.revoke(owner);stickers.catalog(owner).me = 100
                elif change == "caps": plugin.capabilities = {**plugin.capabilities}
                elif change == "self": native.me = 101
                else: sending.invalidate(owner)
            return value
        native.hook = altered
        with pytest.raises(rpc.PluginError) as caught: await send(fix)
        assert caught.value.data.get("outcome") == "unknown" and len(writes(native)) == 1
    asyncio.run(asyncio.wait_for(run(), 5))


def test_four_actual_global_jobs_account_busy_lost_callers_cancel_and_stop_drain():
    async def run():
        plugin = TelegramPlugin();fixes = [fixture(plugin=plugin, name=name) for name in "abcde"]
        entered, cancelled, release, disconnected = asyncio.Queue(), asyncio.Queue(), asyncio.Event(), asyncio.Event()
        async def held(request, value):
            if type(request) is functions.messages.SendMediaRequest:
                await entered.put(None)
                try: await release.wait()
                except asyncio.CancelledError: await cancelled.put(None);await release.wait()
            return value
        for fix in fixes[:4]: fix[3].hook = held
        callers = [asyncio.create_task(send(fix)) for fix in fixes[:4]]
        stopping = waiter = None
        try:
            for _ in range(4): await entered.get()
            pool = plugin._sticker_send_pool
            for fix in (fixes[0], fixes[4]):
                with pytest.raises(rpc.Unavailable): await send(fix)
            assert len(pool["accounts"]) == len(pool["tasks"]) == 4 and not writes(fixes[4][3])
            for caller in callers:
                caller.cancel()
                with pytest.raises(rpc.PluginError) as caught: await caller
                assert caught.value.data["outcome"] == "unknown"
            begun = asyncio.Event()
            async def draining(): begun.set();await sending.drain(fixes[0][1])
            waiter = asyncio.create_task(draining());await begun.wait();waiter.cancel()
            with pytest.raises(asyncio.CancelledError): await waiter
            for actual in tuple(pool["tasks"]): actual.cancel()
            for _ in range(4): await cancelled.get()
            fixes[0][2].disconnect.side_effect = lambda: disconnected.set()
            stopping = asyncio.create_task(plugin.on_account_stop(fixes[0][1]));await disconnected.wait()
            assert not stopping.done() and len(pool["accounts"]) == 4
            release.set();await stopping
            for fix in fixes: await sending.drain(fix[1])
            assert pool["accounts"] == set() and all(len(writes(f[3])) == 1 for f in fixes[:4])
            assert (await send(fixes[4])).message.id == "50"
        finally:
            release.set();await asyncio.gather(*callers, return_exceptions=True)
            for fix in fixes: await sending.drain(fix[1])
            for task in (stopping, waiter):
                if task is not None: await asyncio.gather(task, return_exceptions=True)
    asyncio.run(asyncio.wait_for(run(), 5))


def test_actual_deadline_retains_cancellation_resistant_send_until_settlement(monkeypatch):
    async def run():
        fix = fixture();entered, cancelled, release = asyncio.Event(), asyncio.Event(), asyncio.Event()
        monkeypatch.setitem(METHODS, "stickers.send", replace(METHODS["stickers.send"], timeout_seconds=0.02))
        async def held(request, value):
            if type(request) is functions.messages.SendMediaRequest:
                entered.set()
                try: await release.wait()
                except asyncio.CancelledError: cancelled.set();await release.wait()
            return value
        fix[3].hook = held;caller = asyncio.create_task(send(fix))
        try:
            await entered.wait();await cancelled.wait();assert not caller.done() and fix[0]._sticker_send_pool["accounts"] == {"a"}
            release.set()
            with pytest.raises(rpc.RpcTimeout) as caught: await caller
            assert caught.value.data["outcome"] == "unknown" and len(writes(fix[3])) == 1
        finally: release.set();await asyncio.gather(caller, return_exceptions=True);await sending.drain(fix[1])
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.fixture
def send_core(tmp_path, request):
    root = Path(__file__).resolve().parents[1]
    bootstrap = """
import os,sys
def no_network(event,args):
    if event=='socket.connect':raise AssertionError('No network in sticker send tests.')
sys.addaudithook(no_network)
os.umask(0o077)
sys.path.insert(0,'tests')
from sticker_send_native import SendStub
from telegram_plugin.plugin import TelegramPlugin
plugin=TelegramPlugin(factory=SendStub)
if sys.argv[1]=='without-send':plugin.capabilities.pop('stickers.send')
if sys.argv[1]=='without-options':
    for key in ('send.silent','send.schedule','quote_reply'):plugin.capabilities.pop(key,None)
plugin.run()
"""
    with FakeCore([sys.executable, "-c", bootstrap, getattr(request, "param", "normal")], plugin_dir=root,
        tmp=tmp_path, env={**os.environ, "HOME":str(tmp_path/"home")}, check=schema_check(root.parents[1]/"schemas")) as core:
        yield core


@pytest.mark.parametrize("mode,unknown", [(110, None), (111, None), (112, False), (113, True), (114, True), (115, True)])
def test_actual_sdk_ndjson_recent_receipt_one_send_and_full_or_short_result(send_core, mode, unknown):
    core = send_core;assert core.initialize()["capabilities"]["stickers.send"] is True
    core.start("a", {"api_id":mode}, {"api_hash":"0"*32});core.event("status", account_id="a", state="connected")
    token = core.call("stickers.recent", {"account_id":"a", "limit":1})["stickers"][0]["id"]
    before = len(core.all_events);p = {"account_id":"a", "chat_id":"17", "sticker_id":token}
    if unknown is None:
        result=core.call("stickers.send",p);assert result["message"]["id"]=="50" and result["message"]["media"]["kind"]=="sticker"
    else:
        error=core.error("stickers.send",p);assert (error["data"].get("outcome")=="unknown") is unknown
        assert "private-send-error" not in str(error)
    assert len(core.all_events)==before,"handler emits no synthetic success or receipts"
    assert core.shutdown()==0


@pytest.mark.parametrize("send_core", ["without-options"], indirect=True)
@pytest.mark.parametrize("extra,cap", [({"silent":False},"send.silent"),({"schedule_at":"2030-01-02T03:04:05Z"},"send.schedule"),({"reply_to":{"message_id":"7","quote_text":""}},"quote_reply"),({"reply_to":{"message_id":"7","quote_offset":0}},"quote_reply")])
def test_actual_sdk_schema_valid_presence_gates_before_handler_for_false_time_zero_and_empty(send_core, extra, cap):
    core=send_core;core.initialize();core.start("a",{"api_id":110},{"api_hash":"0"*32});core.event("status",account_id="a",state="connected")
    # Invalid opaque token would fail inside the handler. Gate must win first.
    p={"account_id":"a","chat_id":"17","sticker_id":"never-issued",**extra}
    assert core.error("stickers.send",p)["data"]=={"code":"NOT_SUPPORTED","capability":cap}
    assert core.error("stickers.send",{**p,**{key:None for key in extra}})["data"]["code"]=="NOT_FOUND"
    assert core.shutdown()==0


@pytest.mark.parametrize("send_core",["without-send"],indirect=True)
def test_missing_send_capability_refuses_actual_sdk_handler(send_core):
    core=send_core;assert "stickers.send" not in core.initialize()["capabilities"]
    core.start("a",{"api_id":110},{"api_hash":"0"*32});core.event("status",account_id="a",state="connected")
    assert core.error("stickers.send",{"account_id":"a","chat_id":"17","sticker_id":"never-issued"})["data"]=={"code":"NOT_SUPPORTED","capability":"stickers.send"}
    assert core.shutdown()==0
