import asyncio
import json
from dataclasses import replace
from datetime import datetime
from types import SimpleNamespace
from unittest.mock import AsyncMock

import pytest
from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.registry import METHODS
from contact_hub_sdk.wire import to_wire
from telethon import errors, functions, types as tl
from telethon.extensions import BinaryReader

from stub import NOW
from telegram_plugin import members
from telegram_plugin.plugin import TelegramPlugin

CHAT = "-1000000000008"


def params(**changes):
    return replace(dto.MembersListParams(account_id="a", chat_id=CHAT, limit=2), **changes)


def user(uid, **changes):
    return tl.User(uid, first_name=f"Literal <member {uid}> 😀", access_hash=987654321,
                   bot_info_version=1 if changes.get("bot") else None, **changes)


def channel(participants=None, users=None, count=500):
    if participants is None: participants = [tl.ChannelParticipant(2, NOW)]
    if users is None:
        users = [user(getattr(p, "user_id", None) or p.peer.user_id) for p in participants]
    return tl.channels.ChannelParticipants(count, participants, [], users)


def basic(participants=None, users=None, version=1):
    if participants is None:
        participants = [tl.ChatParticipantCreator(1), tl.ChatParticipantAdmin(2, 1, NOW, rank="<admin>"), tl.ChatParticipant(3, 1, NOW)]
    if users is None: users = [user(p.user_id, bot=True if p.user_id == 3 else None) for p in participants]
    roster = tl.ChatParticipants(8, participants, version)
    return tl.messages.ChatFull(tl.ChatFull(8, "<group>", roster, tl.PeerNotifySettings()),
                               [tl.Chat(8, "Basic", tl.ChatPhotoEmpty(), 3, NOW, 1)], users)


def fixture(responses, *, basic_peer=False, monoforum=False):
    calls = []
    async def respond(request):
        decoded = BinaryReader(bytes(request)).tgread_object()
        calls.append(decoded)
        if isinstance(decoded, functions.channels.GetChannelsRequest):
            return tl.messages.Chats([tl.Channel(8, "Group", tl.ChatPhotoEmpty(), NOW, megagroup=True, monoforum=monoforum)])
        response = responses.pop(0)
        if isinstance(response, BaseException): raise response
        return response
    client = AsyncMock(side_effect=respond)
    client.get_input_entity.return_value = tl.InputPeerChat(8) if basic_peer else tl.InputPeerChannel(8, 24680)
    owner = SimpleNamespace(data={"client": client}, running=True, state="connected")
    return owner, client, calls


@pytest.mark.parametrize("kind,filter_type,participant,kwargs,role", [
    (None, tl.ChannelParticipantsRecent, tl.ChannelParticipant(2, NOW), {}, "member"),
    ("all", tl.ChannelParticipantsRecent, tl.ChannelParticipantSelf(2, 1, NOW), {}, "member"),
    ("admins", tl.ChannelParticipantsAdmins, tl.ChannelParticipantAdmin(2, 1, NOW, tl.ChatAdminRights(), is_self=True, inviter_id=1), {}, "admin"),
    ("banned", tl.ChannelParticipantsKicked, tl.ChannelParticipantBanned(tl.PeerUser(2), 1, NOW, tl.ChatBannedRights(NOW, view_messages=True)), {}, "banned"),
    ("restricted", tl.ChannelParticipantsBanned, tl.ChannelParticipantBanned(tl.PeerUser(2), 1, NOW, tl.ChatBannedRights(NOW), left=True), {}, "restricted"),
    ("bots", tl.ChannelParticipantsBots, tl.ChannelParticipant(2, NOW), {"bot": True}, "member"),
])
def test_exact_native_channel_filters_and_role_projection_are_serialized(kind, filter_type, participant, kwargs, role):
    async def exercise():
        owner, client, calls = fixture([channel([participant], [user(2, **kwargs)])])
        body = to_wire(await members.list_members(owner, client, params(filter=kind)))
        assert body["members"][0]["role"] == role and body["total"] == 500 and body["next_cursor"]
        member = body["members"][0]
        assert member["user"]["id"] == "2" and member["user"]["display_name"] == "Literal <member 2> 😀"
        if role in ("banned", "restricted"):
            assert "joined_at" not in member and "invited_by" not in member
        else: assert member["joined_at"].startswith("2025-01-01")
        assert isinstance(calls[0], functions.channels.GetChannelsRequest)
        request = calls[1]
        assert isinstance(request, functions.channels.GetParticipantsRequest) and isinstance(request.filter, filter_type)
        assert request.channel == tl.InputChannel(8, 24680) and (request.offset, request.limit, request.hash) == (0, 2, 0)
        if kind in ("banned", "restricted"): assert request.filter.q == ""
        assert "access_hash" not in json.dumps(body) and "avatar_path" not in json.dumps(body) and "ext" not in member
    asyncio.run(asyncio.wait_for(exercise(), 5))


