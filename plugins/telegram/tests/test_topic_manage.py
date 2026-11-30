"""Locked real TL writes/observations with only synthetic transport and ACKs."""
import asyncio
from dataclasses import replace
from datetime import UTC, datetime, timedelta
from types import SimpleNamespace
from unittest.mock import AsyncMock

import pytest
from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.registry import METHODS
from contact_hub_sdk.wire import to_wire
from telethon import errors as tg, functions, types as tl, utils
from telethon.extensions import BinaryReader

from stub import NOW
from telegram_plugin import topic_manage as manage
from telegram_plugin.plugin import TelegramPlugin

CHAT = "-1000000000008"


def create(**changes):
    return replace(dto.TopicsCreateParams(account_id="a", chat_id=CHAT, title="Literal <title> 😀", icon_color=manage.COLORS[0]), **changes)


def edit(**changes):
    return replace(dto.TopicsEditParams(account_id="a", chat_id=CHAT, topic_id="50", title="New <title> 😀"), **changes)


def pin(**changes):
    return replace(dto.TopicsPinParams(account_id="a", chat_id=CHAT, topic_id="50", pinned=True), **changes)


def forum(cid=8, **changes):
    base = {"megagroup": True, "forum": True, "admin_rights": tl.ChatAdminRights(manage_topics=True)}
    base.update(changes)
    return tl.Channel(cid, "Forum", tl.ChatPhotoEmpty(), NOW, **base)


def topic(cid=8, tid=50, **changes):
    raw = tl.ForumTopic(tid, NOW, tl.PeerChannel(cid), "Before", manage.COLORS[0], 90,
        41, 42, 7, 2, 1, 0, tl.PeerUser(17), tl.PeerNotifySettings(),
        draft=tl.DraftMessage("Private draft must not import", NOW))
    for name, value in changes.items(): setattr(raw, name, value)
    return raw


def fixture(**changes):
    state = {"channels": {}, "topics": {}, "calls": [], "events": [], "alter": None, "write_error": None, "ack_error": None, "boosts": None}
    state.update(changes)
    async def respond(request):
        req = BinaryReader(bytes(request)).tgread_object()
        state["calls"].append(req)
        if isinstance(req, functions.channels.GetChannelsRequest):
            cid = req.id[0].channel_id
            return tl.messages.Chats([state["channels"].get(cid, forum(cid))])
        if isinstance(req, functions.channels.GetFullChannelRequest):
            cid = req.channel.channel_id
            full = tl.ChannelFull(cid, "Forum", 0, 0, 0, tl.PhotoEmpty(0), tl.PeerNotifySettings(), [], 1,
                boosts_applied=state["boosts"][0], boosts_unrestrict=state["boosts"][1])
            return tl.messages.ChatFull(full, [state["channels"].get(cid, forum(cid))], [])
        cid = req.peer.channel_id
        if isinstance(req, functions.messages.GetForumTopicsByIDRequest):
            tid = req.topics[0]
            raw = state["topics"].setdefault((cid, tid), topic(cid, tid))
            result = tl.messages.ForumTopics(1, [raw], [], [], [], 1)
            if state["alter"] is not None: result = state["alter"](req, result)
            return result
        if state["write_error"] is not None and getattr(state["write_error"],"message",None) != "TOPIC_NOT_MODIFIED":
            raise state["write_error"]
        if isinstance(req, functions.messages.CreateForumTopicRequest):
            raw = topic(cid, 500, title=req.title, icon_color=req.icon_color if req.icon_color is not None else manage.COLORS[0],
                icon_emoji_id=req.icon_emoji_id, top_message=500)
            state["topics"][(cid, 500)] = raw
            service = tl.MessageService(id=500, peer_id=tl.PeerChannel(cid), date=NOW,
                action=tl.MessageActionTopicCreate(req.title, raw.icon_color, icon_emoji_id=req.icon_emoji_id))
            result = tl.Updates([tl.UpdateMessageID(id=500, random_id=req.random_id),
                tl.UpdateNewChannelMessage(message=service, pts=1, pts_count=1)], [], [], NOW, 1)
        elif isinstance(req, functions.messages.EditForumTopicRequest):
            raw = state["topics"].setdefault((cid, req.topic_id), topic(cid, req.topic_id))
            for name in ("title", "closed", "hidden", "icon_emoji_id"):
                value = getattr(req, name)
                if value is not None: setattr(raw, name, value)
            result = tl.Updates([], [], [], NOW, 1)
        elif isinstance(req, functions.messages.UpdatePinnedForumTopicRequest):
            raw = state["topics"].setdefault((cid, req.topic_id), topic(cid, req.topic_id))
            raw.pinned = req.pinned
            result = tl.Updates([], [], [], NOW, 1)
        else:
            raise AssertionError(type(req))
        if state["alter"] is not None: result = state["alter"](req, result)
        if state["write_error"] is not None: raise state["write_error"]
        return result
    client = AsyncMock(side_effect=respond)
    client.get_input_entity.side_effect = lambda peer: (tl.InputPeerChannel(peer.channel_id, 0) if isinstance(peer, tl.PeerChannel)
        else tl.InputPeerChat(peer.chat_id) if isinstance(peer,tl.PeerChat) else tl.InputPeerUser(peer.user_id, 0))
    async def emit(chat_id, values, *, complete, ack):
        state["events"].append((chat_id, [to_wire(value) for value in values], complete, ack))
        if state["ack_error"] is not None: raise state["ack_error"]
        return None
    owner = SimpleNamespace(id="a", data={"client": client}, running=True, state="connected", topics_upsert=AsyncMock(side_effect=emit))
    return owner, client, state


