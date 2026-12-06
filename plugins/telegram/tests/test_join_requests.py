"""ADR0066 source regressions; execution belongs to the combined Actions gate."""
import asyncio
import copy
import os
import struct
import sys
from dataclasses import replace
from datetime import UTC, datetime, timedelta
from pathlib import Path
from time import monotonic
from types import SimpleNamespace

import pytest
from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.testing import FakeCore, schema_check
from contact_hub_sdk.wire import to_wire
from telethon import errors as tg, types as tl

from group_member_admin_native import USER, MEMBER, admin_rights
from group_metadata_native import FULL, codec
from group_permissions_native import receive
from join_requests_native import JoinRequestsNative, IMPORTERS, EXPORT, HIDE, LINK, importer
from stub import NOW
from telegram_plugin import chat_flags, join_requests as requests, group_member_invite as pairs, permissions_wire as wire
from test_group_member_admin import fixture as admin_fixture
from test_group_metadata import read, title, about


def fixture(kind="supergroup", name="a", plugin=None):
    plugin, account, client, _ = admin_fixture(kind, name, plugin)
    # SDK registration belongs to the class. Negative gate cases mutate only
    # this fixture's map; reusing the same plugin preserves its original map.
    if "_handlers" not in vars(plugin):
        plugin._handlers = dict(plugin._handlers)
    plugin.core_api_version = (1, 7, 0)
    plugin.init_params = replace(plugin.init_params, api_version="1.7.0")
    plugin.capabilities.update(dict.fromkeys(requests.CAPS, True))
    native = JoinRequestsNative(kind)
    account.data["chat_settings_self_key"] = (native.owner, native.owner_hash)
    client.side_effect, client.get_me.side_effect, client.get_input_entity.side_effect = native.__call__, native.me, native.resolve
    return plugin, account, client, native


async def page(plugin, account, native, *, limit=32, cursor=None):
    return await plugin.join_requests_list(account, dto.JoinRequestsListParams(account_id=account.id,
        chat_id=native.chat_id, limit=limit, cursor=cursor))


async def preview(plugin, account, native):
    return await plugin.join_requests_preview_answer(account, dto.JoinRequestsPreviewAnswerParams(account_id=account.id,
        chat_id=native.chat_id, user_id="17"))


async def answer(plugin, account, native, approve=True):
    return await plugin.join_requests_answer(account, dto.JoinRequestsAnswerParams(account_id=account.id,
        chat_id=native.chat_id, user_id="17", approve=approve))


def writes(native):
    return [request for request in native.calls if type(request) is HIDE]


def unknown(error):
    assert error.data.get("outcome") == "unknown" and error.data.get("retry_safe") is False


def test_fixture_gate_mutations_are_isolated_from_other_instances_and_class():
    first, _, _, _ = fixture()
    second, _, _, _ = fixture()
    cls = type(first)
    registered, declared = dict(cls._handlers), copy.deepcopy(cls.capabilities)
    second_handlers, second_caps = dict(second._handlers), copy.deepcopy(second.capabilities)
    original_map = first._handlers
    assert first._handlers is not second._handlers and first._handlers is not cls._handlers
    assert first.capabilities is not second.capabilities and first.capabilities is not cls.capabilities
    first._handlers[requests.LIST] = "member_preview_admin"
    first._handlers[requests.METHOD] = "member_ban"
    first.capabilities[requests.CAPS[1]] = False
    assert not requests.version_supported(first) and requests.version_supported(second)
    assert second._handlers == second_handlers and second.capabilities == second_caps
    assert cls._handlers == registered and cls.capabilities == declared
    reused, _, _, _ = fixture(name="reused", plugin=first)
    assert reused is first and reused._handlers is original_map
    assert not requests.version_supported(reused)
    fresh, _, _, _ = fixture()
    assert fresh._handlers == registered and requests.version_supported(fresh)


@pytest.mark.parametrize("approve", [True, False])
@pytest.mark.parametrize("combined", [True, False])
@pytest.mark.parametrize("kind", ["supergroup", "forum"])
@pytest.mark.parametrize("actor", ["creator", "invite-admin"])
def test_one_pinned_raw_hide_flag_empty_ack_and_genuinely_new_complete_readback(approve, combined, kind, actor):
    async def run():
        plugin, account, client, native = fixture(kind)
        native.combined = combined
        if actor == "invite-admin":
            native.entity.creator, native.self_kind = False, "admin"
            native.self_rights = admin_rights(1 << wire.ADMIN_FIELDS["invite_users"])
            native.entity.admin_rights = native.self_rights
        plugin.capabilities["chat.get"] = plugin.capabilities["contacts.list"] = False
        original = (bytes(native.entity), bytes(native.full), bytes(native.user), bytes(native.user_full))
        view = await preview(plugin, account, native)
        assert view.state == "pending" and view.can_approve and view.can_decline
        assert view.user_label == "Chosen Member" and native.user.contact is False
        assert view.requested_at == NOW and "https://example.invalid" in view.about
        assert native.export_reads == 1 and len([row for row in native.calls if type(row) is IMPORTERS]) == 5
        assert await answer(plugin, account, native, approve) == {}
        raw, = native.raw_hide
        assert struct.unpack_from("<II", raw) == (0x7fe7e815, int(approve))
        request, = writes(native)
        assert request.peer == tl.InputPeerChannel(8, 1) and request.user_id == tl.InputUser(17, 77)
        assert request.approved is approve
        assert native.export_reads == 3 and native.target_reads == 3 and native.self_reads == 3
        assert len([row for row in native.calls if type(row) is IMPORTERS]) == (14 if approve else 13)
        assert (bytes(native.entity), bytes(native.full), bytes(native.user), bytes(native.user_full)) == original
        assert all(type(row) in (*FULL, USER, MEMBER, IMPORTERS, EXPORT, HIDE) for row in native.calls)
        assert all(not call.kwargs.get("input_peer") for call in client.get_me.await_args_list)
        assert account.data["chat_settings_work"][requests.FAMILY] is None
        account.conversations_upsert.assert_not_awaited()
        with pytest.raises(rpc.Unavailable): await answer(plugin, account, native, approve)
        assert len(writes(native)) == 1
    asyncio.run(asyncio.wait_for(run(), 5))