def test_all_native_roles_and_actual_optional_fields_preserve_unknown_information():
    async def exercise():
        raw = [tl.ChannelParticipantCreator(1, tl.ChatAdminRights(), rank="Owner"),
               tl.ChannelParticipantAdmin(2, 10, NOW, tl.ChatAdminRights(), is_self=True, inviter_id=9, rank="<admin>"),
               tl.ChannelParticipantLeft(tl.PeerUser(3)), tl.ChannelParticipant(4, NOW)]
        owner, client, _ = fixture([channel(raw, [user(1), user(2), tl.UserEmpty(3), user(4)])])
        body = to_wire(await members.list_members(owner, client, params(limit=4)))
        assert [item["role"] for item in body["members"]] == ["owner", "admin", "left", "member"]
        assert "joined_at" not in body["members"][0] and "invited_by" not in body["members"][0]
        assert body["members"][1]["invited_by"] == "9" and body["members"][1]["rank"] == "<admin>"
        assert body["members"][2] == {"user": {"id": "3"}, "role": "left"}
    asyncio.run(asyncio.wait_for(exercise(), 5))


def test_short_native_pages_ignore_total_for_exhaustion_and_advance_by_actual_records():
    async def exercise():
        owner, client, calls = fixture([channel([tl.ChannelParticipant(2, NOW)], count=1),
                                       channel([tl.ChannelParticipant(3, NOW)], count=1), channel([], [], count=1)])
        first = await members.list_members(owner, client, params())
        second = await members.list_members(owner, client, params(cursor=first.next_cursor))
        assert [calls[1].offset, calls[3].offset] == [0, 1] and second.next_cursor
        final = await members.list_members(owner, client, params(cursor=second.next_cursor))
        assert calls[-1].offset == 2 and final.members == [] and final.next_cursor is None
    asyncio.run(asyncio.wait_for(exercise(), 5))


def test_duplicate_page_invalid_scope_filter_tamper_or_old_run_cursor_never_progresses():
    async def exercise():
        owner, client, calls = fixture([channel(), channel()])
        first = await members.list_members(owner, client, params())
        for changed in [params(account_id="b"), params(chat_id="-1000000000009"), params(filter="all"), params(filter="admins")]:
            with pytest.raises(rpc.InvalidParams): await members.list_members(owner, client, replace(changed, cursor=first.next_cursor))
        with pytest.raises(rpc.InvalidParams): await members.list_members(owner, client, params(cursor=first.next_cursor[:-2] + "AA"))
        with pytest.raises(rpc.Internal): await members.list_members(owner, client, params(cursor=first.next_cursor))
        original_count = len(calls)
        owner.data.pop("member_pages")
        with pytest.raises(rpc.InvalidParams): await members.list_members(owner, client, params(cursor=first.next_cursor))
        assert len(calls) == original_count
    asyncio.run(asyncio.wait_for(exercise(), 5))