def writes(state):
    return [req for req in state["calls"] if isinstance(req, (functions.messages.CreateForumTopicRequest,
        functions.messages.EditForumTopicRequest, functions.messages.UpdatePinnedForumTopicRequest))]


def test_create_uses_exact_locked_random_correlation_and_full_observation_without_fake_counts_or_event():
    async def run():
        owner, client, state = fixture()
        result = await TelegramPlugin().create_topic(owner, create())
        value = to_wire(result)["topic"]
        assert value["id"] == "500" and value["chat_id"] == CHAT and value["title"] == create().title
        assert (value["unread_count"], value["unread_mentions"], value["unread_reactions"]) == (7, 2, 1)
        assert all(value[name] is False for name in ("is_general", "closed", "hidden", "pinned"))
        assert "draft" not in value and "ext" not in value and "icon_custom_emoji_id" not in value
        request = writes(state)[0]
        assert request.CONSTRUCTOR_ID == 0x2f98c3d5 and -(2**63) <= request.random_id < 2**63
        assert request.peer == tl.InputPeerChannel(8, 0) and request.icon_color == manage.COLORS[0]
        assert request.title_missing is False and request.send_as is None
        assert len(writes(state)) == 1 and state["events"] == [] and owner.data["topic_mutation_pool"]["active"] == 0
        assert isinstance(state["calls"][-1], functions.messages.GetForumTopicsByIDRequest)
        assert state["calls"][-1].topics == [500]
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("kind,params,field,target", [
    ("edit", edit(), "title", edit().title),
    ("edit", edit(title=None, closed=False), "closed", False),
    ("edit", edit(topic_id="1", title=None, hidden=False), "hidden", False),
    ("pin", pin(), "pinned", True), ("pin", pin(pinned=False), "pinned", False),
])
def test_exact_single_field_flags_false_values_and_acknowledged_draft_free_partial_metadata(kind, params, field, target):
    async def run():
        owner, client, state = fixture()
        state["topics"][(8, int(params.topic_id))] = topic(tid=int(params.topic_id), **{field: not target} if isinstance(target, bool) else {})
        assert await manage.invoke(owner, client, params, kind) is None
        request = writes(state)[0]
        assert request.CONSTRUCTOR_ID == (0x175df251 if kind == "pin" else 0xcecc1134)
        assert getattr(request, field) == target and request.topic_id == int(params.topic_id)
        if kind == "edit":
            assert all(getattr(request, name) is None for name in ("title", "closed", "hidden", "icon_emoji_id") if name != field)
        assert len(writes(state)) == 1 and len(state["events"]) == 1
        chat, values, complete, ack = state["events"][0]
        assert chat == CHAT and complete is False and ack is True and values[0][field] == target
        assert "draft" not in values[0] and "ext" not in values[0]
        assert isinstance(state["calls"][-1], functions.messages.GetForumTopicsByIDRequest)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("kind,p", [("edit", edit(title="Before")), ("pin", pin(pinned=False))])
