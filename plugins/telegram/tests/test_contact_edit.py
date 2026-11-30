"""Bounded frozen contact calls over real TL constructors, synthetic transport only."""
import asyncio
import copy
from dataclasses import replace
from types import SimpleNamespace
from unittest.mock import AsyncMock

import pytest
from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.registry import METHODS
from contact_hub_sdk.wire import to_wire
from telethon import errors as tg, functions, types as tl
from telethon.extensions import BinaryReader

from stub import NOW
from telegram_plugin import contact_edit as edit
from telegram_plugin.plugin import TelegramPlugin


def username(**values):return replace(dto.LookupUsernameParams(account_id="a",username="@alias"),**values)
def phone(**values):return replace(dto.LookupPhoneParams(account_id="a",phone="+19995550000"),**values)
def setter(**values):return replace(dto.ContactsSetParams(account_id="a",user_id="17",add=True),**values)


def fixture(**values):
    state={"calls":[],"users":{17:tl.User(17,access_hash=2468,first_name="Observed",last_name="Name",username="primary",phone="19995550000")},
           "hook":None,"error":None,"write_error":None,"ack":None,"lookup":None}
    state.update(values)
    def user(uid):return copy.deepcopy(state["users"].get(uid,tl.User(uid,access_hash=2468,first_name="Observed",last_name="Name",phone="19995550000")))
    async def respond(request):
        req=BinaryReader(bytes(request)).tgread_object();state["calls"].append(req)
        if state["error"] is not None:raise state["error"]
        if isinstance(req,(functions.contacts.ResolveUsernameRequest,functions.contacts.ResolvePhoneRequest)):
            result=copy.deepcopy(state["lookup"]) if state["lookup"] is not None else tl.contacts.ResolvedPeer(tl.PeerUser(17),[],[user(17)])
        elif isinstance(req,functions.users.GetUsersRequest):result=[user(req.id[0].user_id)]
        elif isinstance(req,functions.contacts.AddContactRequest):
            if state["write_error"] is not None:raise state["write_error"]
            value=user(req.id.user_id);value.contact=True;value.first_name=req.first_name;value.last_name=req.last_name or None
            if req.phone:value.phone=req.phone.removeprefix("+")
            state["users"][req.id.user_id]=value;result=state["ack"] if state["ack"] is not None else tl.Updates([],[],[],NOW,1)
        elif isinstance(req,functions.contacts.DeleteContactsRequest):
            if state["write_error"] is not None:raise state["write_error"]
            value=user(req.id[0].user_id);value.contact=False;state["users"][req.id[0].user_id]=value
            result=state["ack"] if state["ack"] is not None else tl.Updates([],[],[],NOW,1)
        else:raise AssertionError(type(req))
        if state["hook"] is not None:result=state["hook"](req,result)
        return result
    client=AsyncMock(side_effect=respond);client.get_input_entity.side_effect=lambda peer:tl.InputPeerUser(peer.user_id,2468)
    client.get_me.return_value=tl.User(100,is_self=True,access_hash=1357)
    account=SimpleNamespace(id="a",running=True,state="connected",data={"client":client})
    plugin=TelegramPlugin();plugin.capabilities={**plugin.capabilities}
    return plugin,account,client,state


def writes(state):return [req for req in state["calls"] if isinstance(req,(functions.contacts.AddContactRequest,functions.contacts.DeleteContactsRequest))]


def test_lookup_username_resolves_active_alias_and_phone_does_not_fill_private_value_or_add_contact():
    async def run():
        plugin,account,client,state=fixture();state["users"][17].phone=None
        result=to_wire(await plugin.lookup_username(account,username()))
        assert result["contact"]["id"]=="17" and result["contact"]["username"]=="primary" and "conversation" not in result
        assert "phone" not in result["contact"] and "access_hash" not in str(result)
        result=to_wire(await plugin.lookup_phone(account,phone()))
        assert "phone" not in result["contact"] and writes(state)==[] and "avatar_path" not in str(result)
        first,second=state["calls"];assert first.CONSTRUCTOR_ID==0x725afbbc and first.username=="alias" and first.referer is None
        assert second.CONSTRUCTOR_ID==0x8af94344 and second.phone==phone().phone
        assert state["users"][17].contact is None and account.data["contact_edit_pool"]["active"]==0
    asyncio.run(asyncio.wait_for(run(),5))


