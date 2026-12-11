"""Read-only owned work, actual pinned constructors and SDK NDJSON/schema wire."""
import asyncio
import copy
from dataclasses import replace
from datetime import timedelta
from types import SimpleNamespace
from unittest.mock import AsyncMock

import pytest
from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.registry import METHODS
from contact_hub_sdk.wire import to_wire
from telethon import functions, types as tl
from telethon.extensions import BinaryReader

from bot_reply_native import Native
from telegram_plugin import bot_replies as reads
from telegram_plugin.plugin import TelegramPlugin
from test_wire import core, start

GROUP, POST = "-1000000000008", "-1000000000009"


def fixture(*, forum=False):
    native = Native(forum=forum)
    client = AsyncMock(side_effect=native.__call__)
    client.get_input_entity.side_effect = native.entity
    client.get_me.side_effect = native.get_me
    owner = SimpleNamespace(id="a", running=True, state="connected", data={"client":client})
    plugin = TelegramPlugin(); plugin.capabilities = {**plugin.capabilities}; plugin.accounts["a"] = owner
    return plugin, owner, client, native


def commands(**values): return dto.BotsCommandsParams(account_id="a", bot_id="17", **values)
def replies(**values): return replace(dto.RepliesListParams(account_id="a",chat_id=GROUP,message_id="50",limit=2),**values)


@pytest.mark.parametrize("chat", [None, "17", "-7", GROUP, POST])
def test_personal_commands_are_literal_exact_context_full_info_not_bot_management(chat):
    async def run():
        plugin, owner, _, native = fixture()
        result = to_wire(await plugin.bot_commands(owner, commands(chat_id=chat)))
        assert result == {"commands":[{"command":"start","description":"Literal <description> 😀"},{"command":"help","description":""}]}
        assert native.calls[0].CONSTRUCTOR_ID == 0xb60f5918
        assert not any(isinstance(req, functions.bots.GetBotCommandsRequest) for req in native.calls)
        expected = 1 if chat in (None,"17") else 2
        assert len(native.calls) == expected and owner.data["bot_reply_pool"]["active"] == 0
        if chat == "-7": assert native.calls[1].CONSTRUCTOR_ID == 0xaeb00b34
        if chat in (GROUP,POST): assert native.calls[1].CONSTRUCTOR_ID == 0x08736a09
        assert "access_hash" not in str(result)
    asyncio.run(asyncio.wait_for(run(),5))


@pytest.mark.parametrize("change", ["absent", "empty", "nonbot", "min", "duplicate-bot", "missing-group-bot", "foreign-info", "duplicate-command", "slash", "large", "private"])
def test_commands_unknown_context_or_malformed_page_never_becomes_default_dm_or_empty(change):
    async def run():
        plugin, owner, _, native = fixture()
        p = commands(chat_id=GROUP if change in ("missing-group-bot","duplicate-bot") else "18" if change=="private" else None)
        if change == "absent": native.commands_absent = True
        if change == "empty": native.command_rows = []
        if change == "missing-group-bot": native.bot_present = False
        async def alter(req,result):
            if isinstance(req,functions.users.GetFullUserRequest):
                if change == "nonbot": result.users[0].bot = False
                elif change == "min": result.users[0].min = True
                elif change == "foreign-info": result.full_user.bot_info.user_id = 18
                elif change == "duplicate-command": result.full_user.bot_info.commands *= 2
                elif change == "slash": result.full_user.bot_info.commands[0].command = "/start"
                elif change == "large": result.full_user.bot_info.commands[0].description = "x"*4097
            if change == "duplicate-bot" and isinstance(req,functions.channels.GetFullChannelRequest): result.full_chat.bot_info *= 2
            return result
        native.hook=alter
        if change == "empty": assert (await plugin.bot_commands(owner,p)).commands == []
        else:
            with pytest.raises(rpc.PluginError): await plugin.bot_commands(owner,p)
    asyncio.run(asyncio.wait_for(run(),5))