@pytest.mark.parametrize("failure", [None, "error"])
def test_matching_noop_still_requires_actual_positive_metadata_ack(kind, p, failure):
    async def run():
        owner, client, state = fixture(ack_error=OSError("private-ack-marker") if failure == "error" else None)
        if failure is None:
            assert await manage.invoke(owner, client, p, kind) is None
        else:
            with pytest.raises(rpc.PluginError) as caught: await manage.invoke(owner, client, p, kind)
            assert caught.value.data["reason"] == "outcome_unknown" and caught.value.data["retry_safe"] is False
            assert "private-ack-marker" not in str(caught.value)
        assert writes(state) == [] and len(state["events"]) == 1 and owner.topics_upsert.await_args.kwargs["ack"] is True
    asyncio.run(asyncio.wait_for(run(), 5))


def test_not_modified_uses_generic_locked_error_then_exact_postread_and_ack():
    async def run():
        owner, client, state = fixture(write_error=tg.BadRequestError(None, "TOPIC_NOT_MODIFIED", 400))
        assert await manage.invoke(owner, client, edit(), "edit") is None
        assert len(writes(state)) == 1 and len(state["events"]) == 1
        assert sum(isinstance(req, functions.messages.GetForumTopicsByIDRequest) for req in state["calls"]) == 2
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("p,kind", [(create(title=""), "create"), (create(title="  "), "create"), (create(title="я"*65), "create"),
    (create(title="\ud800"), "create"), (create(icon_color=0x123456), "create"), (create(icon_color=True), "create"),
    (create(icon_custom_emoji_id="0"), "create"), (create(icon_custom_emoji_id=str(2**63)), "create"),
    (edit(title=None), "edit"), (edit(closed=True), "edit"), (edit(title=None, hidden=False), "edit"),
    (edit(title=None, closed=0), "edit"), (edit(topic_id="01"), "edit"), (edit(title=None, icon_custom_emoji_id="0"), "edit"),
    (edit(topic_id="1", title=None, icon_custom_emoji_id="17"), "edit"), (pin(pinned=1), "pin")])
def test_invalid_or_unrepresentable_input_is_rejected_before_lookup_or_native_write(p, kind):
    async def run():
        owner, client, state = fixture()
        with pytest.raises((rpc.InvalidParams, rpc.NotSupported)): await manage.invoke(owner, client, p, kind)
        assert state["calls"] == [] and client.get_input_entity.await_count == 0
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("changes", [{"forum":False}, {"broadcast":True}, {"monoforum":True}, {"min":True}, {"left":True}])
def test_nonordinary_unavailable_or_incomplete_forum_never_reaches_mutation(changes):
    async def run():
        owner, client, state = fixture(channels={8: forum(**changes)})
        with pytest.raises(rpc.PluginError): await manage.invoke(owner, client, create(), "create")
        assert writes(state) == [] and state["events"] == []
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("chat", ["-8","18"])
def test_basic_groups_private_and_bot_forums_are_not_topic_management_peers(chat):
    async def run():
        owner,client,state = fixture()
        with pytest.raises(rpc.NotSupported): await manage.invoke(owner,client,create(chat_id=chat),"create")
        assert state["calls"] == [] and state["events"] == []
    asyncio.run(asyncio.wait_for(run(),5))


def test_exact_utf8_boundary_and_six_native_color_choices_are_accepted():
    async def run():
        for color in manage.COLORS:
            owner,client,state = fixture()
            result = await manage.invoke(owner,client,create(title="я"*64,icon_color=color),"create")
            assert result.topic.title == "я"*64 and result.topic.icon_color == color and len(writes(state)) == 1
    asyncio.run(asyncio.wait_for(run(),5))