def test_username_group_channel_and_full_width_user_have_only_observed_sparse_fields():
    async def run():
        for peer,users,chats,expected in [
            (tl.PeerChat(7),[],[tl.Chat(7,"Literal <group> 😀",tl.ChatPhotoEmpty(),3,NOW,1)],{"conversation":{"id":"-7","kind":"group","title":"Literal <group> 😀"}}),
            (tl.PeerChannel(8),[],[tl.Channel(8,"Public forum",tl.ChatPhotoEmpty(),NOW,megagroup=True,forum=True)],None),
            (tl.PeerUser(9007199254740993),[tl.User(9007199254740993,first_name="Full width",bot=True)],[],None),
        ]:
            plugin,account,client,state=fixture(lookup=tl.contacts.ResolvedPeer(peer,chats,users))
            result=to_wire(await plugin.lookup_username(account,username()))
            if expected is not None:assert result==expected
            elif isinstance(peer,tl.PeerChannel):assert result["conversation"]["kind"]=="group" and result["conversation"]["is_forum"] is True
            else:assert result["contact"]["id"]=="9007199254740993" and result["contact"]["is_bot"] is True
            assert all(field not in str(result) for field in ("unread_count","archived","pinned","draft","access_hash","avatar_path"))
    asyncio.run(asyncio.wait_for(run(),5))


@pytest.mark.parametrize("kind",["missing","duplicate","minimal","empty","foreign","channel-phone","forbidden","excessive"])
def test_lookup_unavailable_or_malformed_identity_never_becomes_fake_no_match(kind):
    async def run():
        result=tl.contacts.ResolvedPeer(tl.PeerUser(17),[],[tl.User(17)])
        if kind=="missing":result.users=[]
        elif kind=="duplicate":result.users*=2
        elif kind=="minimal":result.users[0].min=True
        elif kind=="empty":result.users=[tl.UserEmpty(17)]
        elif kind=="foreign":result.users[0].id=18
        elif kind=="excessive":result.users*=1025
        else:result=tl.contacts.ResolvedPeer(tl.PeerChannel(8),[tl.ChannelForbidden(8,0,"Unavailable")],[])
        plugin,account,client,state=fixture(lookup=result)
        with pytest.raises(rpc.PluginError):
            if kind=="channel-phone":await plugin.lookup_phone(account,phone())
            else:await plugin.lookup_username(account,username())
        assert writes(state)==[]
    asyncio.run(asyncio.wait_for(run(),5))


def test_only_exact_not_occupied_native_errors_are_privacy_safe_empty_results():
    async def run():
        for method,p,error,empty in [("lookup.username",username(),tg.UsernameNotOccupiedError(None),True),
            ("lookup.phone",phone(),tg.PhoneNotOccupiedError(None),True),
            ("lookup.username",username(),tg.UsernameInvalidError(None),False),
            ("lookup.username",username(),tg.PhoneNotOccupiedError(None),False)]:
            plugin,account,client,state=fixture(error=error)
            if empty:assert to_wire(await edit.invoke(plugin,account,client,p,method))=={}
            else:
                with pytest.raises(rpc.InvalidParams):await edit.invoke(plugin,account,client,p,method)
            assert writes(state)==[]
    asyncio.run(asyncio.wait_for(run(),5))


def test_phone_cooldown_is_native_attempt_based_and_survives_run_reset_without_queue(monkeypatch):
    async def run():
        clock=[100.0];monkeypatch.setattr(edit,"monotonic",lambda:clock[0]);plugin,account,client,state=fixture()
        await plugin.lookup_phone(account,phone())
        for instant,seconds in [(100.0,3),(101.1,2),(102.9,1)]:
            clock[0]=instant
            with pytest.raises(rpc.FloodWait) as caught:await plugin.lookup_phone(account,phone())
            assert caught.value.seconds==seconds and len(state["calls"])==1
        edit.invalidate(account);account.data["contact_edit_ready"]=True
        with pytest.raises(rpc.FloodWait):await plugin.lookup_phone(account,phone())
        clock[0]=103.0;await plugin.lookup_phone(account,phone());assert len(state["calls"])==2
        with pytest.raises(rpc.InvalidParams):await plugin.lookup_phone(account,phone(phone="invalid"))
        assert plugin._contact_phone_attempts["a"]==106.0
    asyncio.run(asyncio.wait_for(run(),5))


