"""Actual locked TL constructors and synthetic transport; no platform sessions."""
import asyncio
import copy
from dataclasses import replace
from datetime import UTC, datetime, timedelta
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import AsyncMock

import pytest
from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.registry import METHODS
from telethon import errors as tg, functions, types as tl
from telethon.extensions import BinaryReader

from stub import NOW
from telegram_plugin import sync, user_lists as lists
from telegram_plugin.plugin import TelegramPlugin
from contact_hub_sdk.wire import to_wire


def common(**values):
    return replace(dto.ContactsCommonChatsParams(account_id="a",user_id="17",limit=None),**values)


def page(**values):
    return replace(dto.BlockedListParams(account_id="a",limit=2,cursor=None),**values)


def setter(**values):
    return replace(dto.BlockedSetParams(account_id="a",user_id="17",blocked=True),**values)


def envelope(uid, blocked=False):
    return tl.users.UserFull(tl.UserFull(uid,tl.PeerSettings(),tl.PeerNotifySettings(),0,blocked=blocked),[],
        [tl.User(uid,access_hash=2468,first_name="Literal <user> 😀",bot=True)])


def fixture(**changes):
    state={"calls":[],"flags":{},"blocked":[17,18,19],"hook":None,"write_error":None,"write_result":True,
        "common":tl.messages.ChatsSlice(300,[tl.Chat(7,"Literal <group>",tl.ChatPhotoEmpty(),3,NOW,1),
            tl.Channel(8,"Forum 😀",tl.ChatPhotoEmpty(),NOW,megagroup=True,forum=True)]),"complete":False}
    state.update(changes)
    async def respond(request):
        req=BinaryReader(bytes(request)).tgread_object();state["calls"].append(req)
        if isinstance(req,functions.messages.GetCommonChatsRequest):
            result=copy.deepcopy(state["common"]);result.chats=result.chats[:req.limit]
        elif isinstance(req,functions.stories.GetPeerStoriesRequest):
            result=BinaryReader(bytes(state["stories"])).tgread_object()
        elif isinstance(req,functions.contacts.GetBlockedRequest):
            ids=state["blocked"][req.offset:req.offset+req.limit]
            peers=[tl.PeerBlocked(tl.PeerUser(uid),NOW) for uid in ids]
            users=[tl.User(uid,first_name=f"User {uid}",access_hash=2468,bot=True) for uid in ids]
            result=tl.contacts.Blocked(peers,[],users) if state["complete"] else tl.contacts.BlockedSlice(len(state["blocked"]),peers,[],users)
        elif isinstance(req,functions.users.GetFullUserRequest):
            result=envelope(req.id.user_id,state["flags"].get(req.id.user_id,False))
        elif isinstance(req,(functions.contacts.BlockRequest,functions.contacts.UnblockRequest)):
            if state["write_error"] is not None:raise state["write_error"]
            blocked=isinstance(req,functions.contacts.BlockRequest);state["flags"][req.id.user_id]=blocked
            state["blocked"]=[uid for uid in state["blocked"] if uid!=req.id.user_id]
            if blocked:state["blocked"].insert(0,req.id.user_id)
            result=state["write_result"]
        else:raise AssertionError(type(req))
        if state["hook"] is not None:result=state["hook"](req,result)
        return result
    client=AsyncMock(side_effect=respond)
    client.get_input_entity.side_effect=lambda peer:tl.InputPeerUser(peer.user_id,2468)
    client.get_me.return_value=tl.User(100,is_self=True,access_hash=1357)
    account=SimpleNamespace(id="a",running=True,state="connected",data={"client":client})
    plugin=TelegramPlugin();plugin.capabilities={**plugin.capabilities}
    return plugin,account,client,state


def writes(state):
    return [req for req in state["calls"] if isinstance(req,(functions.contacts.BlockRequest,functions.contacts.UnblockRequest))]