def test_native_permissions_distinguish_creator_manager_member_own_topic_and_pin_rights():
    async def run():
        for rights, my, kind, permitted in [(None, False, "create", True), (None, True, "edit", True),
            (None, False, "edit", False), (tl.ChatAdminRights(pin_messages=True), True, "pin", False),
            (tl.ChatAdminRights(manage_topics=True), False, "pin", True)]:
            owner, client, state = fixture(channels={8: forum(admin_rights=rights)})
            state["topics"][(8, 50)] = topic(my=my)
            p = {"create":create(), "edit":edit(), "pin":pin()}[kind]
            if permitted: await manage.invoke(owner, client, p, kind)
            else:
                with pytest.raises(rpc.Forbidden): await manage.invoke(owner, client, p, kind)
                assert writes(state) == [] and state["events"] == []
        owner, client, state = fixture(channels={8:forum(admin_rights=None, creator=True, default_banned_rights=tl.ChatBannedRights(None, manage_topics=True))})
        await manage.invoke(owner, client, create(), "create");assert len(writes(state)) == 1
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("applied,required,permitted", [(3,3,True), (2,3,False), (0,0,False)])
def test_default_restriction_requires_exact_fresh_full_boost_exemption(applied, required, permitted):
    async def run():
        owner, client, state = fixture(channels={8:forum(admin_rights=None, default_banned_rights=tl.ChatBannedRights(None, manage_topics=True))}, boosts=(applied,required))
        if permitted: await manage.invoke(owner, client, create(), "create")
        else:
            with pytest.raises(rpc.Forbidden): await manage.invoke(owner, client, create(), "create")
        assert any(isinstance(req, functions.channels.GetFullChannelRequest) for req in state["calls"])
        assert len(writes(state)) == int(permitted)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("kind", ["create", "edit", "pin"])
def test_server_definite_refusal_is_not_unknown_and_never_retried(kind):
    async def run():
        owner, client, state = fixture(write_error=tg.ChatAdminRequiredError(None))
        with pytest.raises(rpc.Forbidden) as caught:
            await manage.invoke(owner, client, {"create":create(), "edit":edit(), "pin":pin()}[kind], kind)
        assert "outcome" not in caught.value.data and len(writes(state)) == 1 and state["events"] == []
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("bad", ["no-correlation", "duplicate", "foreign", "wrong-title", "too-long", "missing-topic"])
def test_create_never_fabricates_identity_or_retries_after_unverifiable_postdispatch_result(bad):
    async def run():
        def alter(req, result):
            if isinstance(req, functions.messages.CreateForumTopicRequest):
                if bad == "no-correlation": result.updates.pop(0)
                elif bad == "duplicate": result.updates.append(result.updates[0])
                elif bad == "foreign": result.updates[1].message.peer_id = tl.PeerChannel(9)
                elif bad == "wrong-title": result.updates[1].message.action.title = "Different"
                elif bad == "too-long": return tl.UpdatesTooLong()
            elif bad == "missing-topic": result.topics = [tl.ForumTopicDeleted(500)]
            return result
        owner, client, state = fixture(alter=alter)
        with pytest.raises(rpc.PluginError) as caught: await manage.invoke(owner, client, create(), "create")
        assert caught.value.data["reason"] == "outcome_unknown" and caught.value.data["retry_safe"] is False
        assert len(writes(state)) == 1 and state["events"] == []
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("bad", ["foreign", "deleted", "short", "count", "counter"])
def test_malformed_or_unavailable_exact_preflight_topic_is_not_a_write(bad):
    async def run():
        def alter(req, result):
            if bad == "foreign": result.topics[0].peer = tl.PeerChannel(9)
            elif bad == "deleted": result.topics = [tl.ForumTopicDeleted(50)]
            elif bad == "short": result.topics[0].short = True
            elif bad == "count": result.count = True
            else: result.topics[0].unread_count = -1
            return result
        owner, client, state = fixture(alter=alter)
        with pytest.raises(rpc.PluginError): await manage.invoke(owner, client, edit(), "edit")
        assert writes(state) == [] and state["events"] == []
    asyncio.run(asyncio.wait_for(run(), 5))