def test_phone_negative_rate_evidence_survives_new_account_objects_and_is_bounded_without_live_eviction(monkeypatch):
    async def run():
        clock=[100.0];monkeypatch.setattr(edit,"monotonic",lambda:clock[0]);plugin,old,client,state=fixture()
        await plugin.lookup_phone(old,phone());assert plugin._contact_phone_attempts=={"a":103.0}
        _,fresh,new_client,new_state=fixture()
        with pytest.raises(rpc.FloodWait):await plugin.lookup_phone(fresh,phone())
        assert new_state["calls"]==[]
        plugin._contact_phone_attempts={f"account-{index}":103.0 for index in range(128)}
        with pytest.raises(rpc.Unavailable):await plugin.lookup_phone(fresh,phone())
        assert len(plugin._contact_phone_attempts)==128 and "a" not in plugin._contact_phone_attempts
        clock[0]=103.0;await plugin.lookup_phone(fresh,phone())
        assert plugin._contact_phone_attempts=={"a":106.0} and len(new_state["calls"])==1
    asyncio.run(asyncio.wait_for(run(),5))


def test_new_contact_id_only_add_and_remove_require_exact_native_postread_without_sharing_or_note():
    async def run():
        plugin,account,client,state=fixture();state["users"][17].phone=None;state["users"][17].last_name=None
        assert await plugin.set_contact(account,setter()) is None
        request=writes(state)[0];assert request.CONSTRUCTOR_ID==0xd9ba2e54 and request.id==tl.InputUser(17,2468)
        assert (request.first_name,request.last_name,request.phone)==("Observed","","")
        assert request.add_phone_privacy_exception is False and request.note is None
        assert [type(req) for req in state["calls"]]==[functions.users.GetUsersRequest,functions.contacts.AddContactRequest,functions.users.GetUsersRequest]
        await plugin.set_contact(account,setter());assert len(writes(state))==1
        await plugin.set_contact(account,setter(add=False));assert state["users"][17].contact is False
        assert writes(state)[1].CONSTRUCTOR_ID==0x096a0e00 and writes(state)[1].id==[tl.InputUser(17,2468)]
        await plugin.set_contact(account,setter(add=False));assert len(writes(state))==2
    asyncio.run(asyncio.wait_for(run(),5))


def test_existing_contact_partial_edits_preserve_reported_fields_and_full_width_identity():
    async def run():
        uid=9007199254740993;user=tl.User(uid,first_name="Old",last_name="Preserve",phone="19995550000",contact=True)
        plugin,account,client,state=fixture(users={uid:user})
        await plugin.set_contact(account,setter(user_id=str(uid),first_name=" Literal <new> 😀 "))
        request=writes(state)[0]
        assert request.id.user_id==uid and (request.first_name,request.last_name,request.phone)==(" Literal <new> 😀 ","Preserve","19995550000")
        assert state["users"][uid].first_name==" Literal <new> 😀 "
        await plugin.set_contact(account,setter(user_id=str(uid),phone="+19995551111"))
        assert state["users"][uid].phone=="19995551111" and writes(state)[1].last_name=="Preserve"
    asyncio.run(asyncio.wait_for(run(),5))


@pytest.mark.parametrize("field",["first_name","last_name","phone"])
def test_unknown_omitted_existing_field_is_unsupported_before_native_write(field):
    async def run():
        plugin,account,client,state=fixture();state["users"][17].contact=True;setattr(state["users"][17],field,None)
        p=setter(last_name="Changed") if field=="first_name" else setter(first_name="Changed")
        with pytest.raises(rpc.NotSupported):await plugin.set_contact(account,p)
        assert writes(state)==[] and sum(isinstance(req,functions.users.GetUsersRequest) for req in state["calls"])==1
    asyncio.run(asyncio.wait_for(run(),5))


@pytest.mark.parametrize("changes",[{"first_name":""},{"last_name":""},{"phone":""}])
def test_existing_clear_gaps_refuse_before_dispatch_but_fresh_matching_fields_can_noop(changes):
    async def run():
        plugin,account,client,state=fixture();state["users"][17].contact=True
        with pytest.raises(rpc.NotSupported):await plugin.set_contact(account,setter(**changes))
        assert writes(state)==[]
        state["users"][17].phone=None;state["users"][17].last_name=None
        await plugin.set_contact(account,setter(first_name="Observed"));assert writes(state)==[]
    asyncio.run(asyncio.wait_for(run(),5))