@pytest.mark.parametrize("change", ["not-modified", "duplicate", "missing-user", "duplicate-user", "min-user", "bad-user", "bool-count", "oversized", "foreign-family", "bad-rights", "bad-flag", "bad-date", "bad-name", "bad-chat-id", "bad-chats"])
def test_unavailable_malformed_or_excessive_pages_fail_whole_read(change):
    async def exercise():
        value = channel()
        if change == "not-modified": value = tl.channels.ChannelParticipantsNotModified()
        elif change == "duplicate": value.participants *= 2
        elif change == "missing-user": value.users = []
        elif change == "duplicate-user": value.users *= 2
        elif change == "min-user": value.users[0].min = True
        elif change == "bad-user": value.users[0].id = True
        elif change == "bool-count": value.count = True
        elif change == "oversized": value.participants *= 3
        elif change == "foreign-family": value.participants = [tl.ChatParticipant(2, 1, NOW)]
        elif change == "bad-rights": value.participants = [tl.ChannelParticipantBanned(tl.PeerUser(2), 1, NOW, None)]
        elif change == "bad-flag": value.users[0].bot = "false"
        elif change == "bad-date": value.participants[0].date = datetime(2025, 1, 1)
        elif change == "bad-name": value.users[0].first_name = "x" * (members.MAX_TEXT_BYTES + 1)
        elif change == "bad-chat-id": value.users[0].id = 9
        else: value.chats = None
        owner, client, _ = fixture([value])
        with pytest.raises((rpc.Internal, rpc.NotSupported)): await members.list_members(owner, client, params())
    asyncio.run(asyncio.wait_for(exercise(), 5))


@pytest.mark.parametrize("native", [tl.ChannelParticipantBanned(tl.PeerChannel(9), 1, NOW, tl.ChatBannedRights(NOW)),
                                     tl.ChannelParticipantLeft(tl.PeerChat(9))])
def test_non_user_banned_or_left_peer_rejects_whole_page_without_synthetic_contact(native):
    async def exercise():
        owner, client, _ = fixture([channel([tl.ChannelParticipant(2, NOW), native], [user(2)])])
        with pytest.raises(rpc.NotSupported): await members.list_members(owner, client, params())
    asyncio.run(asyncio.wait_for(exercise(), 5))


def test_basic_full_roster_is_filtered_then_paged_with_actual_version_and_roster_binding():
    async def exercise():
        owner, client, calls = fixture([basic(), basic(), basic(), basic()], basic_peer=True)
        p = params(chat_id="-8")
        first = await members.list_members(owner, client, p)
        assert [item.role for item in first.members] == ["owner", "admin"] and first.next_cursor and first.total == 3
        second = await members.list_members(owner, client, replace(p, cursor=first.next_cursor))
        assert [item.user.id for item in second.members] == ["3"] and second.next_cursor is None
        admins = await members.list_members(owner, client, replace(p, filter="admins"))
        assert admins.total == 2 and admins.next_cursor is None
        bots = await members.list_members(owner, client, replace(p, filter="bots"))
        assert [item.user.id for item in bots.members] == ["3"] and bots.total == 1
        assert all(isinstance(request, functions.messages.GetFullChatRequest) and request.chat_id == 8 for request in calls)
    asyncio.run(asyncio.wait_for(exercise(), 5))


@pytest.mark.parametrize("change", ["version", "name", "role"])
def test_basic_roster_change_requires_refresh_instead_of_mixing_snapshot_pages(change):
    async def exercise():
        changed = basic()
        if change == "version": changed.full_chat.participants.version = 2
        elif change == "name": changed.users[0].first_name = "Changed"
        else: changed.full_chat.participants.participants[1] = tl.ChatParticipant(2, 1, NOW)
        owner, client, _ = fixture([basic(), changed], basic_peer=True)
        first = await members.list_members(owner, client, params(chat_id="-8"))
        with pytest.raises(rpc.InvalidParams): await members.list_members(owner, client, params(chat_id="-8", cursor=first.next_cursor))
    asyncio.run(asyncio.wait_for(exercise(), 5))