def test_pinned_true_flags_use_literal_false_and_coupled_native_fields():
    # The pinned true-flag serializer treats numeric zero as PRESENT. Native
    # validation must not mistake it for literal False. Decline uses None.
    raw = tl.InputPeerChannel(8, 1)
    for value, expected in ((None, 0), (False, 0), (0, 1), (True, 1)):
        body = bytes(HIDE(peer=raw, user_id=tl.InputUser(17, 77), approved=value))
        assert struct.unpack_from("<I", body, 4)[0] == expected
    # ChannelParticipantAdmin's is_self and inviter_id share flags.1; exercise
    # received valid pairs in the authority fixtures, never an impossible body.
    row = codec(tl.ChannelParticipantAdmin(100, 99, NOW, admin_rights(), is_self=True, inviter_id=99))
    assert row.is_self is True and row.inviter_id == 99
    # User.bot and bot_info_version share flags.14 in the same pinned source.
    bot = codec(tl.User(17, access_hash=77, first_name="Bot", bot=True, bot_info_version=1))
    assert bot.bot is True and bot.bot_info_version == 1


@pytest.mark.parametrize("count", [1, 31, 32, 33, 64])
def test_readonly_real_date_and_inputuser_paging_short_pages_and_only_empty_tail(count):
    async def run():
        plugin, account, _, native = fixture()
        native.fill(count)
        result, seen, pages = await page(plugin, account, native), [], 1
        while result.requests:
            assert result.next_cursor and len(result.requests) <= 32
            before = len(native.calls)
            seen.extend(row.user.id for row in result.requests)
            token = result.next_cursor
            result = await page(plugin, account, native, cursor=token)
            assert len(native.calls) > before
            pages += 1
            before = len(native.calls)
            with pytest.raises(rpc.PluginError): await page(plugin, account, native, cursor=token)
            assert len(native.calls) == before
        assert result.next_cursor is None and seen == [str(17 + index) for index in range(count)]
        assert pages == (count + 31) // 32 + 1 and native.target_reads == 0
        assert not any(type(row) in (USER, EXPORT, HIDE) for row in native.calls)
        with pytest.raises(rpc.Unavailable): await answer(plugin, account, native)
    asyncio.run(asyncio.wait_for(run(), 5))


def test_list_projection_is_frozen_contact_safe_and_not_pair_authority():
    async def run():
        plugin, account, _, native = fixture()
        native.user.phone = "+15550001111"
        native.user.status = tl.UserStatusOnline(NOW + timedelta(seconds=60))
        view = to_wire(await page(plugin, account, native))
        row, = view["requests"]
        assert set(row) == {"user", "requested_at", "about"}
        assert row["requested_at"] == "2025-01-01T00:00:00.000Z"
        assert row["user"] == {"id": "17", "display_name": "Chosen Member", "first_name": "Chosen",
            "last_name": "Member", "username": "chosen", "is_bot": False, "is_deleted": False}
        assert set(row["user"]).isdisjoint({"phone", "status", "bio", "avatar_path", "ext"})
        with pytest.raises(rpc.Unavailable): await answer(plugin, account, native)
        assert not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("field,value", [("bot", True), ("deleted", True), ("min", True), ("first_name", ""), ("id", 100)])
def test_unsupported_rows_are_not_selectable(field, value):
    async def run():
        plugin, account, _, native = fixture()
        if field == "id":
            native.user = await native.me()
            native.pending[0].user_id = 100
            native.extra_users[100] = native.user
        else:
            setattr(native.user, field, value)
            if field == "bot": native.user.bot_info_version = 1
            if field == "first_name": native.user.last_name = ""
        row, = (await page(plugin, account, native)).requests
        assert row.user.display_name is None
        assert not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("defect", ["foreign", "replay", "limit", "expiry", "self", "hash", "caps", "methods", "nonprogress", "failed-tail"])
def test_original_cursor_scope_oneuse_expiry_and_failed_tail_never_fake_exhaustion(defect):
    async def run():
        plugin, account, _, native = fixture()
        result = await page(plugin, account, native)
        token, before = result.next_cursor, len(native.calls)
        if defect == "foreign": token = "x" * 43
        elif defect == "replay": await page(plugin, account, native, cursor=token); before = len(native.calls)
        elif defect == "expiry": account.data["chat_settings_work"][requests.FAMILY]["expires"] = 0
        elif defect == "self": native.owner_hash = 9
        elif defect == "hash": native.peer.access_hash = 2
        elif defect == "caps": plugin.capabilities["join_requests.preview"] = False
        elif defect == "methods": plugin._handlers[requests.LIST] = "member_preview_admin"
        elif defect == "nonprogress":
            async def repeated(result, request):
                return await receive(bytes(tl.messages.ChatInviteImporters(1, [importer()], [native.user])), request)
            native.import_hook = repeated
        elif defect == "failed-tail":
            async def denied(result, request): raise OSError()
            native.import_hook = denied
        with pytest.raises(rpc.PluginError):
            await page(plugin, account, native, limit=31 if defect == "limit" else 32, cursor=token)
        if defect in ("foreign", "replay", "limit", "expiry", "caps", "methods"):
            assert len(native.calls) == before
        assert not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("count", [0, 1, 64, 83, 84, 256, 257])
def test_fill_ordinary_requesters_exclude_owner_with_distinct_ids_coherent_hashes_and_dates(count):
    native = JoinRequestsNative()
    native.fill(257)
    native.fill(count)
    ids = [row.user_id for row in native.pending]
    expected = [uid for uid in range(17, 18 + count) if uid != native.owner][:count]
    assert ids == expected and len(ids) == len(set(ids)) == count
    assert native.owner not in ids and set(native.extra_users) == set(ids) - {17}
    assert len(native.link_pending) == count
    for index, (row, linked) in enumerate(zip(native.pending, native.link_pending)):
        user = codec(native.user if row.user_id == 17 else native.extra_users[row.user_id])
        assert user.id == row.user_id and user.access_hash == (77 if row.user_id == 17 else 1000 + row.user_id)
        assert user.is_self is False and user.bot is False and user.deleted is False and user.min is False
        assert user.first_name and row.date == NOW - timedelta(seconds=index)
        assert row.requested is True and row.via_chatlist is False and row.approved_by is None
        assert bytes(linked) == bytes(row) and linked is not row