@pytest.mark.parametrize("method,p",[("lookup.username",username(username="@")),("lookup.username",username(username=" ")),
    ("lookup.username",username(username="я"*129)),("lookup.phone",phone(phone="+1 999")),("lookup.phone",phone(phone="1"*16)),
    ("contacts.set",setter(add=1)),("contacts.set",setter(user_id="017")),("contacts.set",setter(user_id="-17")),
    ("contacts.set",setter(add=False,first_name="Ignored?")),("contacts.set",setter(first_name="я"*129)),
    ("contacts.set",setter(last_name="\ud800")),("contacts.set",setter(phone="https://example.invalid"))])
def test_strict_inputs_refuse_before_native_lookup_or_phone_cooldown(method,p):
    async def run():
        plugin,account,client,state=fixture()
        with pytest.raises(rpc.InvalidParams):await edit.invoke(plugin,account,client,p,method)
        assert state["calls"]==[] and client.get_input_entity.await_count==0 and "contact_edit_pool" not in account.data
    asyncio.run(asyncio.wait_for(run(),5))


@pytest.mark.parametrize("kind",["no-ack","false-ack","bad-ack-vector","foreign-user","contact-mismatch","name-mismatch","phone-hidden"])
def test_possible_mutation_requires_actual_ack_and_exact_postread_or_is_unknown_without_replay(kind):
    async def run():
        plugin,account,client,state=fixture();reads=0
        def changed(req,result):
            nonlocal reads
            if isinstance(req,functions.contacts.AddContactRequest):
                if kind=="no-ack":return None
                if kind=="false-ack":return False
                if kind=="bad-ack-vector":result.users=None
            if isinstance(req,functions.users.GetUsersRequest):
                reads+=1
                if reads==2:
                    if kind=="foreign-user":result[0].id=18
                    elif kind=="contact-mismatch":result[0].contact=False
                    elif kind=="name-mismatch":result[0].first_name="Different"
                    elif kind=="phone-hidden":result[0].phone=None
            return result
        state["hook"]=changed
        with pytest.raises(rpc.PluginError) as caught:await plugin.set_contact(account,setter(first_name="Changed",phone="+19995551111"))
        assert caught.value.data["reason"]=="outcome_unknown" and caught.value.data["retry_safe"] is False
        assert len(writes(state))==1 and state["users"][17].contact is True
        assert account.data["contact_edit_pool"]["active"]==0 and not account.data["contact_edit_pool"]["writes"]
    asyncio.run(asyncio.wait_for(run(),5))


def test_native_refusal_and_unknown_marker_are_distinct_and_self_is_rejected_before_write():
    async def run():
        for marker in [False,True]:
            error=tg.ChatAdminRequiredError(None)
            if marker:error.data={"outcome":"unknown","retry_safe":False}
            plugin,account,client,state=fixture(write_error=error)
            with pytest.raises(rpc.PluginError) as caught:await plugin.set_contact(account,setter())
            assert (caught.value.data.get("reason")=="outcome_unknown") is marker and len(writes(state))==1
        plugin,account,client,state=fixture()
        with pytest.raises(rpc.NotSupported):await plugin.set_contact(account,setter(user_id="100"))
        assert state["calls"]==[]
    asyncio.run(asyncio.wait_for(run(),5))


@pytest.mark.parametrize("point",["lookup","self","preflight","write","postread","caps","stopped-error"])
def test_original_client_run_capabilities_and_public_running_guard_each_await_even_on_error(point):
    async def run():
        plugin,account,client,state=fixture();original=client.side_effect;reads=0
        async def changed(req):
            nonlocal reads
            result=await original(req)
            if isinstance(req,functions.users.GetUsersRequest):reads+=1
            if point=="preflight" and reads==1 or point=="postread" and reads==2 or point=="write" and isinstance(req,functions.contacts.AddContactRequest):
                account.data.pop("contact_edit",None)
            if point=="caps" and isinstance(req,functions.contacts.AddContactRequest):plugin.capabilities={**plugin.capabilities}
            if point=="stopped-error" and isinstance(req,functions.contacts.AddContactRequest):account.running=False;raise OSError("private-fixture-marker")
            return result
        client.side_effect=changed
        if point=="lookup":
            async def lookup(peer):account.data.pop("contact_edit",None);return tl.InputPeerUser(17,2468)
            client.get_input_entity.side_effect=lookup
        if point=="self":
            async def me(**kwargs):account.data.pop("contact_edit",None);return tl.User(100,is_self=True,access_hash=1357)
            client.get_me.side_effect=me
        with pytest.raises(rpc.PluginError) as caught:await plugin.set_contact(account,setter())
        assert (caught.value.data.get("reason")=="outcome_unknown") == (point in ("write","postread","caps","stopped-error"))
        assert "private-fixture" not in str(caught.value) and account.data["contact_edit_pool"]["active"]==0
    asyncio.run(asyncio.wait_for(run(),5))