@pytest.mark.parametrize("change", ["forbidden", "foreign-full", "foreign-roster", "foreign-user", "duplicate", "too-many", "bad-version", "migrated", "no-chat"])
def test_basic_unavailable_or_foreign_roster_is_not_fabricated_as_empty(change):
    async def exercise():
        value = basic()
        if change == "forbidden": value.full_chat.participants = tl.ChatParticipantsForbidden(8)
        elif change == "foreign-full": value.full_chat.id = 9
        elif change == "foreign-roster": value.full_chat.participants.chat_id = 9
        elif change == "foreign-user": value.users[0].id = 9
        elif change == "duplicate": value.full_chat.participants.participants.append(value.full_chat.participants.participants[0])
        elif change == "too-many": value.full_chat.participants.participants *= 172
        elif change == "bad-version": value.full_chat.participants.version = True
        elif change == "migrated": value.chats[0].migrated_to = tl.InputChannel(9, 0)
        else: value.chats = []
        owner, client, _ = fixture([value], basic_peer=True)
        with pytest.raises((rpc.Forbidden, rpc.Internal, rpc.NotSupported)): await members.list_members(owner, client, params(chat_id="-8"))
    asyncio.run(asyncio.wait_for(exercise(), 5))


def test_forbidden_basic_error_and_native_permission_error_keep_original_classification():
    async def exercise():
        value = basic(); value.full_chat.participants = tl.ChatParticipantsForbidden(8)
        owner, client, _ = fixture([value], basic_peer=True)
        with pytest.raises(rpc.Forbidden): await TelegramPlugin().member_list(owner, params(chat_id="-8"))
        owner, client, _ = fixture([errors.ChatAdminRequiredError(None)])
        with pytest.raises(rpc.Forbidden): await TelegramPlugin().member_list(owner, params())
    asyncio.run(asyncio.wait_for(exercise(), 5))


def test_unsupported_queries_basic_restrictions_private_chats_and_monoforums_never_claim_empty():
    async def exercise():
        for query in ("", "literal"):
            owner, client, calls = fixture([])
            with pytest.raises(rpc.NotSupported): await members.list_members(owner, client, params(query=query))
            assert not calls and client.get_input_entity.await_count == 0
        for kind in ("banned", "restricted"):
            owner, client, calls = fixture([], basic_peer=True)
            with pytest.raises(rpc.NotSupported): await members.list_members(owner, client, params(chat_id="-8", filter=kind))
            assert not calls
        owner, client, calls = fixture([]); client.get_input_entity.return_value = tl.InputPeerUser(2, 0)
        with pytest.raises(rpc.NotSupported): await members.list_members(owner, client, params(chat_id="2"))
        assert not calls
        owner, client, calls = fixture([], monoforum=True)
        with pytest.raises(rpc.NotSupported): await members.list_members(owner, client, params())
        assert len(calls) == 1
    asyncio.run(asyncio.wait_for(exercise(), 5))


def test_four_actual_held_member_reads_fifth_refusal_and_cancel_release_without_waiting_queue():
    async def exercise():
        owner, client, _ = fixture([]); reached, release = asyncio.Event(), asyncio.Event(); entered = 0
        async def held(request):
            nonlocal entered
            decoded = BinaryReader(bytes(request)).tgread_object()
            if isinstance(decoded, functions.channels.GetChannelsRequest):
                return tl.messages.Chats([tl.Channel(8, "Group", tl.ChatPhotoEmpty(), NOW, megagroup=True)])
            entered += 1
            if entered >= 4: reached.set()
            await release.wait(); return channel()
        client.side_effect = held
        requests = [asyncio.create_task(members.list_members(owner, client, params())) for _ in range(4)]
        await reached.wait()
        with pytest.raises(rpc.Unavailable): await members.list_members(owner, client, params())
        assert entered == 4 and client.get_input_entity.await_count == 4
        requests[0].cancel()
        with pytest.raises(asyncio.CancelledError): await requests[0]
        fifth = asyncio.create_task(members.list_members(owner, client, params()))
        while entered != 5: await asyncio.sleep(0)
        release.set(); await asyncio.gather(*requests[1:], fifth)
        assert owner.data["member_pages"]["active"] == 0
    asyncio.run(asyncio.wait_for(exercise(), 5))