def test_stories_list_uses_original_peer_and_skips_expired_and_unavailable_stories():
    async def run():
        now=datetime.now(UTC)
        media=tl.MessageMediaPhoto(photo=tl.Photo(19,23,b"private-file-ref",now,[],2))
        active=tl.StoryItem(1,now-timedelta(hours=1),now+timedelta(hours=1),media,caption="Literal <caption>")
        expired=tl.StoryItem(2,now-timedelta(hours=2),now-timedelta(hours=1),media)
        observed=tl.stories.PeerStories(tl.PeerStories(tl.PeerUser(17),[active,expired,tl.StoryItemDeleted(3)]),[],[])
        plugin,account,_,state=fixture(stories=observed)
        params=dto.StoriesListParams(account_id="a",user_id="17")
        result=to_wire(await plugin.stories_list(account,params))
        assert [(item["id"],item["user_id"],item["caption"],item["media"]["kind"]) for item in result["stories"]]==[
            ("1","17","Literal <caption>","photo")]
        assert "private-file-ref" not in repr(result)
        (request,)=state["calls"]
        assert type(request) is functions.stories.GetPeerStoriesRequest
        assert (request.peer.user_id,request.peer.access_hash)==(17,2468)

        observed.stories.peer=tl.PeerUser(18)
        with pytest.raises(rpc.Internal):
            await plugin.stories_list(account,params)
        assert len(state["calls"])==2 and all(type(call) is type(request) for call in state["calls"])
    asyncio.run(asyncio.wait_for(run(),5))


def test_story_preview_only_downloads_explicit_current_unrestricted_story(tmp_path):
    async def run():
        now=datetime.now(UTC)
        media=tl.MessageMediaPhoto(photo=tl.Photo(19,23,b"synthetic-ref",now,[],2))
        item=tl.StoryItem(1,now-timedelta(hours=1),now+timedelta(hours=1),media)
        observed=tl.stories.PeerStories(tl.PeerStories(tl.PeerUser(17),[item]),[],[])
        plugin,account,client,state=fixture(stories=observed)
        account.cache_dir=tmp_path
        async def download(target, file):
            assert target.photo.id==19
            file.write(b"synthetic image payload")
        client.download_media.side_effect=download
        params=dto.StoriesListParams(account_id="a",user_id="17")
        assert (await plugin.stories_list(account,params)).stories[0].media.path is None
        client.download_media.assert_not_awaited()
        assert not (await plugin.stories_list(account,replace(params,story_id="9"))).stories
        client.download_media.assert_not_awaited()
        response=await plugin.stories_list(account,replace(params,story_id="1"))
        path=Path(response.stories[0].media.path)
        assert path.is_relative_to(tmp_path)
        assert path.read_bytes()==b"synthetic image payload"
        item.noforwards=True
        with pytest.raises(rpc.NotSupported):
            await plugin.stories_list(account,replace(params,story_id="1"))
        assert client.download_media.await_count==1
        assert len(state["calls"])==4 and all(type(call) is functions.stories.GetPeerStoriesRequest for call in state["calls"])
    asyncio.run(asyncio.wait_for(run(),5))


def test_common_chats_are_one_literal_bounded_native_prefix_without_fake_dialog_state():
    async def run():
        plugin,account,client,state=fixture()
        result=to_wire(await plugin.common_chats(account,common(user_id="9007199254740993")))
        assert result=={"conversations":[{"id":"-7","kind":"group","title":"Literal <group>"},
            {"id":"-1000000000008","kind":"group","title":"Forum 😀","is_forum":True,
             "is_verified":False,"is_scam":False,"is_restricted":False}]}
        assert len(state["calls"])==1;req=state["calls"][0]
        assert req.CONSTRUCTOR_ID==0xe40ca104 and req.user_id==tl.InputUser(9007199254740993,2468)
        assert (req.max_id,req.limit)==(0,50) and account.data["user_lists_pool"]["active"]==0
        assert not any(name in str(result) for name in ("access_hash","unread_count","archived","pinned","draft","complete"))
        assert len((await plugin.common_chats(account,common(limit=1))).conversations)==1
    asyncio.run(asyncio.wait_for(run(),5))


