import asyncio
import copy
import json
from dataclasses import replace
from datetime import datetime
from types import SimpleNamespace
from unittest.mock import AsyncMock

import pytest
from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.registry import METHODS
from contact_hub_sdk.wire import to_wire
from telethon import functions, types as tl
from telethon.extensions import BinaryReader

from stub import NOW
from telegram_plugin import profiles
from telegram_plugin.plugin import TelegramPlugin


def params(user=17):
    return dto.ContactsInfoParams(account_id="a", user_id=str(user))


def envelope(user=17, *, own=False, **full_fields):
    target = tl.User(user, first_name="Sample", last_name="Card", username="sample", phone="19995550000",
                     access_hash=246810, is_self=own, contact=True, premium=True)
    full = tl.UserFull(user, tl.PeerSettings(), tl.PeerNotifySettings(), 2,
                      about="Literal <script> and 😀", profile_photo=tl.PhotoEmpty(9), **full_fields)
    return tl.users.UserFull(full, [], [target])


def fixture(replies, target=17):
    calls = []
    async def respond(request):
        decoded = BinaryReader(bytes(request)).tgread_object()
        calls.append(decoded)
        result = replies.pop(0)
        if isinstance(result, BaseException):
            raise result
        return result
    client = AsyncMock(side_effect=respond)
    client.get_input_entity.return_value = tl.InputPeerUser(target, 246810)
    client.get_me.return_value = tl.User(100, is_self=True, access_hash=13579)
    owner = SimpleNamespace(data={"client": client}, running=True, state="connected", ghost=False)
    return owner, client, calls


@pytest.mark.parametrize("target", [17, 2**40])
def test_exact_native_user_read_preserves_literals_and_64_bit_identity_without_paths(target):
    async def exercise():
        owner, client, calls = fixture([envelope(target)], target=target)
        body = to_wire(await profiles.info(owner, client, params(target)))["profile"]
        assert body["user_id"] == str(target) and body["display_name"] == "Sample Card"
        assert body["bio"] == "Literal <script> and 😀"
        assert body["is_contact"] is True and body["is_premium"] is True and body["is_blocked"] is False
        assert body["common_chats_count"] == 2
        assert not {"avatar_path", "ext", "birthday", "status"}.intersection(body)
        assert "access_hash" not in json.dumps(body) and "profile_photo" not in json.dumps(body)
        assert len(calls) == 1 and isinstance(calls[0], functions.users.GetFullUserRequest)
        assert calls[0].id == tl.InputUser(target, 246810)
        client.get_input_entity.assert_awaited_once_with(tl.PeerUser(target))
    asyncio.run(asyncio.wait_for(exercise(), timeout=5))


def test_own_profile_is_bound_to_actual_self_lookup_not_returned_self_flag_alone():
    async def exercise():
        owner, client, calls = fixture([envelope(100, own=True)])
        value = await profiles.own(owner, client)
        assert value.profile.user_id == "100"
        client.get_me.assert_awaited_once_with()
        assert len(calls) == 1 and isinstance(calls[0].id, tl.InputUserSelf)
        owner, client, _ = fixture([envelope(17, own=True)])
        with pytest.raises(rpc.Internal):
            await profiles.own(owner, client)
        result = envelope(100, own=False)
        owner, client, _ = fixture([result])
        with pytest.raises(rpc.Internal):
            await profiles.own(owner, client)
    asyncio.run(asyncio.wait_for(exercise(), timeout=5))


@pytest.mark.parametrize("value", ["-17", "-1000000000008", "0", "017", "+17", str(2**63), True])
def test_non_user_or_noncanonical_identity_never_reaches_lookup_or_native_read(value):
    async def exercise():
        owner, client, calls = fixture([])
        with pytest.raises(rpc.InvalidParams):
            await profiles.info(owner, client, replace(params(), user_id=value))
        assert not calls and client.get_input_entity.await_count == 0
    asyncio.run(asyncio.wait_for(exercise(), timeout=5))