@pytest.mark.parametrize("point", ["lookup", "self", "preflight", "channel", "basic"])
def test_every_actual_await_refuses_original_run_replacement_before_another_read(point):
    async def exercise():
        owner, client, calls = fixture([], basic_peer=point == "basic")
        if point in ("lookup", "self"):
            async def changed(*args, **kwargs):
                owner.data.pop("member_pages")
                return tl.InputPeerChannel(8, 0)
            if point == "lookup": client.get_input_entity.side_effect = changed
            else:
                client.get_input_entity.return_value = tl.InputPeerSelf(); client.get_me.side_effect = changed
        else:
            async def changed(request):
                calls.append(BinaryReader(bytes(request)).tgread_object())
                if point == "channel" and isinstance(request, functions.channels.GetChannelsRequest):
                    return tl.messages.Chats([tl.Channel(8, "Group", tl.ChatPhotoEmpty(), NOW, megagroup=True)])
                owner.data.pop("member_pages")
                return basic() if point == "basic" else channel()
            client.side_effect = changed
        with pytest.raises(rpc.Unavailable):
            await members.list_members(owner, client, params(chat_id="-8" if point == "basic" else CHAT))
        assert len(calls) == (0 if point in ("lookup", "self") else 2 if point == "channel" else 1)
    asyncio.run(asyncio.wait_for(exercise(), 5))


def test_actual_held_reply_cannot_adopt_same_client_after_restart_and_account_state_is_separate():
    async def exercise():
        owner, client, _ = fixture([]); reached, release = asyncio.Event(), asyncio.Event()
        async def held(request):
            if isinstance(request, functions.channels.GetChannelsRequest):
                return tl.messages.Chats([tl.Channel(8, "Group", tl.ChatPhotoEmpty(), NOW, megagroup=True)])
            reached.set(); await release.wait(); return channel()
        client.side_effect = held
        request = asyncio.create_task(members.list_members(owner, client, params()))
        await reached.wait(); old = owner.data.pop("member_pages"); release.set()
        with pytest.raises(rpc.Unavailable): await request
        assert old["active"] == 0
        owner, client, _ = fixture([channel()]); first = await members.list_members(owner, client, params())
        other = SimpleNamespace(data={"client": client}, running=True, state="connected")
        with pytest.raises(rpc.InvalidParams): await members.list_members(other, client, params(cursor=first.next_cursor))
    asyncio.run(asyncio.wait_for(exercise(), 5))


def test_registry_deadline_covers_lookup_and_releases_original_admission(monkeypatch):
    async def exercise():
        monkeypatch.setitem(METHODS, "members.list", replace(METHODS["members.list"], timeout_seconds=0))
        owner, client, calls = fixture([])
        async def held(*args, **kwargs): await asyncio.Future()
        client.get_input_entity.side_effect = held
        with pytest.raises(rpc.RpcTimeout): await TelegramPlugin().member_list(owner, params())
        assert not calls and owner.data["member_pages"]["active"] == 0
    asyncio.run(asyncio.wait_for(exercise(), 5))


def test_64bit_user_identity_large_page_bound_and_whole_result_budget(monkeypatch):
    async def exercise():
        uid = 2**40
        owner, client, calls = fixture([channel([tl.ChannelParticipant(uid, NOW)], [user(uid)])])
        page = await members.list_members(owner, client, params(limit=200))
        assert page.members[0].user.id == str(uid) and calls[-1].limit == 100
        monkeypatch.setattr(members, "MAX_RESULT_BYTES", 1)
        owner, client, _ = fixture([channel()])
        with pytest.raises(rpc.Internal): await members.list_members(owner, client, params())
    asyncio.run(asyncio.wait_for(exercise(), 5))


@pytest.mark.parametrize("limit", [0, 201, True])
def test_invalid_limits_are_rejected_before_native_lookup(limit):
    async def exercise():
        owner, client, calls = fixture([])
        with pytest.raises(rpc.InvalidParams): await members.list_members(owner, client, params(limit=limit))
        assert not calls and client.get_input_entity.await_count == 0
    asyncio.run(asyncio.wait_for(exercise(), 5))