@pytest.mark.parametrize("count", [256, 257])
def test_traversal256_ninecalls_eight_nonempty_pages_and_real_empty_tail(count):
    async def run():
        plugin, account, _, native = fixture()
        native.fill(count)
        received, seen, cursor = [], [], None
        async def record(result, request):
            received.append(len(result.importers))
            return result
        native.import_hook = record
        for _ in range(8):
            result = await page(plugin, account, native, cursor=cursor)
            assert len(result.requests) == 32 and result.next_cursor
            seen.extend(row.user.id for row in result.requests)
            cursor = result.next_cursor
        assert seen == [str(row.user_id) for row in native.pending[:256]]
        if count == 256:
            tail = await page(plugin, account, native, cursor=cursor)
            assert tail.requests == [] and tail.next_cursor is None
        else:
            with pytest.raises(rpc.Unavailable, match="exceeds its supported bound"):
                await page(plugin, account, native, cursor=cursor)
        calls = [row for row in native.calls if type(row) is IMPORTERS]
        assert len(calls) == 9 and received == [32] * 8 + [count - 256] and not writes(native)
        assert all(row.limit == 32 for row in calls) and native.page_size == 32
        assert type(calls[0].offset_user) is tl.InputUserEmpty and calls[0].offset_date.timestamp() == 0
        for index, call in enumerate(calls[1:], 1):
            anchor = native.pending[index * 32 - 1]
            assert call.offset_date == anchor.date
            assert call.offset_user == tl.InputUser(anchor.user_id, native.extra_users[anchor.user_id].access_hash)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("defect", ["count-bool", "count-negative", "count-overflow", "count-short", "rows-overlimit", "duplicate", "foreign-user", "missing-user",
    "not-pending", "pending-zero", "date-naive", "date-fraction", "date-negative", "date-overflow", "id-bool", "hash-zero", "hash-bool", "about-number", "oversize", "wrong-result"])
def test_raw_importer_malformed_foreign_envelopes_fail_without_partial_projections(defect):
    async def run():
        plugin, account, _, native = fixture()
        async def changed(result, request):
            if defect == "wrong-result": return {}
            if defect.startswith("count-"):
                result.count = {"count-bool": True, "count-negative": -1, "count-overflow": 2**31, "count-short": 0}[defect]
            elif defect == "rows-overlimit": result.importers *= 33
            elif defect == "duplicate": result.importers *= 2
            elif defect == "foreign-user": result.users.append(codec(tl.User(19, access_hash=90, first_name="Foreign")))
            elif defect == "missing-user": result.users = []
            elif defect == "not-pending": result.importers[0].requested = False
            elif defect == "pending-zero": result.importers[0].requested = 0
            elif defect == "date-naive": result.importers[0].date = NOW.replace(tzinfo=None)
            elif defect == "date-fraction": result.importers[0].date = NOW.replace(microsecond=1)
            elif defect == "date-negative": result.importers[0].date = datetime(1969, 1, 1, tzinfo=UTC)
            elif defect == "date-overflow": result.importers[0].date = datetime(2040, 1, 1, tzinfo=UTC)
            elif defect == "id-bool": result.importers[0].user_id = True
            elif defect == "hash-zero": result.users[0].access_hash = 0
            elif defect == "hash-bool": result.users[0].access_hash = True
            elif defect == "about-number": result.importers[0].about = 7
            else: result.importers[0].about = "x" * (32 * 1024 + 1)
            return result
        native.import_hook = changed
        with pytest.raises(rpc.PluginError): await page(plugin, account, native)
        assert not writes(native) and account.data["chat_settings_work"][requests.FAMILY] is None
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("about", [None, ""])
def test_absent_and_empty_request_bio_are_preserved_and_are_distinct_incarnations(about):
    async def run():
        plugin, account, _, native = fixture()
        native.pending[0].about = native.link_pending[0].about = about
        view = await preview(plugin, account, native)
        assert view.about is about and view.can_approve
        native.pending[0].about = native.link_pending[0].about = "" if about is None else None
        with pytest.raises(rpc.PluginError): await answer(plugin, account, native)
        assert not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("defect", ["public", "linked", "community", "mono", "giga", "broadcast", "basic", "migrated", "subscription", "blocked", "bot", "deleted", "min", "self", "no-label",
    "target-member", "target-admin", "target-banned", "target-restricted", "target-rank", "no-authority", "self-role-mismatch", "no-invite-right", "self-banned",
    "self-copied", "group-copied", "self-unknown-mask", "default-unknown-mask", "foreign-owner", "temporary", "not-gated", "revoked", "expire", "usage-limit", "pricing", "subscription-expired",
    "missing-source", "wrong-link-request", "pending-date", "pending-about", "via-chatlist", "approved-pending", "historical-joined", "oversize-queue", "unstable-count", "no-empty-tail"])