def test_peer_cache_collision_uses_exact_typed_session_fallback_or_refuses():
    async def exercise():
        owner, client, calls = fixture([envelope()])
        client.get_input_entity.return_value = tl.InputPeerUser(18, 0)
        looked_up = []
        def fallback(peer):
            looked_up.append(peer)
            return tl.InputPeerUser(17, 7)
        client.session = SimpleNamespace(get_input_entity=fallback)
        await profiles.info(owner, client, params())
        assert looked_up == [tl.PeerUser(17)] and calls[0].id == tl.InputUser(17, 7)
        owner, client, calls = fixture([])
        client.get_input_entity.return_value = tl.InputPeerUser(18, 0)
        client.session = SimpleNamespace(get_input_entity=lambda _: tl.InputPeerUser(18, 0))
        with pytest.raises(rpc.NotFound):
            await profiles.info(owner, client, params())
        assert not calls
    asyncio.run(asyncio.wait_for(exercise(), timeout=5))


@pytest.mark.parametrize("kind", ["foreign-full", "foreign-user", "duplicate", "missing", "minimal", "bad-count", "bad-block", "bad-contact"])
def test_full_profile_requires_one_exact_nonminimal_target_and_strict_metadata(kind):
    async def exercise():
        result = envelope()
        if kind == "foreign-full": result.full_user.id = 18
        elif kind == "foreign-user": result.users[0].id = 18
        elif kind == "duplicate": result.users.append(copy.copy(result.users[0]))
        elif kind == "missing": result.users.clear()
        elif kind == "minimal": result.users[0].min = True
        elif kind == "bad-count": result.full_user.common_chats_count = True
        elif kind == "bad-block": result.full_user.blocked = "false"
        elif kind == "bad-contact": result.users[0].contact = 1
        owner, client, _ = fixture([result])
        with pytest.raises(rpc.Internal):
            await profiles.info(owner, client, params())
    asyncio.run(asyncio.wait_for(exercise(), timeout=5))


def test_unavailable_user_and_excessive_selected_data_do_not_return_empty_success():
    async def exercise():
        result = envelope(); result.users = [tl.UserEmpty(17)]
        owner, client, _ = fixture([result])
        with pytest.raises(rpc.NotFound):
            await profiles.info(owner, client, params())
        for kind in ("users", "chats", "text", "result"):
            result = envelope()
            if kind == "users": result.users += [tl.UserEmpty(18)] * 256
            elif kind == "chats": result.chats = [tl.ChatEmpty(1)] * 257
            elif kind == "text": result.full_user.about = "a" * (profiles.MAX_TEXT_BYTES + 1)
            else:
                result.full_user.about = "a" * 24000
                result.users[0].phone = "7" * 24000
                result.users[0].username = "u" * 24000
            owner, client, _ = fixture([result])
            with pytest.raises(rpc.Internal):
                await profiles.info(owner, client, params())
    asyncio.run(asyncio.wait_for(exercise(), timeout=5))


@pytest.mark.parametrize("value,expected", [(tl.Birthday(29, 2), "--02-29"), (tl.Birthday(29, 2, 2024), "2024-02-29"),
    (tl.Birthday(1, 1, 1), "0001-01-01"), (None, None)])
def test_observed_birthdays_preserve_hidden_year(value, expected):
    async def exercise():
        owner, client, _ = fixture([envelope(birthday=value)])
        assert (await profiles.info(owner, client, params())).profile.birthday == expected
    asyncio.run(asyncio.wait_for(exercise(), timeout=5))


@pytest.mark.parametrize("value", [tl.Birthday(29, 2, 2025), tl.Birthday(1, 13), tl.Birthday(0, 1),
    tl.Birthday(1, 1, 0), tl.Birthday(1, 1, 10000), tl.Birthday(True, 1), tl.Birthday(1, 1, True)])
def test_invalid_native_birthdays_are_not_guessed(value):
    async def exercise():
        owner, client, _ = fixture([envelope(birthday=value)])
        with pytest.raises(rpc.Internal):
            await profiles.info(owner, client, params())
    asyncio.run(asyncio.wait_for(exercise(), timeout=5))


@pytest.mark.parametrize("native,expected", [(tl.UserStatusOnline(NOW), "online"), (tl.UserStatusOffline(NOW), "offline"),
    (tl.UserStatusRecently(), "recently"), (tl.UserStatusLastWeek(), "within_week"), (tl.UserStatusLastMonth(), "within_month"),
    (tl.UserStatusEmpty(), None), (None, None)])