@pytest.mark.parametrize("kind",["foreign","duplicate","count","oversize","minimal","forbidden"])
def test_malformed_or_unavailable_common_chat_prefix_is_not_filtered_into_success(kind):
    async def run():
        plugin,account,client,state=fixture()
        def alter(req,result):
            if kind=="foreign":result.chats=[tl.User(17)]
            elif kind=="duplicate":result.chats.append(copy.copy(result.chats[0]))
            elif kind=="count":result.count=0
            elif kind=="oversize":result.chats*=101
            elif kind=="minimal":result.chats[1].min=True
            else:result.chats=[tl.ChatForbidden(7,"Unavailable")]
            return result
        state["hook"]=alter
        with pytest.raises(rpc.PluginError):await plugin.common_chats(account,common())
        assert writes(state)==[]
    asyncio.run(asyncio.wait_for(run(),5))


def test_blocked_live_cursor_uses_actual_consumed_offset_anchor_and_no_false_short_slice_exhaustion():
    async def run():
        plugin,account,client,state=fixture()
        first=await plugin.blocked_users(account,page())
        assert [row.id for row in first.contacts]==["17","18"] and first.next_cursor
        second=await plugin.blocked_users(account,page(cursor=first.next_cursor))
        assert [row.id for row in second.contacts]==["19"] and second.next_cursor
        final=await plugin.blocked_users(account,page(cursor=second.next_cursor))
        assert final.contacts==[] and final.next_cursor is None
        assert [(req.offset,req.limit) for req in state["calls"]]==[(0,2),(1,3),(2,3)]
        assert all(req.CONSTRUCTOR_ID==0x9a868f80 and req.my_stories_from is False for req in state["calls"])
        assert "access_hash" not in str(to_wire(first)) and "avatar_path" not in str(to_wire(first))
    asyncio.run(asyncio.wait_for(run(),5))


@pytest.mark.parametrize("kind",["nonuser","missing-user","duplicate-peer","duplicate-user","empty-slice","bad-count","minimal-user","bad-date","missing-date"])
def test_blocklist_malformed_or_nonuser_records_refuse_the_whole_page(kind):
    async def run():
        plugin,account,client,state=fixture()
        def alter(req,result):
            if kind=="nonuser":result.blocked[0].peer_id=tl.PeerChannel(8)
            elif kind=="missing-user":result.users.pop(0)
            elif kind=="duplicate-peer":result.blocked[1]=copy.copy(result.blocked[0])
            elif kind=="duplicate-user":result.users.append(copy.copy(result.users[0]))
            elif kind=="empty-slice":result.blocked=[]
            elif kind=="bad-count":result.count=-1
            elif kind=="minimal-user":result.users[0].min=True
            elif kind=="bad-date":result.blocked[0].date="not a native date"
            else:result.blocked[0].date=None
            return result
        state["hook"]=alter
        with pytest.raises(rpc.NotSupported if kind=="nonuser" else rpc.Internal):await plugin.blocked_users(account,page())
    asyncio.run(asyncio.wait_for(run(),5))


def test_available_userempty_is_id_only_and_live_boundary_shift_requires_restart():
    async def run():
        plugin,account,client,state=fixture(complete=True)
        state["hook"]=lambda req,result:tl.contacts.Blocked(result.blocked,[],[tl.UserEmpty(user.id) for user in result.users])
        assert to_wire(await plugin.blocked_users(account,page()))=={"contacts":[{"id":"17"},{"id":"18"}]}
        state["complete"]=False;state["hook"]=None
        first=await plugin.blocked_users(account,page());state["blocked"].insert(0,99)
        with pytest.raises(rpc.Unavailable):await plugin.blocked_users(account,page(cursor=first.next_cursor))
    asyncio.run(asyncio.wait_for(run(),5))


def test_later_native_slice_count_cannot_contradict_offset_even_when_raw_vector_fits():
    async def run():
        plugin,account,client,state=fixture();first=await plugin.blocked_users(account,page())
        def alter(req,result):result.count=2;return result
        state["hook"]=alter
        with pytest.raises(rpc.Internal):await plugin.blocked_users(account,page(cursor=first.next_cursor))
        assert state["calls"][-1].offset==1 and writes(state)==[]
    asyncio.run(asyncio.wait_for(run(),5))