def test_supported_group_actor_user_source_and_exhaustive_request_subset_is_exact(defect):
    async def run():
        plugin, account, _, native = fixture("basicGroup" if defect == "basic" else "supergroup")
        if defect == "public": native.entity.username = "public_fixture"
        elif defect == "linked": native.full.linked_chat_id, native.entity.has_link = 9, True
        elif defect == "community": native.entity.linked_community_id = 9
        elif defect == "mono": native.entity.monoforum = True
        elif defect == "giga": native.entity.gigagroup = True
        elif defect == "broadcast": native.entity.megagroup, native.entity.broadcast = False, True
        elif defect == "migrated": native.full.migrated_from_chat_id, native.full.migrated_from_max_id = 9, 1
        elif defect == "subscription": native.entity.subscription_until_date = NOW
        elif defect == "blocked": native.user_full.blocked = True
        elif defect in ("bot", "deleted", "min"):
            setattr(native.user, defect, True)
            if defect == "bot": native.user.bot_info_version = 1
        elif defect == "self": native.user.is_self = True
        elif defect == "no-label": native.user.first_name = native.user.last_name = ""
        elif defect.startswith("target-"):
            native.role = defect[7:] if defect != "target-rank" else "member"
            if defect == "target-rank": native.rank = "Rank"
        elif defect == "no-authority": native.entity.creator, native.self_kind = False, "member"
        elif defect == "self-role-mismatch": native.entity.creator = False
        elif defect == "no-invite-right":
            native.entity.creator, native.self_kind = False, "admin"
            native.self_rights = admin_rights(1 << wire.ADMIN_FIELDS["change_info"])
            native.entity.admin_rights = native.self_rights
        elif defect == "self-banned": native.entity.banned_rights = codec(tl.ChatBannedRights(NOW))
        elif defect in ("self-copied", "group-copied", "self-unknown-mask"):
            if defect == "self-copied":
                async def copied(result, own):
                    if own: result.participant.admin_rights = copy.deepcopy(result.participant.admin_rights)
                    return result
                native.member_hook = copied
            elif defect == "group-copied":
                native.entity.admin_rights = native.self_rights
                async def copied(result):
                    result.chats[0].admin_rights = copy.deepcopy(result.chats[0].admin_rights)
                    return result
                native.full_hook = copied
            else: native.self_raw_mask = wire.ADMIN_MASK | (1 << 8)
        elif defect == "default-unknown-mask":
            from group_permissions_native import rights
            async def unknown_default(result):
                result.chats[0].default_banned_rights = rights(1 << 31)
                return result
            native.full_hook = unknown_default
        elif defect == "foreign-owner": native.full.exported_invite.admin_id = 99
        elif defect == "temporary": native.full.exported_invite.permanent = False
        elif defect == "not-gated": native.full.exported_invite.request_needed = False
        elif defect == "revoked": native.full.exported_invite.revoked = True
        elif defect == "expire": native.full.exported_invite.expire_date = NOW + timedelta(days=1)
        elif defect == "usage-limit": native.full.exported_invite.usage_limit = 5
        elif defect == "pricing": native.full.exported_invite.subscription_pricing = tl.StarsSubscriptionPricing(60, 1)
        elif defect == "subscription-expired": native.full.exported_invite.subscription_expired = 0
        elif defect == "missing-source": native.full.exported_invite = None
        elif defect == "wrong-link-request": native.link_pending = []
        elif defect == "pending-date": native.link_pending[0].date += timedelta(seconds=1)
        elif defect == "pending-about": native.link_pending[0].about = "different"
        elif defect == "via-chatlist": native.pending[0].via_chatlist = native.link_pending[0].via_chatlist = True
        elif defect == "approved-pending": native.pending[0].approved_by = native.link_pending[0].approved_by = 100
        elif defect == "historical-joined": native.joined = [importer(pending=False, about=None, approved_by=100)]
        elif defect == "oversize-queue": native.fill(65)
        elif defect == "unstable-count":
            async def changed(result, request):
                if type(request.offset_user) is not tl.InputUserEmpty: result.count += 1
                return result
            native.import_hook = changed
        elif defect == "no-empty-tail": native.fill(3); native.page_size = 1
        try:
            view = await preview(plugin, account, native)
            assert not view.can_approve and not view.can_decline
        except rpc.PluginError:
            pass  # Failed/malformed reads are errors, never synthetic absence.
        with pytest.raises(rpc.PluginError): await answer(plugin, account, native)
        assert not writes(native) and account.data["chat_settings_work"][requests.FAMILY] is None
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("defect", ["date", "about", "hash", "label", "contact", "blocked", "member", "title", "description", "defaults", "ttl", "slow", "invite", "source-title", "source-start", "self-role"])
def test_complete_preflight_preservation_refuses_drift_before_one_possible_attempt(defect):
    async def run():
        plugin, account, _, native = fixture()
        assert (await preview(plugin, account, native)).can_approve
        if defect == "date": native.pending[0].date = native.link_pending[0].date = NOW + timedelta(seconds=1)
        elif defect == "about": native.pending[0].about = native.link_pending[0].about = "changed"
        elif defect == "hash": native.user.access_hash = 78
        elif defect == "label": native.user.first_name = "Changed"
        elif defect == "contact": native.user.contact = True
        elif defect == "blocked": native.user_full.blocked = True
        elif defect == "member": native.role = "member"
        elif defect == "title": native.entity.title = "Changed"
        elif defect == "description": native.full.about = "Changed"
        elif defect == "defaults": native.entity.default_banned_rights = codec(tl.ChatBannedRights(datetime(1970, 1, 1, tzinfo=UTC), invite_users=True))
        elif defect == "ttl": native.full.ttl_period = 60
        elif defect == "slow": native.full.slowmode_seconds, native.entity.slowmode_enabled = 5, True
        elif defect == "invite": native.full.exported_invite.link = "https://t.me/+Changed"
        elif defect == "source-title": native.full.exported_invite.title = "Changed"
        elif defect == "source-start": native.full.exported_invite.start_date = NOW
        else: native.self_rights = admin_rights(1 << wire.ADMIN_FIELDS["invite_users"])
        with pytest.raises(rpc.PluginError): await answer(plugin, account, native)
        assert not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("approve", [True, False])
@pytest.mark.parametrize("defect", ["bool", "dict", "short", "too-long", "seq", "date", "duplicate", "foreign-actor", "foreign-channel", "foreign-user", "wrong-target-state", "settings", "foreign-aux", "missing-ack"])
def test_possible_dispatch_bad_or_contradictory_ack_is_permanent_nonretry_unknown(approve, defect):
    async def run():
        plugin, account, _, native = fixture()
        await preview(plugin, account, native)
        def changed(reply):
            if defect == "bool": return True
            if defect == "dict": return {}
            if defect == "short": return tl.UpdateShort(tl.UpdateChannel(8), NOW)
            if defect == "too-long": return tl.UpdatesTooLong()
            if defect == "missing-ack": raise OSError()
            if defect == "seq": reply.seq = True
            elif defect == "date": reply.date = NOW.replace(tzinfo=None)
            elif defect == "foreign-aux": reply.users = [codec(tl.User(19, access_hash=90, first_name="Foreign"))]
            elif defect == "settings": reply.updates = [tl.UpdateChannel(8)]
            else:
                chosen = 19 if defect == "foreign-user" else 17
                event = codec(tl.UpdateChannelParticipant(8, NOW, 99 if defect == "foreign-actor" else 100,
                    chosen, 1, prev_participant=tl.ChannelParticipantLeft(tl.PeerUser(chosen)),
                    new_participant=tl.ChannelParticipant(chosen, NOW) if defect != "wrong-target-state" else tl.ChannelParticipantLeft(tl.PeerUser(chosen))))
                if defect == "foreign-channel": event.channel_id = 9
                reply.updates = [event] * (2 if defect == "duplicate" else 1)
            return reply
        native.reply_hook = changed
        with pytest.raises(rpc.PluginError) as caught: await answer(plugin, account, native, approve)
        unknown(caught.value)
        with pytest.raises(rpc.Unavailable): await answer(plugin, account, native, approve)
        assert len(writes(native)) == 1 and account.data["chat_settings_work"][requests.FAMILY] is None
    asyncio.run(asyncio.wait_for(run(), 5))