def test_phone_attempt_held_caller_loss_and_run_reset_do_not_release_job_or_reset_cooldown(monkeypatch):
    async def run():
        monkeypatch.setattr(edit,"monotonic",lambda:100.0);plugin,account,client,state=fixture();original=client.side_effect
        entered,release=asyncio.Event(),asyncio.Event()
        async def held(req):
            if isinstance(req,functions.contacts.ResolvePhoneRequest):entered.set();await release.wait()
            return await original(req)
        client.side_effect=held;caller=asyncio.create_task(plugin.lookup_phone(account,phone()));await entered.wait()
        with pytest.raises(rpc.FloodWait):await plugin.lookup_phone(account,phone())
        assert client.call_count==1
        caller.cancel()
        with pytest.raises(rpc.Cancelled):await caller
        pool=account.data["contact_edit_pool"];assert pool["active"]==1
        edit.invalidate(account);account.data["contact_edit_ready"]=True
        with pytest.raises(rpc.FloodWait):await plugin.lookup_phone(account,phone())
        assert pool["active"]==1 and plugin._contact_phone_attempts["a"]==103.0
        release.set();await edit.drain(account);assert pool["active"]==0 and len(state["calls"])==1
    asyncio.run(asyncio.wait_for(run(),5))


def test_four_actual_jobs_per_user_slot_and_same_client_run_invalidation_survive_caller_loss():
    async def run():
        plugin,account,client,state=fixture();original=client.side_effect;entered=0;reached,release=asyncio.Event(),asyncio.Event()
        async def held(req):
            nonlocal entered
            if isinstance(req,functions.contacts.AddContactRequest):
                entered+=1
                if entered==4:reached.set()
                await release.wait()
            return await original(req)
        client.side_effect=held
        callers=[asyncio.create_task(plugin.set_contact(account,setter(user_id=str(uid)))) for uid in range(17,21)]
        await reached.wait()
        for task in callers:task.cancel()
        errors=await asyncio.gather(*callers,return_exceptions=True)
        assert all(isinstance(error,rpc.PluginError) and error.data["reason"]=="outcome_unknown" for error in errors)
        pool=account.data["contact_edit_pool"];assert pool["active"]==4
        with pytest.raises(rpc.Unavailable):await plugin.lookup_phone(account,phone())
        assert "a" not in plugin._contact_phone_attempts,"global busy does not consume a native phone attempt"
        edit.invalidate(account);account.data["contact_edit_ready"]=True;release.set();await edit.drain(account)
        assert pool["active"]==0 and not pool["writes"] and len(writes(state))==4
        client.side_effect=original;await plugin.set_contact(account,setter());assert len(writes(state))==4
        # One held mutation also excludes a same-user remove with free global slots.
        state["users"][17].contact=False;release.clear();reached.clear();entered=3;client.side_effect=held
        first=asyncio.create_task(plugin.set_contact(account,setter()));await reached.wait()
        with pytest.raises(rpc.Unavailable):await plugin.set_contact(account,setter(add=False))
        first.cancel()
        with pytest.raises(rpc.PluginError):await first
        assert pool["active"]==1 and 17 in pool["writes"]
        release.set();await edit.drain(account);assert pool["active"]==0
    asyncio.run(asyncio.wait_for(run(),5))


def test_deadline_is_bounded_before_and_after_possible_mutation_without_native_retry(monkeypatch):
    async def run():
        plugin,account,client,state=fixture();original=client.side_effect
        async def held(req):
            if isinstance(req,(functions.contacts.ResolveUsernameRequest,functions.contacts.AddContactRequest)):await asyncio.Future()
            return await original(req)
        client.side_effect=held
        for method,p,unknown in [("lookup.username",username(),False),("contacts.set",setter(),True)]:
            monkeypatch.setitem(METHODS,method,replace(METHODS[method],timeout_seconds=0.02))
            with pytest.raises(rpc.RpcTimeout) as caught:await edit.invoke(plugin,account,client,p,method)
            assert (caught.value.data.get("reason")=="outcome_unknown") is unknown
            assert account.data["contact_edit_pool"]["active"]==0
        assert sum(isinstance(call.args[0],functions.contacts.AddContactRequest) for call in client.call_args_list)==1
    asyncio.run(asyncio.wait_for(run(),5))