@pytest.mark.parametrize("blocked",[True,False])
def test_block_mutation_requires_true_native_bool_and_exact_main_flag_postread(blocked):
    async def run():
        plugin,account,client,state=fixture(flags={17:not blocked})
        assert await plugin.set_user_blocked(account,setter(blocked=blocked)) is None
        assert state["flags"][17] is blocked and len(writes(state))==1
        req=writes(state)[0];assert req.CONSTRUCTOR_ID==(0x2e2e8734 if blocked else 0xb550d328)
        assert req.id==tl.InputPeerUser(17,2468) and req.my_stories_from is False
        assert [type(req) for req in state["calls"]]==[functions.users.GetFullUserRequest,type(req),functions.users.GetFullUserRequest]
        assert account.data["user_lists"]["epoch"]==1
        await plugin.set_user_blocked(account,setter(blocked=blocked));assert len(writes(state))==1
    asyncio.run(asyncio.wait_for(run(),5))


@pytest.mark.parametrize("result",[False,None,1,{},[]])
def test_unconfirmed_mutation_is_unknown_never_retried_and_invalidates_old_page(result):
    async def run():
        plugin,account,client,state=fixture(write_result=result)
        first=await plugin.blocked_users(account,page())
        with pytest.raises(rpc.PluginError) as caught:await plugin.set_user_blocked(account,setter())
        assert caught.value.data["reason"]=="outcome_unknown" and caught.value.data["retry_safe"] is False
        assert len(writes(state))==1
        with pytest.raises(rpc.InvalidParams):await plugin.blocked_users(account,page(cursor=first.next_cursor))
    asyncio.run(asyncio.wait_for(run(),5))


def test_definite_native_refusal_differs_from_failed_confirmation_and_noop_needs_no_write():
    async def run():
        plugin,account,client,state=fixture(flags={17:True})
        await plugin.set_user_blocked(account,setter());assert writes(state)==[]
        state["flags"][17]=False;state["write_error"]=tg.ChatAdminRequiredError(None)
        with pytest.raises(rpc.Forbidden) as caught:await plugin.set_user_blocked(account,setter())
        assert caught.value.data.get("reason")!="outcome_unknown" and len(writes(state))==1
        state["write_error"]=None
        def mismatch(req,result):
            if isinstance(req,functions.users.GetFullUserRequest):result.full_user.blocked=False
            return result
        state["hook"]=mismatch
        with pytest.raises(rpc.PluginError) as caught:await plugin.set_user_blocked(account,setter())
        assert caught.value.data["reason"]=="outcome_unknown" and len(writes(state))==2
    asyncio.run(asyncio.wait_for(run(),5))


@pytest.mark.parametrize("value",["0","017","+17","-17","-1000000000008",str(2**63),True])
def test_noncanonical_nonuser_input_is_refused_before_any_lookup(value):
    async def run():
        for method,p in [("contacts.common_chats",common(user_id=value)),("blocked.set",setter(user_id=value))]:
            plugin,account,client,state=fixture()
            with pytest.raises(rpc.InvalidParams):await lists.invoke(plugin,account,client,p,method)
            assert state["calls"]==[] and client.get_input_entity.await_count==0
    asyncio.run(asyncio.wait_for(run(),5))


def test_self_blocking_and_unavailable_full_user_never_reach_mutation():
    async def run():
        plugin,account,client,state=fixture()
        with pytest.raises(rpc.InvalidParams):await plugin.set_user_blocked(account,setter(user_id="100"))
        assert state["calls"]==[]
        for kind in ("foreign-full","foreign-user","duplicate-user","minimal","empty","bad-flag"):
            def alter(req,result):
                if kind=="foreign-full":result.full_user.id=18
                elif kind=="foreign-user":result.users[0].id=18
                elif kind=="duplicate-user":result.users.append(copy.copy(result.users[0]))
                elif kind=="minimal":result.users[0].min=True
                elif kind=="empty":result.users=[tl.UserEmpty(17)]
                else:result.full_user.blocked=1
                return result
            plugin,account,client,state=fixture(hook=alter)
            with pytest.raises(rpc.PluginError):await plugin.set_user_blocked(account,setter())
            assert writes(state)==[]
    asyncio.run(asyncio.wait_for(run(),5))