def test_approval_optional_target_transition_is_supported_but_never_required():
    async def run():
        plugin, account, _, native = fixture()
        native.target_event = True
        assert (await preview(plugin, account, native)).can_approve
        assert await answer(plugin, account, native) == {}
        assert len(writes(native)) == 1
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("approve", [True, False])
@pytest.mark.parametrize("defect", ["pending", "link-pending", "joined-other-admin", "ordinary-invite", "joined-bio", "joined-chatlist", "banned", "rank", "hash", "link", "label", "permission", "failed-read", "malformed-read"])
def test_valid_empty_ack_always_requires_fresh_bounded_poststates_and_preservation(approve, defect):
    async def run():
        plugin, account, _, native = fixture()
        await preview(plugin, account, native)
        def changed(current):
            if defect == "pending": current.pending.append(importer())
            elif defect == "link-pending": current.link_pending.append(importer())
            elif defect == "joined-other-admin": current.joined = [importer(pending=False, about=None, approved_by=99)]
            elif defect == "ordinary-invite": current.role, current.joined = "member", []
            elif defect == "joined-bio": current.joined = [importer(pending=False, about="", approved_by=100)]
            elif defect == "joined-chatlist":
                current.joined = [importer(pending=False, about=None, approved_by=100)]
                current.joined[0].via_chatlist = True
            elif defect == "banned": current.role = "banned"
            elif defect == "rank": current.role, current.rank = "member", "Rank"
            elif defect == "hash": current.user.access_hash = 78
            elif defect == "link": current.full.exported_invite.title = "Changed"
            elif defect == "label": current.user.first_name = "Changed"
            elif defect == "permission": current.entity.creator, current.self_kind = False, "member"
            elif defect == "failed-read":
                async def denied(result, request): raise OSError()
                current.import_hook = denied
            else:
                async def malformed(result, request): result.count = True; return result
                current.import_hook = malformed
        native.after_write = changed
        with pytest.raises(rpc.PluginError) as caught: await answer(plugin, account, native, approve)
        unknown(caught.value)
        assert len(writes(native)) == 1
        # No later observation can upgrade or replay this consumed proof.
        with pytest.raises(rpc.Unavailable): await answer(plugin, account, native, approve)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("approve", [True, False])
def test_definite_exact_mutation_denials_are_refusals_not_already_state_success(approve):
    async def run():
        for error in (tg.ChatAdminRequiredError, tg.UserAlreadyParticipantError, tg.HideRequesterMissingError, rpc.Forbidden, OSError):
            plugin, account, _, native = fixture()
            await preview(plugin, account, native)
            native.reject = error if issubclass(error, tg.RPCError) else error()
            with pytest.raises(rpc.PluginError) as caught: await answer(plugin, account, native, approve)
            if issubclass(error, tg.RPCError):
                assert caught.value.code == "FORBIDDEN" and not caught.value.data.get("outcome")
            else: unknown(caught.value)
            assert len(writes(native)) == 1
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("absence", ["exact-error", "foreign-error", "generic-error", "left"])
def test_target_absence_requires_genuine_exact_request_or_exact_left(absence):
    async def run():
        plugin, account, _, native = fixture()
        native.absence_error = absence == "exact-error"
        if absence in ("foreign-error", "generic-error"):
            async def missing(result, own):
                if not own:
                    if absence == "foreign-error": raise tg.UserNotParticipantError(object())
                    raise rpc.NotFound()
                return result
            native.member_hook = missing
            with pytest.raises(rpc.PluginError): await preview(plugin, account, native)
        else:
            assert (await preview(plugin, account, native)).can_decline
            # Two supported absence observations need not keep one constructor.
            native.after_write = lambda current: setattr(current, "absence_error", not current.absence_error)
            assert await answer(plugin, account, native, False) == {}
        assert len(writes(native)) == int(absence in ("exact-error", "left"))
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("version", [None, "1.6.0", "2.7.0", "1.07.0"])
def test_actual_initialize_and_both_literal_boolean_capabilities_gate_all_three_methods(version):
    async def run():
        plugin, account, _, native = fixture()
        plugin.init_params = None if version is None else replace(plugin.init_params, api_version=version)
        for operation in (page, preview, answer):
            with pytest.raises(rpc.NotSupported): await operation(plugin, account, native)
        assert not native.calls
        for key in requests.CAPS:
            for invalid in (False, None, {}, 1, 0):
                plugin, account, _, native = fixture()
                plugin.capabilities[key] = invalid
                for operation in (page, preview, answer):
                    with pytest.raises(rpc.NotSupported): await operation(plugin, account, native)
                assert not native.calls
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("method", requests.OPERATIONS)
def test_all_three_actual_registered_implementations_are_required(method):
    async def run():
        plugin, account, _, native = fixture()
        plugin._handlers = {key: value for key, value in plugin._handlers.items() if key != method}
        for operation in (page, preview, answer):
            with pytest.raises(rpc.NotSupported): await operation(plugin, account, native)
        assert not native.calls
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("limit", [None, True, False, 0, 33, -1, 1.0, "32"])
def test_list_limit_is_raw_strict_integer1to32(limit):
    async def run():
        plugin, account, _, native = fixture()
        with pytest.raises(rpc.InvalidParams): await page(plugin, account, native, limit=limit)
        assert not native.calls
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("approve", [None, 0, 1, "true", [], {}])
def test_answer_requires_literal_boolean_and_never_implicitly_issues_a_preview(approve):
    async def run():
        plugin, account, _, native = fixture()
        with pytest.raises(rpc.InvalidParams): await answer(plugin, account, native, approve)
        with pytest.raises(rpc.Unavailable): await answer(plugin, account, native)
        assert not native.calls
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("operation", ["read", "failed-read", "flags", "ttl", "title", "about", "slow", "link", "permissions", "contacts", "failed-contacts",
    "invite-preview", "invite-write", "ban-preview", "ban-write", "admin-preview", "admin-write", "requests-list", "requests-preview", "requests-answer", "failed-requests"])