def test_exported_forum_service_wrapper_has_real_action_after_native_binary_roundtrip():
    # Telethon patches MessageService with custom.Message.__init__: positional
    # argument four is text, NOT the generated service constructor's action.
    original = Native(forum=True).root()
    assert original.message is None and isinstance(original.action, tl.MessageActionTopicCreate)
    encoded = bytes(original)
    assert int.from_bytes(encoded[:4], "little") == 0x7A800E0A
    root = BinaryReader(encoded).tgread_object()
    assert isinstance(root, tl.MessageService) and root.id == 50 and root.peer_id.channel_id == 8
    assert isinstance(root.action, tl.MessageActionTopicCreate)
    assert root.action.title == "Literal topic" and root.action.icon_color == 0x6FB9F0
    mapped = to_wire(reads.message(root))
    assert mapped["id"] == "50" and mapped["chat_id"] == GROUP and mapped["topic_id"] == "50"
    assert mapped["action"]["kind"] == "topic_created" and mapped["action"]["title"] == "Literal topic"


@pytest.mark.parametrize("forum", [False,True])
def test_exact_supergroup_and_forum_roots_page_by_native_exclusive_id_with_fixed_expiry(forum):
    async def run():
        plugin, owner, _, native = fixture(forum=forum)
        first = await plugin.list_replies(owner,replies())
        assert first.thread_chat_id == GROUP and [row.id for row in first.messages] == ["90","70"] and first.next_cursor
        assert first.thread_root_message_id is None
        assert all(row.topic_id == ("50" if forum else None) for row in first.messages)
        expiry = owner.data["bot_reply_work"]["contexts"][first.next_cursor]["expires"]
        second = await plugin.list_replies(owner,replies(cursor=first.next_cursor))
        assert [row.id for row in second.messages] == ["60","50"] and second.next_cursor
        assert owner.data["bot_reply_work"]["contexts"][second.next_cursor]["expires"] == expiry
        end = await plugin.list_replies(owner,replies(cursor=second.next_cursor))
        assert end.messages == [] and end.next_cursor is None
        requests = [req for req in native.calls if isinstance(req,functions.messages.GetRepliesRequest)]
        assert [(req.msg_id,req.offset_id,req.limit) for req in requests] == [(50,0,2),(50,70,2),(50,50,2)]
        assert all(req.CONSTRUCTOR_ID == 0x22ddd30c and req.hash==req.max_id==req.min_id==req.add_offset==0 for req in requests)
        assert not any("Read" in type(req).__name__ or "Send" in type(req).__name__ for req in native.calls)
    asyncio.run(asyncio.wait_for(run(),5))


def test_broadcast_namespace_is_correlated_to_actual_last_discussion_root_before_replies():
    async def run():
        plugin, owner, _, native = fixture()
        value = await plugin.list_replies(owner,replies(chat_id=POST,message_id="30"))
        assert value.thread_chat_id == GROUP and value.thread_root_message_id == "50"
        assert all(row.chat_id==GROUP and row.topic_id is None for row in value.messages)
        get = next(req for req in native.calls if isinstance(req,functions.messages.GetDiscussionMessageRequest))
        actual = next(req for req in native.calls if isinstance(req,functions.messages.GetRepliesRequest))
        assert get.CONSTRUCTOR_ID==0x446972fd and get.peer.channel_id==9 and get.msg_id==30
        assert actual.peer.channel_id==8 and actual.msg_id==50  # Never source post30 in group8.
    asyncio.run(asyncio.wait_for(run(),5))


@pytest.mark.parametrize("change", ["child", "wrong-forward", "wrong-sender", "wrong-group", "reverse-discussion", "deleted", "moved-root", "monoforum", "forum-general"])
def test_ambiguous_child_foreign_or_changed_roots_refuse_without_guessing_or_receipts(change):
    async def run():
        plugin, owner, _, native = fixture(forum=change=="forum-general")
        p=replies(chat_id=POST,message_id="30") if change not in ("child","monoforum","forum-general") else replies(message_id="70" if change=="child" else "50")
        async def alter(req,result):
            if isinstance(req,functions.messages.GetDiscussionMessageRequest):
                if change=="wrong-forward": result.messages[-1].fwd_from.channel_post=31
                elif change=="wrong-sender": result.messages[-1].from_id=tl.PeerUser(17)
                elif change=="wrong-group": result.messages[0].peer_id=tl.PeerChannel(7)
                elif change=="reverse-discussion": result.messages.reverse()
            if isinstance(req,functions.channels.GetMessagesRequest):
                if change=="deleted": result.messages=[tl.MessageEmpty(req.id[0].id)]
                elif change=="moved-root" and req.channel.channel_id==8: result.messages[0].date+=timedelta(seconds=1)
                elif change=="forum-general": result.messages=[Native().root()]
            if change=="monoforum" and isinstance(req,functions.channels.GetFullChannelRequest): result.chats[0].monoforum=True
            return result
        native.hook=alter
        with pytest.raises(rpc.PluginError): await plugin.list_replies(owner,p)
        assert not any(isinstance(req,functions.messages.GetRepliesRequest) for req in native.calls)
    asyncio.run(asyncio.wait_for(run(),5))