def test_cursor_rejects_tampering_foreign_account_run_update_and_native_offset_overflow():
    async def run():
        plugin,account,client,state=fixture();first=await plugin.blocked_users(account,page());token=first.next_cursor
        with pytest.raises(rpc.InvalidParams):await plugin.blocked_users(account,page(cursor=token[:-1]+("A" if token[-1]!="A" else "B")))
        account.id="b"
        with pytest.raises(rpc.InvalidParams):await plugin.blocked_users(account,page(account_id="b",cursor=token))
        account.id="a"
        work=account.data["user_lists"];guard=lists.Work(plugin,account,client,work,{"cancelled":False,"dispatched":False},"blocked.list")
        high=lists.cursor(guard,2**31-1,(17,int(NOW.timestamp())))
        def oversized(req,result):
            result.blocked=[tl.PeerBlocked(tl.PeerUser(uid),NOW) for uid in (17,18)];result.users=[tl.User(uid) for uid in (17,18)];result.count=2**31-1
            return result
        state["hook"]=oversized
        # No signed32 count can corroborate a row beyond the maximal offset.
        with pytest.raises(rpc.Internal):await plugin.blocked_users(account,page(cursor=high))
        state["hook"]=None
        await sync.raw_update(account,tl.UpdatePeerBlocked(tl.PeerUser(17),blocked_my_stories_from=True),client)
        with pytest.raises(rpc.InvalidParams):await plugin.blocked_users(account,page(cursor=token))
        lists.invalidate(account);account.data["user_lists_ready"]=True
        with pytest.raises(rpc.InvalidParams):await plugin.blocked_users(account,page(cursor=token))
        assert writes(state)==[]
    asyncio.run(asyncio.wait_for(run(),5))


@pytest.mark.parametrize("point",["lookup","self","preflight","write","postread","caps","stopped-exception"])
def test_original_run_caps_and_public_running_are_checked_after_every_await_including_errors(point):
    async def run():
        plugin,account,client,state=fixture();original=client.side_effect;reads=0
        async def changed(req):
            nonlocal reads
            result=await original(req)
            if isinstance(req,functions.users.GetFullUserRequest):reads+=1
            if (point=="preflight" and reads==1 or point=="postread" and reads==2
                    or point=="write" and isinstance(req,functions.contacts.BlockRequest)):
                account.data.pop("user_lists",None)
            if point=="caps" and isinstance(req,functions.contacts.BlockRequest):plugin.capabilities={**plugin.capabilities}
            if point=="stopped-exception" and isinstance(req,functions.contacts.BlockRequest):
                account.running=False;raise OSError("synthetic-private-error")
            return result
        client.side_effect=changed
        if point=="lookup":
            async def lookup(peer):account.data.pop("user_lists",None);return tl.InputPeerUser(17,2468)
            client.get_input_entity.side_effect=lookup
        if point=="self":
            async def me(**kwargs):account.data.pop("user_lists",None);return tl.User(100,is_self=True,access_hash=1357)
            client.get_me.side_effect=me
        with pytest.raises(rpc.PluginError) as caught:await plugin.set_user_blocked(account,setter())
        assert (caught.value.data.get("reason")=="outcome_unknown")== (point in ("write","postread","caps","stopped-exception"))
        assert "synthetic-private" not in str(caught.value) and account.data["user_lists_pool"]["active"]==0
    asyncio.run(asyncio.wait_for(run(),5))