def test_every_shared_admission_invalidates_eighth_pair_even_on_failure(operation):
    async def run():
        plugin, account, client, native = fixture()
        await preview(plugin, account, native)
        old = account.data["chat_settings_work"][requests.FAMILY]
        try:
            if operation in ("read", "failed-read"):
                if operation == "failed-read":
                    async def failed(value): raise OSError()
                    native.full_hook = failed
                await read(plugin, account, native)
            elif operation == "flags": await plugin.chats_set_flags(account, dto.ChatsSetFlagsParams(account_id="a", chat_id=native.chat_id, pinned=True))
            elif operation == "ttl": await plugin.chats_set_auto_delete(account, dto.ChatsSetAutoDeleteParams(account_id="a", chat_id=native.chat_id, seconds=60))
            elif operation == "title": await title(plugin, account, native)
            elif operation == "about": await about(plugin, account, native)
            elif operation == "slow": await plugin.group_set_slow_mode(account, dto.GroupSetSlowModeParams(account_id="a", chat_id=native.chat_id, seconds=5))
            elif operation == "link": await plugin.group_invite_link(account, dto.GroupInviteLinkParams(account_id="a", chat_id=native.chat_id))
            elif operation == "permissions": await plugin.group_set_permissions(account, dto.GroupSetPermissionsParams(account_id="a", chat_id=native.chat_id, permissions={"invite_users": False}))
            elif operation in ("contacts", "failed-contacts"):
                async def contacts(request):
                    if operation == "failed-contacts": raise OSError()
                    return codec(tl.contacts.Contacts([], 0, []))
                client.side_effect = contacts
                await plugin.contacts_list(account, dto.AccountParams(account_id="a"))
            elif operation == "invite-preview": await plugin.member_preview_invite(account, dto.MembersPreviewInviteParams(account_id="a", chat_id=native.chat_id, user_id="17"))
            elif operation == "invite-write": await plugin.member_invite(account, dto.MembersInviteParams(account_id="a", chat_id=native.chat_id, user_ids=["17"]))
            elif operation == "ban-preview": await plugin.member_preview_ban(account, dto.MembersPreviewBanParams(account_id="a", chat_id=native.chat_id, user_id="17"))
            elif operation == "ban-write": await plugin.member_ban(account, dto.MembersBanParams(account_id="a", chat_id=native.chat_id, user_id="17", banned=True))
            elif operation == "admin-preview": await plugin.member_preview_admin(account, dto.MembersPreviewAdminParams(account_id="a", chat_id=native.chat_id, user_id="17"))
            elif operation == "admin-write": await plugin.member_set_admin(account, dto.MembersSetAdminParams(account_id="a", chat_id=native.chat_id, user_id="17", admin=False))
            elif operation == "requests-list": await page(plugin, account, native)
            elif operation == "requests-preview": await preview(plugin, account, native)
            elif operation == "requests-answer": await answer(plugin, account, native)
            else:
                async def failed(result, request): raise OSError()
                native.import_hook = failed
                await page(plugin, account, native)
        except rpc.PluginError:
            pass
        assert account.data["chat_settings_work"][requests.FAMILY] is not old
        assert len(writes(native)) == int(operation == "requests-answer")
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("operation", ["list", "preview", "answer", "failed"])
def test_new_admissions_revoke_all_seven_siblings_and_invite_choices(operation):
    async def run():
        plugin, account, _, native = fixture()
        await preview(plugin, account, native)
        work = account.data["chat_settings_work"]
        for key in pairs.FAMILIES:
            if key != requests.FAMILY: work[key] = {"expires": monotonic() + 60}
        if operation == "failed":
            async def fail(result): raise OSError()
            native.full_hook = fail
            with pytest.raises(rpc.PluginError): await preview(plugin, account, native)
        elif operation == "list": await page(plugin, account, native)
        elif operation == "preview": await preview(plugin, account, native)
        else: assert await answer(plugin, account, native) == {}
        assert all(work[key] is None for key in pairs.FAMILIES if key != requests.FAMILY)
    asyncio.run(asyncio.wait_for(run(), 5))


def test_twelve_families_combined64_includes_cursors_pairs_and_invite_choices_without_eviction():
    async def run():
        plugin, account, _, native = fixture()
        assert len(pairs.FAMILIES) == 16 and "folder_rules_view" in pairs.FAMILIES and "pinned_order_view" in pairs.FAMILIES and "chat_leave_view" in pairs.FAMILIES and "clear_view" in pairs.FAMILIES and requests.FAMILY in pairs.FAMILIES
        held = []
        for index in range(63):
            view = {"expires": monotonic() + 60}
            held.append(view)
            plugin.accounts[f"held-{index}"] = SimpleNamespace(id=f"held-{index}", data={"chat_settings_work": {pairs.FAMILIES[index % len(pairs.FAMILIES)]: view}})
        first = await page(plugin, account, native)
        assert first.next_cursor and pairs.proof_count(plugin) == 64
        original = account.data["chat_settings_work"][requests.FAMILY]
        # Consume this exact original cursor before sibling invalidation; the
        # genuine empty tail needs no replacement context even at full capacity.
        assert not (await page(plugin, account, native, cursor=first.next_cursor)).requests
        assert (await preview(plugin, account, native)).can_approve and pairs.proof_count(plugin) == 64
        plugin, other, _, second = fixture(name="overflow", plugin=plugin)
        view = await preview(plugin, other, second)
        assert view.state == "pending" and not view.can_approve and not view.can_decline
        with pytest.raises(rpc.Unavailable): await page(plugin, other, second)
        assert pairs.proof_count(plugin) == 64
        assert all(plugin.accounts[f"held-{index}"].data["chat_settings_work"][pairs.FAMILIES[index % len(pairs.FAMILIES)]] is held[index] for index in range(63))
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("stage", ["list", "preview", "preflight", "dispatch"])
def test_lost_caller_retains_actual_slot_lane_sync_lock_and_stop_drain(stage):
    async def run():
        plugin, account, _, native = fixture()
        if stage in ("preflight", "dispatch"): await preview(plugin, account, native)
        entered, release = asyncio.Event(), asyncio.Event()
        async def hold(request):
            if type(request) is (HIDE if stage == "dispatch" else IMPORTERS if stage == "list" else USER):
                entered.set(); await release.wait()
        native.request_hook = hold
        operation = page if stage == "list" else preview if stage == "preview" else answer
        task = asyncio.create_task(operation(plugin, account, native))
        await entered.wait(); task.cancel()
        with pytest.raises(rpc.PluginError) as caught: await task
        if stage == "dispatch": unknown(caught.value)
        assert plugin._chat_settings_pool["accounts"] == {"a"} and account.data["sync_lock"].locked()
        with pytest.raises(rpc.Unavailable): await page(plugin, account, native)
        draining = asyncio.create_task(chat_flags.drain(account)); await asyncio.sleep(0)
        assert not draining.done()
        chat_flags.invalidate(account)  # Stop revokes original work, never adopts a new run.
        release.set(); await draining; await asyncio.sleep(0)
        assert not plugin._chat_settings_pool["accounts"] and not account.data["sync_lock"].locked()
        assert len(writes(native)) == int(stage == "dispatch")
    asyncio.run(asyncio.wait_for(run(), 5))