@pytest.mark.parametrize("change", ["foreign", "header", "unordered", "repeat", "empty-model", "oversize", "count", "not-modified", "forum-default", "wrong-topic"])
def test_malformed_reply_pages_fail_whole_without_filtering_or_invented_topic(change):
    async def run():
        plugin, owner, _, native = fixture(forum=change in ("forum-default","wrong-topic"))
        async def alter(req,result):
            if isinstance(req,functions.messages.GetRepliesRequest):
                if change=="foreign": result.messages[0].peer_id=tl.PeerChannel(9)
                elif change=="header": result.messages[0].reply_to.reply_to_top_id=51
                elif change=="unordered": result.messages.reverse()
                elif change=="repeat": result.messages[1]=copy.deepcopy(result.messages[0])
                elif change=="empty-model": result.messages[0]=tl.MessageEmpty(90)
                elif change=="oversize": result.messages*=2
                elif change=="count": result.count=True
                elif change=="not-modified": return tl.messages.MessagesNotModified(4)
                elif change=="forum-default": result.messages[0].reply_to.reply_to_top_id=None;result.messages[0].reply_to.reply_to_msg_id=None
                elif change=="wrong-topic": result.messages[0].reply_to.forum_topic=False
            return result
        native.hook=alter
        with pytest.raises(rpc.PluginError): await plugin.list_replies(owner,replies())
        assert len(owner.data["bot_reply_work"]["contexts"])==0
    asyncio.run(asyncio.wait_for(run(),5))


@pytest.mark.parametrize("kind", ["ordinary", "forum", "broadcast"])
def test_returned_root_same_id_date_and_peer_cannot_become_a_child(kind):
    async def run():
        plugin, owner, _, native = fixture(forum=kind=="forum")
        async def alter(req,result):
            if isinstance(req,functions.messages.GetRepliesRequest):
                actual = next(raw for raw in result.messages if raw.id==50)
                actual.reply_to = tl.MessageReplyHeader(reply_to_msg_id=49, reply_to_top_id=49, forum_topic=kind=="forum")
            return result
        native.hook=alter
        p=replies(chat_id=POST,message_id="30",limit=100) if kind=="broadcast" else replies(limit=100)
        with pytest.raises(rpc.PluginError): await plugin.list_replies(owner,p)
        assert not owner.data["bot_reply_work"]["contexts"]
    asyncio.run(asyncio.wait_for(run(),5))


def test_cursor_scope_mac_original_self_root_expiry_and_capacity_are_not_reinterpreted(monkeypatch):
    async def run():
        clock=[100.0];monkeypatch.setattr(reads,"monotonic",lambda:clock[0])
        plugin, owner, _, native=fixture()
        first=await plugin.list_replies(owner,replies());token=first.next_cursor
        work=owner.data["bot_reply_work"];entry=work["contexts"][token]
        for p in [replies(cursor=token[:-1]+("a" if token[-1]!="a" else "b")),replies(chat_id=POST,cursor=token),replies(message_id="51",cursor=token)]:
            before=len(native.calls)
            with pytest.raises(rpc.InvalidParams):await plugin.list_replies(owner,p)
            assert len(native.calls)==before
        clock[0]=399.0
        second=await plugin.list_replies(owner,replies(cursor=token))
        assert work["contexts"][second.next_cursor]["expires"]==400.0
        native.me=101
        with pytest.raises(rpc.Unavailable):await plugin.list_replies(owner,replies(cursor=token))
        native.me=100;clock[0]=400.0
        with pytest.raises(rpc.InvalidParams):await plugin.list_replies(owner,replies(cursor=token))
        assert not work["contexts"]
        clock[0]=500.0;native.hook=None
        # Capacity is actual live metadata; never evict a current proof or
        # return terminal merely because continuation cannot be represented.
        monkeypatch.setattr(reads,"MAX_CONTEXTS",1)
        fresh=await plugin.list_replies(owner,replies());assert fresh.next_cursor
        with pytest.raises(rpc.Unavailable):await plugin.list_replies(owner,replies(limit=1))
        assert list(work["contexts"])==[fresh.next_cursor]
    asyncio.run(asyncio.wait_for(run(),5))