def test_presence_uses_observed_native_values_and_does_not_guess_empty_status(native, expected):
    async def exercise():
        result = envelope(); result.users[0].status = native
        owner, client, _ = fixture([result]); status = (await profiles.info(owner, client, params())).profile.status
        assert (status.state if status else None) == expected
        if expected == "online": assert status.until == NOW
        elif expected == "offline": assert status.last_seen_at == NOW
    asyncio.run(asyncio.wait_for(exercise(), timeout=5))


def test_malformed_presence_time_and_missing_actual_self_are_refused():
    async def exercise():
        result = envelope(); result.users[0].status = tl.UserStatusOffline(datetime(2025, 1, 1))
        owner, client, _ = fixture([result])
        with pytest.raises(rpc.Internal): await profiles.info(owner, client, params())
        owner, client, calls = fixture([]); client.get_me.return_value = None
        with pytest.raises(rpc.AuthRequired): await profiles.own(owner, client)
        assert not calls
    asyncio.run(asyncio.wait_for(exercise(), timeout=5))


def test_four_actual_held_reads_bound_admission_and_cancellation_releases_real_work():
    async def exercise():
        owner, client, calls = fixture([])
        reached, release = asyncio.Event(), asyncio.Event(); entered = 0
        async def held(request):
            nonlocal entered
            calls.append(BinaryReader(bytes(request)).tgread_object()); entered += 1
            if entered >= 4: reached.set()
            await release.wait(); return envelope()
        client.side_effect = held
        requests = [asyncio.create_task(profiles.info(owner, client, params())) for _ in range(4)]
        await reached.wait()
        with pytest.raises(rpc.Unavailable): await profiles.own(owner, client)
        assert len(calls) == 4 and client.get_me.await_count == 0
        requests[0].cancel()
        with pytest.raises(asyncio.CancelledError): await requests[0]
        fifth = asyncio.create_task(profiles.info(owner, client, params()))
        while len(calls) < 5: await asyncio.sleep(0)
        release.set(); await asyncio.gather(*requests[1:], fifth)
        assert owner.data["profile_work"]["active"] == 0
    asyncio.run(asyncio.wait_for(exercise(), timeout=5))


@pytest.mark.parametrize("replace_client", [False, True])
def test_old_read_cannot_adopt_restarted_run_even_if_client_and_user_id_are_reused(replace_client):
    async def exercise():
        owner, client, _ = fixture([]); reached, release = asyncio.Event(), asyncio.Event()
        async def held(_): reached.set(); await release.wait(); return envelope()
        client.side_effect = held
        pending = asyncio.create_task(profiles.info(owner, client, params()))
        await reached.wait(); original = owner.data["profile_work"]
        if replace_client: owner.data["client"] = AsyncMock()
        else: owner.data.pop("profile_work")
        release.set()
        with pytest.raises(rpc.Unavailable): await pending
        assert original["active"] == 0
    asyncio.run(asyncio.wait_for(exercise(), timeout=5))


def test_lookup_or_self_await_cannot_continue_after_original_run_is_replaced():
    async def exercise():
        for own in (False, True):
            owner, client, calls = fixture([])
            async def lookup(*args, **kwargs):
                owner.data.pop("profile_work")
                return tl.User(100, is_self=True, access_hash=1) if own else tl.InputPeerUser(17, 0)
            if own: client.get_me.side_effect = lookup
            else: client.get_input_entity.side_effect = lookup
            with pytest.raises(rpc.Unavailable):
                if own: await profiles.own(owner, client)
                else: await profiles.info(owner, client, params())
            assert not calls
    asyncio.run(asyncio.wait_for(exercise(), timeout=5))


@pytest.mark.parametrize("own", [False, True])
def test_whole_method_deadline_covers_initial_lookup_and_releases_admission(monkeypatch, own):
    async def exercise():
        name = "profile.get" if own else "contacts.info"
        monkeypatch.setitem(METHODS, name, replace(METHODS[name], timeout_seconds=0))
        owner, client, calls = fixture([])
        async def held(*args, **kwargs): await asyncio.Future()
        if own: client.get_me.side_effect = held
        else: client.get_input_entity.side_effect = held
        plugin = TelegramPlugin()
        with pytest.raises(rpc.RpcTimeout):
            if own: await plugin.own_profile(owner, dto.ProfileGetParams(account_id="a"))
            else: await plugin.contact_info(owner, params())
        assert not calls and owner.data["profile_work"]["active"] == 0
    asyncio.run(asyncio.wait_for(exercise(), timeout=5))