def test_four_actual_native_slots_are_shared_with_existing_settings_until_lost_callers_settle():
    async def run():
        plugin, owners, releases = None, [], []
        for index in range(4):
            plugin, account, _, native = fixture(name=f"held-{index}", plugin=plugin)
            entered, release = asyncio.Event(), asyncio.Event()
            async def hold(request, entered=entered, release=release):
                if type(request) is IMPORTERS: entered.set(); await release.wait()
            native.request_hook = hold
            task = asyncio.create_task(page(plugin, account, native)); await entered.wait(); task.cancel()
            with pytest.raises(rpc.PluginError): await task
            owners.append(account); releases.append(release)
        plugin, account, _, native = fixture(name="overflow", plugin=plugin)
        with pytest.raises(rpc.Unavailable): await preview(plugin, account, native)
        with pytest.raises(rpc.Unavailable): await read(plugin, account, native)
        assert len(plugin._chat_settings_pool["accounts"]) == 4 and not native.calls
        for release in releases: release.set()
        await asyncio.gather(*(chat_flags.drain(owner) for owner in owners))
        assert not plugin._chat_settings_pool["accounts"]
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("defect", ["stop", "client", "account", "self", "host-self", "ready", "caps", "caps-value", "api", "handshake", "handshake-value", "methods"])
@pytest.mark.parametrize("dispatched", [False, True])
def test_original_run_replacement_is_never_adopted_before_or_after_dispatch(defect, dispatched):
    async def run():
        plugin, account, _, native = fixture()
        await preview(plugin, account, native)
        entered, release = asyncio.Event(), asyncio.Event()
        async def hold(request):
            if type(request) is (HIDE if dispatched else USER): entered.set(); await release.wait()
        native.request_hook = hold
        task = asyncio.create_task(answer(plugin, account, native)); await entered.wait()
        if defect == "stop": chat_flags.invalidate(account); account.running = False
        elif defect == "client": account.data["client"] = object()
        elif defect == "account": plugin.accounts[account.id] = SimpleNamespace(id=account.id, data={})
        elif defect == "self": native.owner_hash = 9
        elif defect == "host-self": account.data["chat_settings_self_key"] = (100, 9)
        elif defect == "ready": account.data.pop("chat_settings_ready")
        elif defect == "caps": plugin.capabilities = copy.deepcopy(plugin.capabilities)
        elif defect == "caps-value": plugin.capabilities["join_requests.preview"] = False
        elif defect == "api": plugin.core_api_version = (1, 8, 0)
        elif defect == "handshake": plugin.init_params = replace(plugin.init_params)
        elif defect == "handshake-value": plugin.init_params.core_version = "changed"
        else: plugin._handlers[requests.METHOD] = "member_ban"
        release.set()
        with pytest.raises(rpc.PluginError) as caught: await task
        if dispatched: unknown(caught.value)
        assert len(writes(native)) == int(dispatched)
        await chat_flags.drain(account)
    asyncio.run(asyncio.wait_for(run(), 5))


def test_original_cursor_chain_and_preview_admission60s_never_renew_at_completion(monkeypatch):
    async def run():
        clock = [100.0]
        for module in (chat_flags, requests, pairs): monkeypatch.setattr(module, "monotonic", lambda: clock[0])
        plugin, account, _, native = fixture()
        native.fill(33)
        async def elapsed(request):
            if type(request) is IMPORTERS: clock[0] = 125.0
        native.request_hook = elapsed
        first = await page(plugin, account, native)
        assert account.data["chat_settings_work"][requests.FAMILY]["expires"] == 160
        clock[0] = 150
        native.request_hook = None
        second = await page(plugin, account, native, cursor=first.next_cursor)
        assert second.next_cursor and account.data["chat_settings_work"][requests.FAMILY]["expires"] == 160
        clock[0] = 161
        before = len(native.calls)
        with pytest.raises(rpc.PluginError): await page(plugin, account, native, cursor=second.next_cursor)
        assert len(native.calls) == before
        clock[0] = 200
        assert (await preview(plugin, account, native)).can_approve
        assert account.data["chat_settings_work"][requests.FAMILY]["expires"] == 260
        clock[0] = 261
        before = len(native.calls)
        with pytest.raises(rpc.PluginError): await answer(plugin, account, native)
        assert len(native.calls) == before and not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("stage", ["lock", "preflight", "dispatch", "readback"])
def test_pair_original_expiry_includes_lock_wait_complete_preflight_mutation_and_confirmation(stage, monkeypatch):
    async def run():
        clock = [100.0]
        for module in (chat_flags, requests, pairs): monkeypatch.setattr(module, "monotonic", lambda: clock[0])
        plugin, account, _, native = fixture()
        await preview(plugin, account, native)
        clock[0] = 150
        if stage == "lock":
            await account.data["sync_lock"].acquire()
            task = asyncio.create_task(answer(plugin, account, native)); await asyncio.sleep(0)
            assert plugin._chat_settings_pool["accounts"] == {"a"}
            clock[0] = 161; account.data["sync_lock"].release()
        else:
            async def elapsed(request):
                if (stage == "dispatch" and type(request) is HIDE or stage == "preflight" and type(request) is USER
                        or stage == "readback" and native.answers and type(request) is IMPORTERS): clock[0] = 161
            native.request_hook = elapsed
            task = asyncio.create_task(answer(plugin, account, native))
        with pytest.raises(rpc.PluginError) as caught: await task
        if stage in ("dispatch", "readback"): unknown(caught.value)
        assert len(writes(native)) == int(stage in ("dispatch", "readback"))
        assert not plugin._chat_settings_pool["accounts"] and not account.data["sync_lock"].locked()
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("approve", [True, False])
@pytest.mark.parametrize("version", ["1.6.0", "1.7.0"])
def test_actual_sdk_raw_extras_nulls_literal_boolean_and_required_null_preview(tmp_path, approve, version):
    root = Path(__file__).resolve().parents[1]
    bootstrap = """
import sys
def no_network(event, args):
    if event == 'socket.connect': raise AssertionError('Network is disabled in Telegram tests.')
sys.addaudithook(no_network)
sys.path.insert(0, 'tests')
from join_requests_native import JoinRequestsStub
from telegram_plugin.plugin import TelegramPlugin
TelegramPlugin(factory=JoinRequestsStub).run()
"""
    with FakeCore([sys.executable, "-c", bootstrap], plugin_dir=root, tmp=tmp_path,
                  env={**os.environ, "HOME": str(tmp_path / "home")}, check=schema_check(root.parents[1] / "schemas")) as core:
        caps = core.initialize(api_version=version)["capabilities"]
        for key in requests.CAPS: assert caps.get(key) is (True if version == "1.7.0" else None)
        core.start("a", {"api_id": 291}, {"api_hash": "fedcba98765432100123456789abcdef"})
        core.event("status", account_id="a", state="connected")
        before = len(core.all_events)
        pair = {"account_id": "a", "chat_id": "-1000000000008", "user_id": "17"}
        params = {**pair, "approve": approve}
        listing = {"account_id": "a", "chat_id": pair["chat_id"], "limit": 32, "cursor": None}
        if version == "1.6.0":
            for method, values in ((requests.LIST, listing), (requests.PREVIEW, pair), (requests.METHOD, params)):
                assert core.error(method, values)["data"]["code"] == "NOT_SUPPORTED"
        else:
            assert core.error(requests.METHOD, params)["data"]["code"] == "UNAVAILABLE"
            rows = core.call(requests.LIST, listing)
            assert len(rows["requests"]) == 1 and rows["next_cursor"]
            for key in ("context", "link", "access_hash", "date", "dry_run", "topic_id", "force"):
                for method, values in ((requests.LIST, listing), (requests.PREVIEW, pair), (requests.METHOD, params)):
                    # Intentionally bypass ONLY the outbound schema checker;
                    # native raw_params must reject SDK-discarded extra fields.
                    assert core.error(method, {**values, key: None}, check=False)["data"]["code"] == "INVALID_PARAMS"
            for value in (None, 0, 1, "true"):
                assert core.error(requests.METHOD, {**params, "approve": value}, check=False)["data"]["code"] == "INVALID_PARAMS"
            for value in (True, 0, 33, "32"):
                assert core.error(requests.LIST, {**listing, "limit": value}, check=False)["data"]["code"] == "INVALID_PARAMS"
            view = core.call(requests.PREVIEW, pair)
            assert set(view) == {"chat_id", "user_id", "title", "user_label", "kind", "state", "requested_at", "about", "can_approve", "can_decline"}
            assert view["can_approve"] is True and view["can_decline"] is True
            assert core.call(requests.METHOD, params) == {}
            assert core.error(requests.METHOD, params)["data"]["code"] == "UNAVAILABLE"
            after = core.call(requests.PREVIEW, pair)
            assert after["requested_at"] is None and after["about"] is None
            assert after["can_approve"] is False and after["can_decline"] is False
        assert len(core.all_events) == before
        assert core.shutdown() == 0