@pytest.mark.parametrize("point", ["lookup", "initial-self", "command", "root", "page", "final-self", "account", "client", "caps", "run", "running", "me"])
def test_original_control_after_each_actual_read_await_never_delivers_old_page(point):
    async def run():
        plugin, owner, client, native=fixture();me_calls=0
        async def get_me(**kw):
            nonlocal me_calls
            me_calls+=1
            if point=="initial-self" and me_calls==1:reads.invalidate(owner)
            if point=="final-self" and me_calls==2:reads.invalidate(owner)
            return await native.get_me(**kw)
        client.get_me.side_effect=get_me
        if point=="lookup":
            async def lookup(peer):reads.invalidate(owner);return await native.entity(peer)
            client.get_input_entity.side_effect=lookup
        async def alter(req,result):
            if (point=="command" and isinstance(req,functions.users.GetFullUserRequest)
                    or point=="root" and isinstance(req,functions.channels.GetMessagesRequest)
                    or point=="page" and isinstance(req,functions.messages.GetRepliesRequest)):reads.invalidate(owner)
            if isinstance(req,functions.messages.GetRepliesRequest):
                if point=="account":plugin.accounts["a"]=SimpleNamespace(id="a")
                elif point=="client":owner.data["client"]=AsyncMock()
                elif point=="caps":plugin.capabilities={**plugin.capabilities}
                elif point=="run":reads.invalidate(owner);owner.data["bot_reply_ready"]=True
                elif point=="running":owner.running=False
                elif point=="me":native.me=101
            return result
        native.hook=alter
        with pytest.raises(rpc.PluginError) as caught:
            if point=="command":await plugin.bot_commands(owner,commands())
            else:await plugin.list_replies(owner,replies())
        assert not caught.value.data.get("outcome") and owner.data["bot_reply_pool"]["active"]==0
    asyncio.run(asyncio.wait_for(run(),5))


def test_actual_shared_four_reads_survive_lost_callers_native_cancel_and_lost_drain_waiter():
    async def run():
        plugin, owner, _, native=fixture();entered=asyncio.Queue();release=asyncio.Event();cancelled=asyncio.Queue()
        async def hold(req,result):
            if isinstance(req,(functions.users.GetFullUserRequest,functions.messages.GetRepliesRequest)):
                await entered.put(None)
                try:await release.wait()
                except asyncio.CancelledError:await cancelled.put(None);await release.wait()
            return result
        native.hook=hold
        callers=[asyncio.create_task(plugin.bot_commands(owner,commands())) for _ in range(2)]
        callers += [asyncio.create_task(plugin.list_replies(owner,replies())) for _ in range(2)]
        for _ in range(4):await entered.get()
        for caller in callers:
            caller.cancel()
            with pytest.raises(rpc.Cancelled):await caller
        pool=owner.data["bot_reply_pool"];assert pool["active"]==4
        with pytest.raises(rpc.Unavailable):await plugin.list_replies(owner,replies())
        for actual in tuple(pool["tasks"]):actual.cancel()
        for _ in range(4):await cancelled.get()
        reads.invalidate(owner)
        waiting=asyncio.create_task(reads.drain(owner));await asyncio.sleep(0);waiting.cancel()
        with pytest.raises(asyncio.CancelledError):await waiting
        assert pool["active"]==4
        release.set();await reads.drain(owner);assert pool["active"]==0
        assert not any("ReadHistory" in type(req).__name__ or "ReadDiscussion" in type(req).__name__ for req in native.calls)
    asyncio.run(asyncio.wait_for(run(),5))


@pytest.mark.parametrize("method", ["bots.commands","replies.list"])
def test_frozen_deadline_has_no_mutation_unknown_or_hidden_retry(monkeypatch,method):
    async def run():
        plugin, owner, client, _=fixture()
        client.side_effect=AsyncMock(side_effect=lambda req:None)
        async def held(*args,**kw):await asyncio.Future()
        client.get_me.side_effect=held
        monkeypatch.setitem(METHODS,method,replace(METHODS[method],timeout_seconds=0.02))
        p=commands() if method=="bots.commands" else replies()
        with pytest.raises(rpc.RpcTimeout) as caught:await reads.invoke(plugin,owner,client,p,method)
        assert not caught.value.data.get("outcome") and owner.data["bot_reply_pool"]["active"]==0
        assert client.call_count==0
    asyncio.run(asyncio.wait_for(run(),5))