def test_four_actual_held_writes_and_per_user_slot_survive_caller_loss_and_same_client_reconnect():
    async def run():
        plugin,account,client,state=fixture();original=client.side_effect;reached=asyncio.Event();release=asyncio.Event();entered=0
        async def held(req):
            nonlocal entered
            if isinstance(req,functions.contacts.BlockRequest):
                entered+=1
                if entered==4:reached.set()
                await release.wait()
            return await original(req)
        client.side_effect=held
        callers=[asyncio.create_task(plugin.set_user_blocked(account,setter(user_id=str(uid)))) for uid in range(17,21)]
        await reached.wait()
        for task in callers:task.cancel()
        errors=await asyncio.gather(*callers,return_exceptions=True)
        assert all(isinstance(error,rpc.PluginError) and error.data["reason"]=="outcome_unknown" for error in errors)
        pool=account.data["user_lists_pool"];assert pool["active"]==4
        lists.invalidate(account);account.data["user_lists_ready"]=True
        with pytest.raises(rpc.Unavailable):await plugin.common_chats(account,common())
        release.set();await lists.drain(account)
        assert pool["active"]==0 and not pool["writes"] and len(writes(state))==4
        client.side_effect=original
        await plugin.set_user_blocked(account,setter());assert len(writes(state))==4
        # A distinct held operation must not permit another mutation for its
        # canonical user, even while other global slots remain free.
        state["flags"][17]=False;release.clear();reached.clear();entered=3;client.side_effect=held
        first=asyncio.create_task(plugin.set_user_blocked(account,setter()));await reached.wait()
        with pytest.raises(rpc.Unavailable):await plugin.set_user_blocked(account,setter(blocked=False))
        first.cancel()
        with pytest.raises(rpc.PluginError):await first
        assert pool["active"]==1 and 17 in pool["writes"]
        release.set();await lists.drain(account);assert pool["active"]==0
    asyncio.run(asyncio.wait_for(run(),5))


def test_read_caller_loss_and_inflight_blocklist_epoch_keep_actual_work_until_reply():
    async def run():
        plugin,account,client,state=fixture();original=client.side_effect;reached=asyncio.Event();release=asyncio.Event()
        async def held(req):
            if isinstance(req,functions.contacts.GetBlockedRequest):reached.set();await release.wait()
            return await original(req)
        client.side_effect=held
        caller=asyncio.create_task(plugin.blocked_users(account,page()));await reached.wait();caller.cancel()
        with pytest.raises(rpc.Cancelled):await caller
        assert account.data["user_lists_pool"]["active"]==1
        lists.changed(account);release.set();await lists.drain(account);assert account.data["user_lists_pool"]["active"]==0
        assert writes(state)==[]
    asyncio.run(asyncio.wait_for(run(),5))


def test_whole_deadline_distinguishes_read_from_possible_write_without_releasing_actual_work_early(monkeypatch):
    async def run():
        plugin,account,client,state=fixture();original=client.side_effect
        async def held(req):
            if isinstance(req,(functions.contacts.GetBlockedRequest,functions.contacts.BlockRequest)):await asyncio.Future()
            return await original(req)
        client.side_effect=held
        for method,p,unknown in [("blocked.list",page(),False),("blocked.set",setter(),True)]:
            monkeypatch.setitem(METHODS,method,replace(METHODS[method],timeout_seconds=0.02))
            with pytest.raises(rpc.RpcTimeout) as caught:await lists.invoke(plugin,account,client,p,method)
            assert (caught.value.data.get("reason")=="outcome_unknown") is unknown
            assert account.data["user_lists_pool"]["active"]==0 and not account.data["user_lists_pool"]["writes"]
        assert state["flags"].get(17) is None and writes(state)==[]
        assert sum(isinstance(call.args[0],functions.contacts.BlockRequest) for call in client.call_args_list)==1
    asyncio.run(asyncio.wait_for(run(),5))


def test_unknown_native_marker_overrides_a_superficially_definite_refusal():
    async def run():
        error=tg.ChatAdminRequiredError(None);error.data={"outcome":"unknown","retry_safe":False}
        plugin,account,client,state=fixture(write_error=error)
        with pytest.raises(rpc.PluginError) as caught:await plugin.set_user_blocked(account,setter())
        assert caught.value.data["reason"]=="outcome_unknown" and caught.value.data["retry_safe"] is False
        assert len(writes(state))==1
    asyncio.run(asyncio.wait_for(run(),5))