def test_userempty_row_is_readonly_and_cannot_supply_a_fabricated_paging_hash():
    async def run():
        plugin, account, _, native = fixture()
        native.fill(2)
        native.user = tl.UserEmpty(17)
        result = await page(plugin, account, native)
        assert result.requests[0].user.display_name is None and result.requests[0].user.is_bot is None
        assert result.requests[1].user.display_name == "Person 1" and result.next_cursor
        assert not (await page(plugin, account, native, cursor=result.next_cursor)).requests
        # When the last native row has no complete InputUser, no fake cursor can
        # be issued to make a bounded observation appear traversable.
        native.pending = native.pending[:1]
        with pytest.raises(rpc.PluginError): await page(plugin, account, native)
        assert not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("defect", ["start", "title", "owner", "date", "link", "revoked", "replacement"])
def test_source_getexported_identity_configuration_or_replacement_never_grants_new_authority(defect):
    async def run():
        plugin, account, _, native = fixture()
        async def changed(result):
            value = copy.deepcopy(result.invite)
            if defect == "replacement":
                value.revoked = True
                replacement = copy.deepcopy(result.invite)
                replacement.link = "https://t.me/+SyntheticReplacement"
                return codec(tl.messages.ExportedChatInviteReplaced(value, replacement, []))
            if defect == "start": value.start_date = NOW
            elif defect == "title": value.title = "Changed"
            elif defect == "owner": value.admin_id = 99
            elif defect == "date": value.date += timedelta(seconds=1)
            elif defect == "link": value.link = "https://t.me/+Changed"
            else: value.revoked = True
            return codec(tl.messages.ExportedChatInvite(value, []))
        native.export_hook = changed
        view = await preview(plugin, account, native)
        assert view.state == "pending" and not view.can_approve and not view.can_decline
        with pytest.raises(rpc.PluginError): await answer(plugin, account, native)
        assert not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


def test_mutable_native_usage_pending_member_online_counts_are_not_cas_tokens():
    async def run():
        plugin, account, _, native = fixture()
        assert (await preview(plugin, account, native)).can_approve
        native.entity.participants_count = 30
        native.full.requests_pending, native.full.recent_requesters = 5, [17, 18]
        for key in ("participants_count", "admins_count", "kicked_count", "banned_count", "online_count"):
            setattr(native.full, key, 20)
        native.full.exported_invite.usage, native.full.exported_invite.requested = 15, 3
        assert await answer(plugin, account, native) == {}
        assert len(writes(native)) == 1
    asyncio.run(asyncio.wait_for(run(), 5))


def test_same_shared_context_expiry_and_invalidation_drop_private_invite_retention():
    async def run():
        plugin, account, _, native = fixture()
        await preview(plugin, account, native)
        work = account.data["chat_settings_work"]
        original = work[requests.FAMILY]
        timer = work["join_requests_timer"]
        assert original["snapshot"].source.link == LINK
        timer._callback(*timer._args)
        assert work[requests.FAMILY] is None and "join_requests_timer" not in work
        timer.cancel()
        await preview(plugin, account, native)
        timer = work["join_requests_timer"]
        chat_flags.invalidate(account)
        assert timer.cancelled() and work[requests.FAMILY] is None
    asyncio.run(asyncio.wait_for(run(), 5))


def test_original_admission_captures_immutable_wire_pair_and_operation():
    async def run():
        plugin, account, _, native = fixture()
        await preview(plugin, account, native)
        params = dto.JoinRequestsAnswerParams(account_id="a", chat_id=native.chat_id, user_id="17", approve=True)
        entered, release = asyncio.Event(), asyncio.Event()
        async def hold(request):
            if type(request) is USER: entered.set(); await release.wait()
        native.request_hook = hold
        task = asyncio.create_task(plugin.join_requests_answer(account, params)); await entered.wait()
        params.approve, params.user_id, params.chat_id = False, "19", "-1000000000009"
        release.set()
        assert await task == {}
        request, = writes(native)
        assert request.approved is True and request.user_id == tl.InputUser(17, 77) and request.peer == native.peer
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("form", ["forbidden-group", "empty-user", "deleted-without-hash"])
def test_legitimate_unsupported_full_forms_are_exact_required_null_readonly_preview(form):
    async def run():
        plugin, account, _, native = fixture()
        if form == "forbidden-group":
            async def changed(result):
                result.chats = [tl.ChannelForbidden(8, 1, "Unavailable", megagroup=True)]
                return result
            native.full_hook = changed
        else:
            async def changed(result):
                if form == "empty-user": result.users = [tl.UserEmpty(17)]
                else: result.users[0].deleted, result.users[0].access_hash = True, None
                return result
            native.user_hook = changed
        view = to_wire(await preview(plugin, account, native))
        assert view == {"chat_id": native.chat_id, "user_id": "17", "title": None, "user_label": None,
            "kind": None, "state": "unavailable", "requested_at": None, "about": None,
            "can_approve": False, "can_decline": False}
        with pytest.raises(rpc.PluginError): await answer(plugin, account, native)
        assert not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))