def test_short_inexact_count_equal_slice_continues_but_actual_complete_or_empty_finishes():
    async def run():
        plugin, owner, _, native=fixture()
        async def alter(req,result):
            if isinstance(req,functions.messages.GetRepliesRequest):result.count=len(result.messages);result.inexact=True
            return result
        native.hook=alter
        first=await plugin.list_replies(owner,replies(limit=200));assert len(first.messages)==4 and first.next_cursor
        end=await plugin.list_replies(owner,replies(limit=200,cursor=first.next_cursor));assert end.messages==[] and end.next_cursor is None
        native.hook=None;native.complete=True
        complete=await plugin.list_replies(owner,replies(limit=200));assert len(complete.messages)==4 and complete.next_cursor is None
    asyncio.run(asyncio.wait_for(run(),5))


def test_continuation_cannot_adopt_a_recreated_native_root_even_with_same_ids():
    async def run():
        plugin, owner, _, native=fixture()
        first=await plugin.list_replies(owner,replies())
        count=sum(isinstance(req,functions.messages.GetRepliesRequest) for req in native.calls)
        async def alter(req,result):
            if isinstance(req,functions.channels.GetMessagesRequest):result.messages[0].date+=timedelta(seconds=1)
            return result
        native.hook=alter
        with pytest.raises(rpc.Unavailable):await plugin.list_replies(owner,replies(cursor=first.next_cursor))
        assert sum(isinstance(req,functions.messages.GetRepliesRequest) for req in native.calls)==count
    asyncio.run(asyncio.wait_for(run(),5))


def test_real_sdk_schema_wire_personal_command_contexts_and_reply_namespaces(core):
    caps=core.initialize()["capabilities"];assert caps["bots.commands"] is caps["replies.list"] is True
    start(core,mode=70)
    for chat in [None,"17","-7",GROUP,POST]:
        params={"account_id":"a","bot_id":"17"}
        if chat is not None:params["chat_id"]=chat
        assert core.call("bots.commands",params)["commands"][0]=={"command":"start","description":"Literal <description> 😀"}
    params={"account_id":"a","chat_id":GROUP,"message_id":"50","limit":2}
    first=core.call("replies.list",params);assert first["thread_chat_id"]==GROUP and [row["id"] for row in first["messages"]]==["90","70"]
    second=core.call("replies.list",{**params,"cursor":first["next_cursor"]});assert [row["id"] for row in second["messages"]]==["60","50"]
    end=core.call("replies.list",{**params,"cursor":second["next_cursor"]});assert end["messages"]==[] and end.get("next_cursor") is None
    comments=core.call("replies.list",{**params,"chat_id":POST,"message_id":"30"});assert comments["thread_chat_id"]==GROUP
    assert comments["thread_root_message_id"] == "50" and "thread_root_message_id" not in first
    assert all(row["chat_id"]==GROUP and row.get("topic_id") is None for row in comments["messages"])
    assert core.error("replies.list",{**params,"message_id":"70"})["data"]["code"]=="INVALID_PARAMS"
    assert core.error("replies.list",{**params,"chat_id":POST,"cursor":first["next_cursor"]})["data"]["code"]=="INVALID_PARAMS"
    assert core.shutdown()==0


def test_real_sdk_schema_wire_forum_root_preserves_actual_topic(core):
    start(core,mode=71)
    result=core.call("replies.list",{"account_id":"a","chat_id":GROUP,"message_id":"50","limit":100})
    assert [row["id"] for row in result["messages"]]==["90","70","60","50"] and result["next_cursor"]
    assert all(row["topic_id"]=="50" for row in result["messages"])
    assert core.shutdown()==0