def test_real_four_held_writes_and_caller_loss_keep_slots_until_native_settlement_without_retry():
    async def run():
        owner, client, state = fixture()
        original = client.side_effect
        reached, release = asyncio.Event(), asyncio.Event()
        entered = 0
        async def held(req):
            nonlocal entered
            if isinstance(req, functions.messages.CreateForumTopicRequest):
                entered += 1
                if entered == 4: reached.set()
                await release.wait()
            return await original(req)
        client.side_effect = held
        requests = [asyncio.create_task(manage.invoke(owner, client, create(chat_id=str(utils.get_peer_id(tl.PeerChannel(cid)))), "create")) for cid in range(8,12)]
        await reached.wait()
        for task in requests: task.cancel()
        errors = await asyncio.gather(*requests, return_exceptions=True)
        assert all(isinstance(error,rpc.PluginError) and error.data["reason"] == "outcome_unknown" for error in errors)
        assert owner.data["topic_mutation_pool"]["active"] == 4
        with pytest.raises(rpc.Unavailable): await manage.invoke(owner, client, create(chat_id="-1000000000012"), "create")
        release.set();await manage.drain(owner)
        assert entered == len(writes(state)) == 4 and owner.data["topic_mutation_pool"]["active"] == 0
    asyncio.run(asyncio.wait_for(run(), 5))


def test_same_forum_admission_precedes_fresh_rights_preflight_and_cancellation_never_frees_it_early():
    async def run():
        owner, client, state = fixture()
        original = client.side_effect
        reached, release = asyncio.Event(), asyncio.Event()
        async def held(req):
            if isinstance(req, functions.channels.GetChannelsRequest):
                reached.set();await release.wait()
            return await original(req)
        client.side_effect = held
        first = asyncio.create_task(manage.invoke(owner, client, create(), "create"));await reached.wait()
        with pytest.raises(rpc.Unavailable): await manage.invoke(owner, client, edit(), "edit")
        assert client.call_count == 1
        first.cancel()
        with pytest.raises(rpc.Cancelled): await first
        assert owner.data["topic_mutation_pool"]["active"] == 1
        release.set();await manage.drain(owner)
        assert writes(state) == [] and owner.data["topic_mutation_pool"]["active"] == 0
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("point", ["lookup", "rights", "target", "write", "post-read", "ack"])
def test_every_real_await_retains_original_run_and_late_write_or_ack_is_unknown(point):
    async def run():
        owner, client, state = fixture()
        original = client.side_effect
        reads = 0
        async def changed(req):
            nonlocal reads
            result = await original(req)
            if isinstance(req, functions.messages.GetForumTopicsByIDRequest): reads += 1
            if (point == "rights" and isinstance(req, functions.channels.GetChannelsRequest)
                    or point == "target" and reads == 1 and isinstance(req, functions.messages.GetForumTopicsByIDRequest)
                    or point == "write" and isinstance(req, functions.messages.EditForumTopicRequest)
                    or point == "post-read" and reads == 2): owner.data.pop("topic_mutations", None)
            return result
        client.side_effect = changed
        if point == "lookup":
            async def lookup(peer): owner.data.pop("topic_mutations", None);return tl.InputPeerChannel(8,0)
            client.get_input_entity.side_effect = lookup
        if point == "ack":
            async def ack(*args, **kwargs): owner.data.pop("topic_mutations", None)
            owner.topics_upsert.side_effect = ack
        with pytest.raises(rpc.PluginError) as caught: await manage.invoke(owner, client, edit(), "edit")
        assert bool(caught.value.data.get("reason") == "outcome_unknown") == (point in ("write","post-read","ack"))
        assert owner.data["topic_mutation_pool"]["active"] == 0
    asyncio.run(asyncio.wait_for(run(), 5))


def test_deadline_before_and_after_dispatch_is_bounded_and_does_not_reissue(monkeypatch):
    async def run():
        owner, client, state = fixture()
        lookup = client.get_input_entity.side_effect
        async def held_lookup(peer): await asyncio.Future()
        client.get_input_entity.side_effect = held_lookup
        monkeypatch.setitem(METHODS,"topics.create",replace(METHODS["topics.create"],timeout_seconds=0))
        with pytest.raises(rpc.RpcTimeout): await manage.invoke(owner,client,create(),"create")
        assert writes(state) == []
        client.get_input_entity.side_effect = lookup
        monkeypatch.setitem(METHODS,"topics.create",replace(METHODS["topics.create"],timeout_seconds=0.02))
        original = client.side_effect
        async def held(req):
            if isinstance(req,functions.messages.CreateForumTopicRequest): await asyncio.Future()
            return await original(req)
        client.side_effect = held
        with pytest.raises(rpc.PluginError) as caught: await manage.invoke(owner,client,create(),"create")
        assert caught.value.data["reason"] == "outcome_unknown" and owner.data["topic_mutation_pool"]["active"] == 0
    asyncio.run(asyncio.wait_for(run(),5))