@pytest.mark.parametrize("mode,method,params", [
    (72,"bots.commands",{"bot_id":"17"}),
    (73,"bots.commands",{"bot_id":"17","chat_id":GROUP}),
    (74,"replies.list",{"chat_id":POST,"message_id":"30","limit":2}),
    (75,"replies.list",{"chat_id":GROUP,"message_id":"50","limit":2}),
    (77,"bots.commands",{"bot_id":"17"}),
    (79,"replies.list",{"chat_id":GROUP,"message_id":"50","limit":100}),
])
def test_real_sdk_schema_wire_refuses_unknown_commands_wrong_correlations_and_actual_changed_root(core,mode,method,params):
    start(core,mode=mode)
    result=core.error(method,{"account_id":"a",**params})
    assert result["data"]["code"] in ("INTERNAL","NOT_FOUND","INVALID_PARAMS") and not result["data"].get("outcome")
    assert "access_hash" not in str(result) and "Literal" not in str(result)
    assert core.shutdown()==0


@pytest.mark.parametrize("core",["without-bot-replies"],indirect=True)
def test_both_actual_sdk_methods_are_gated_by_their_frozen_read_capabilities(core):
    start(core,mode=70)
    for method,params in [("bots.commands",{"bot_id":"17"}),("replies.list",{"chat_id":GROUP,"message_id":"50","limit":2})]:
        assert core.error(method,{"account_id":"a",**params})["data"]["code"]=="NOT_SUPPORTED"
    assert core.shutdown()==0



def test_native_ignoring_actual_deadline_cancel_keeps_slot_until_release_then_refuses_late_success(monkeypatch):
    async def run():
        plugin, owner, _, native=fixture();cancelled=asyncio.Event();release=asyncio.Event()
        async def hold(req,result):
            if isinstance(req,functions.users.GetFullUserRequest):
                try:await asyncio.Future()
                except asyncio.CancelledError:cancelled.set();await release.wait()
            return result
        native.hook=hold
        monkeypatch.setitem(METHODS,"bots.commands",replace(METHODS["bots.commands"],timeout_seconds=0.02))
        caller=asyncio.create_task(plugin.bot_commands(owner,commands()))
        await cancelled.wait()
        assert owner.data["bot_reply_pool"]["active"]==1 and not caller.done()
        release.set()
        with pytest.raises(rpc.RpcTimeout):await caller
        assert owner.data["bot_reply_pool"]["active"]==0 and len(native.calls)==1
    asyncio.run(asyncio.wait_for(run(),5))


@pytest.mark.parametrize("change", ["commands-count", "commands-bytes", "auxiliary", "reply-bytes"])
def test_actual_native_projection_budgets_fail_before_cursor_or_partial_result(change):
    async def run():
        plugin, owner, _, native=fixture()
        if change=="commands-count":native.command_rows=[tl.BotCommand(f"cmd{n}","literal") for n in range(129)]
        if change=="commands-bytes":native.command_rows=[tl.BotCommand(f"cmd{n}","x"*4096) for n in range(128)]
        async def alter(req,result):
            if change=="auxiliary" and isinstance(req,functions.users.GetFullUserRequest):result.users*=1025
            if change=="reply-bytes" and isinstance(req,functions.messages.GetRepliesRequest):result.messages[0].message="x"*(2*1024**2)
            return result
        native.hook=alter
        with pytest.raises(rpc.PluginError):
            if change=="reply-bytes":await plugin.list_replies(owner,replies())
            else:await plugin.bot_commands(owner,commands())
        assert not owner.data["bot_reply_work"]["contexts"] and owner.data["bot_reply_pool"]["active"]==0
    asyncio.run(asyncio.wait_for(run(),5))


@pytest.mark.parametrize("kind", ["ordinary", "forum"])
def test_returned_root_cannot_change_native_message_or_topic_create_action_kind(kind):
    async def run():
        plugin, owner, _, native=fixture(forum=kind=="forum")
        async def alter(req,result):
            if isinstance(req,functions.messages.GetRepliesRequest):
                index=next(n for n,raw in enumerate(result.messages) if raw.id==50)
                root=result.messages[index]
                if kind=="ordinary":result.messages[index]=tl.MessageService(id=50,peer_id=root.peer_id,date=root.date,action=tl.MessageActionEmpty())
                else:
                    root.action=tl.MessageActionTopicEdit(closed=True)
                    root.reply_to=tl.MessageReplyHeader(reply_to_msg_id=50,reply_to_top_id=50,forum_topic=True)
            return result
        native.hook=alter
        with pytest.raises(rpc.PluginError):await plugin.list_replies(owner,replies(limit=100))
        assert not owner.data["bot_reply_work"]["contexts"]
    asyncio.run(asyncio.wait_for(run(),5))