def test_full_width_custom_ids_are_real_native_optional_fields_but_reset_is_never_substituted():
    async def run():
        for kind,p in [("create",create(icon_color=None,icon_custom_emoji_id="9007199254740993")),
                       ("edit",edit(title=None,icon_custom_emoji_id="9007199254740993"))]:
            owner,client,state = fixture()
            result = await manage.invoke(owner,client,p,kind)
            request = writes(state)[0]
            assert request.icon_emoji_id == 9007199254740993
            observed = to_wire(result)["topic"] if kind == "create" else state["events"][0][1][0]
            assert observed["icon_custom_emoji_id"] == "9007199254740993"
            if kind == "create": assert request.icon_color is None
    asyncio.run(asyncio.wait_for(run(),5))


def test_individual_restrictions_expire_independently_of_default_boost_exemptions():
    async def run():
        for until,allowed in [(datetime.now(UTC)+timedelta(seconds=60),False),
                              (datetime.now(UTC)-timedelta(seconds=60),True), (None,False)]:
            # Native dates have second precision.
            if until is not None: until = until.replace(microsecond=0)
            owner,client,state = fixture(channels={8:forum(admin_rights=None,banned_rights=tl.ChatBannedRights(until,manage_topics=True))})
            if allowed: await manage.invoke(owner,client,create(),"create")
            else:
                with pytest.raises(rpc.Forbidden): await manage.invoke(owner,client,create(),"create")
            assert len(writes(state)) == int(allowed)
    asyncio.run(asyncio.wait_for(run(),5))


def test_reconnect_same_client_keeps_actual_old_pool_and_forum_until_real_native_reply():
    async def run():
        owner,client,state = fixture();original = client.side_effect
        reached,release = asyncio.Event(),asyncio.Event()
        async def held(req):
            if isinstance(req,functions.messages.CreateForumTopicRequest): reached.set();await release.wait()
            return await original(req)
        client.side_effect = held
        first = asyncio.create_task(manage.invoke(owner,client,create(),"create"));await reached.wait()
        pool = owner.data["topic_mutation_pool"]
        manage.invalidate(owner);owner.data["topic_mutation_ready"] = True
        with pytest.raises(rpc.Unavailable): await manage.invoke(owner,client,edit(),"edit")
        assert owner.data["topic_mutation_pool"] is pool and pool["active"] == 1
        release.set()
        with pytest.raises(rpc.PluginError) as caught: await first
        assert caught.value.data["reason"] == "outcome_unknown" and pool["active"] == 0
        client.side_effect = original
        await manage.invoke(owner,client,create(),"create")
        assert len(writes(state)) == 2 and pool["active"] == 0
    asyncio.run(asyncio.wait_for(run(),5))


@pytest.mark.parametrize("point", ["rights", "ack"])
def test_public_stopped_account_refuses_before_stop_hook_run_invalidation(point):
    async def run():
        owner,client,state = fixture();original = client.side_effect
        async def stopped(req):
            result = await original(req)
            if isinstance(req,functions.channels.GetChannelsRequest): owner.running = False
            return result
        if point == "rights": client.side_effect = stopped
        else:
            async def dropped(*args,**kwargs):
                # SDK emit can quietly return None after _stopped is set,
                # before the plugin stop hook invalidates its captured run.
                owner.running = False
            owner.topics_upsert.side_effect = dropped
        with pytest.raises(rpc.PluginError) as caught:
            await manage.invoke(owner,client,edit(title="Before"),"edit")
        assert bool(caught.value.data.get("reason") == "outcome_unknown") == (point == "ack")
        assert writes(state) == [] and owner.data["topic_mutation_pool"]["active"] == 0
    asyncio.run(asyncio.wait_for(run(),5))
