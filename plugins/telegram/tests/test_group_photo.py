"""ADR0067 source regressions; execution belongs to the combined cloud gate."""
import asyncio
import copy
import os
import struct
import sys
from dataclasses import replace
from datetime import timedelta
from pathlib import Path
from time import monotonic
from types import SimpleNamespace

import pytest
from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.registry import METHODS
from contact_hub_sdk.testing import FakeCore, schema_check
from contact_hub_sdk.wire import to_wire
from telethon import errors as tg, types as tl

from group_metadata_native import FULL, READ, NOTIFY, codec
from group_member_admin_native import admin_rights
from group_member_ban_native import MEMBER
from group_photo_native import PhotoNative, EDIT
from stub import NOW
from telegram_plugin import chat_flags, group_photo as photos, group_member_invite as pairs, permissions_wire as wire
from test_join_requests import fixture as requests_fixture, page, preview, answer, unknown
from test_group_metadata import read, title, about


def fixture(kind="supergroup", name="a", plugin=None):
    plugin, account, client, _ = requests_fixture(kind, name, plugin)
    native = PhotoNative(kind)
    plugin.capabilities["group.photo"] = True
    account.data["chat_settings_self_key"] = (native.owner, native.owner_hash)
    client.side_effect, client.get_me.side_effect, client.get_input_entity.side_effect = native.__call__, native.me, native.resolve
    return plugin, account, client, native


async def check(plugin, account, native):
    return (await read(plugin, account, native)).ext["telegram"].get("group_photo")


async def remove(plugin, account, native):
    return await plugin.group_edit_photo(account, SimpleNamespace(account_id=account.id, chat_id=native.chat_id))


def writes(native):
    return [row for row in native.calls if type(row) is EDIT]


@pytest.mark.parametrize("kind", ["supergroup", "forum"])
@pytest.mark.parametrize("actor", ["creator", "change-info"])
@pytest.mark.parametrize("combined", [False, True])
@pytest.mark.parametrize("evidence", ["empty", "channel", "service", "both", "bare-update"])
def test_shared_full_read_one_exact_empty_raw_request_and_new_full_dual_empty_confirmation(kind, actor, combined, evidence):
    async def run():
        plugin, account, client, native = fixture(kind)
        native.combined = combined
        native.include_channel, native.include_service = evidence in ("channel", "both"), evidence in ("service", "both")
        if evidence == "bare-update":
            def bare(reply): reply.updates = [tl.UpdateChannel(8)]; return reply
            native.reply_hook = bare
        if actor == "change-info":
            native.entity.creator, native.self_kind = False, "admin"
            native.self_rights = admin_rights(1 << wire.ADMIN_FIELDS["change_info"])
            native.entity.admin_rights = native.self_rights
        plugin.capabilities["group.edit"] = False  # Pure photo reads require no metadata mutation capability.
        original = (bytes(native.entity.default_banned_rights), bytes(native.full.notify_settings), native.full.about, native.entity.title)
        assert await check(plugin, account, native) == {"kind": "supergroup", "state": "present", "can_remove": True}
        assert native.full_calls == 1 and native.self_reads == 1 and native.target_reads == 0
        saved = account.data["chat_settings_work"][photos.FAMILY]
        assert saved["snapshot"].base.metadata.raw_entity.photo is None
        assert saved["snapshot"].base.metadata.raw_full.chat_photo is None
        assert saved["snapshot"].facts[4] == b""  # Optional present-empty bytes survive.
        assert await remove(plugin, account, native) == {}
        request, = writes(native)
        assert type(request.photo) is tl.InputChatPhotoEmpty and request.channel == tl.InputChannel(8, 1)
        assert native.raw_photos == [struct.pack("<IIqqI", 0xf12e57c9, 0xf35aec28, 8, 1, 0x1ca48f57)]
        assert native.full_calls == 3 and native.self_reads == 3 and native.removals == 1
        assert (bytes(native.entity.default_banned_rights), bytes(native.full.notify_settings), native.full.about, native.entity.title) == original
        assert all(type(row) in (*FULL, READ, NOTIFY, MEMBER, EDIT) for row in native.calls)
        assert all(not call.kwargs.get("input_peer") for call in client.get_me.await_args_list)
        assert account.data["chat_settings_work"][photos.FAMILY] is None
        account.conversations_upsert.assert_not_awaited()
        with pytest.raises(rpc.Unavailable): await remove(plugin, account, native)
        assert len(writes(native)) == 1
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("empty_id", [0, -42, 91, 2**63 - 1, -(2**63)])
def test_empty_constructor_pair_is_readonly_and_photoempty_id_is_not_an_old_photo_echo(empty_id):
    async def run():
        plugin, account, _, native = fixture()
        native.entity.photo, native.full.chat_photo = tl.ChatPhotoEmpty(), tl.PhotoEmpty(empty_id)
        assert await check(plugin, account, native) == {"kind": "supergroup", "state": "absent", "can_remove": False}
        assert account.data["chat_settings_work"][photos.FAMILY] is None
        with pytest.raises(rpc.Unavailable): await remove(plugin, account, native)
        assert not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


def test_reviewed_photo_becoming_absent_before_dispatch_refuses_without_a_write():
    async def run():
        plugin, account, _, native = fixture()
        assert (await check(plugin, account, native))["can_remove"]
        native.entity.photo, native.full.chat_photo = tl.ChatPhotoEmpty(), tl.PhotoEmpty(91)
        with pytest.raises(rpc.PluginError) as caught: await remove(plugin, account, native)
        assert not caught.value.data.get("outcome")
        assert not writes(native)
        assert not (await check(plugin, account, native))["can_remove"]
        with pytest.raises(rpc.Unavailable): await remove(plugin, account, native)
        assert not writes(native)
        account.conversations_upsert.assert_not_awaited()
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("empty_id", [0, -42, 91, 2**63 - 1, -(2**63)])
def test_rich_ack_and_fresh_dual_empty_readback_confirm_removal_for_any_signed64_empty_id(empty_id):
    async def run():
        plugin, account, _, native = fixture()
        assert (await check(plugin, account, native))["can_remove"]
        def absent(value):
            # Empty IDs are neither an old-photo echo nor a server CAS token.
            value.entity.photo, value.full.chat_photo = tl.ChatPhotoEmpty(), tl.PhotoEmpty(empty_id)
        native.after_write = absent
        assert await remove(plugin, account, native) == {}
        assert native.full_calls == 3 and native.self_reads == 3
        assert native.removals == 1 and len(writes(native)) == 1
        assert account.data["chat_settings_work"][photos.FAMILY] is None
        native.after_write = None
        assert await check(plugin, account, native) == {"kind": "supergroup", "state": "absent", "can_remove": False}
        with pytest.raises(rpc.Unavailable): await remove(plugin, account, native)
        assert native.removals == 1 and len(writes(native)) == 1
        account.conversations_upsert.assert_not_awaited()
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("state", ["present", "absent"])
@pytest.mark.parametrize("defect", ["denied", "foreign-self", "malformed-self", "foreign-auxiliary"])
def test_failed_received_self_subread_omits_photo_extension_without_erasing_settings(state, defect):
    async def run():
        plugin, account, _, native = fixture()
        if state == "absent":
            native.entity.photo, native.full.chat_photo = tl.ChatPhotoEmpty(), tl.PhotoEmpty(-42)
        async def changed(result, own):
            # PhotoNative already uses the pinned receive decoder; corrupt only
            # this independently validated targeted participant sub-observation.
            if defect == "denied": raise rpc.Forbidden()
            if defect == "foreign-self": result.participant.user_id = native.owner + 1
            elif defect == "malformed-self": result.participant.admin_rights.change_info = 0
            else: result.users = [codec(tl.User(99, is_self=True))]
            return result
        native.member_hook = changed
        conversation = await read(plugin, account, native)
        assert "group_photo" not in conversation.ext["telegram"]
        assert conversation.ext["telegram"]["chat_settings"]["mute_state"] == "inherited"
        assert native.full_calls == 1 and native.self_reads == 1 and native.target_reads == 0
        assert account.data["chat_settings_work"][photos.FAMILY] is None
        with pytest.raises(rpc.Unavailable): await remove(plugin, account, native)
        assert not writes(native)
        account.conversations_upsert.assert_not_awaited()
    asyncio.run(asyncio.wait_for(run(), 5))


def test_pinned_codec_preserves_literal_flags_absent_video_and_absent_versus_empty_bytes():
    full = tl.Photo(91, -900, b"", NOW, [tl.PhotoSize("m", 1, 1, 0)], 4)
    for thumb in (None, b""):
        for videos in (None, []):
            full.video_sizes = videos
            compact, received = codec(tl.ChatPhoto(91, 4, stripped_thumb=thumb)), codec(full)
            assert compact.has_video is False and received.has_stickers is False
            assert compact.stripped_thumb == thumb and received.video_sizes == videos
            assert photos.photo(compact, received)[0] == ("present" if videos is None else "unavailable")
    compact, full = codec(tl.ChatPhoto(91, 4)), codec(full)
    compact.has_video = 0
    with pytest.raises(rpc.PluginError): photos.photo(compact, full)


@pytest.mark.parametrize("defect", ["mixed-compact", "mixed-full", "id", "bool-id", "dc", "bool-dc", "zero-hash", "reference-type", "reference-bound", "thumb-type", "thumb-bound", "date", "flag", "sizes-type", "sizes-bound", "size-type", "size-field", "width", "height", "negative-size", "progressive-empty", "progressive-order", "progressive-bool", "progressive-bound", "bytes-type", "bytes-bound", "total-bound", "photo-extra", "compact-extra", "empty-id"])
def test_malformed_received_photo_omits_only_extension_without_synthesizing_absence_or_authority(defect):
    async def run():
        plugin, account, _, native = fixture()
        async def changed(result):
            compact, full = result.chats[0].photo, result.full_chat.chat_photo
            if defect == "mixed-compact": result.chats[0].photo = tl.ChatPhotoEmpty()
            elif defect == "mixed-full": result.full_chat.chat_photo = tl.PhotoEmpty(91)
            elif defect == "id": full.id = 92
            elif defect == "bool-id": full.id = True
            elif defect == "dc": full.dc_id = 5
            elif defect == "bool-dc": compact.dc_id = True
            elif defect == "zero-hash": full.access_hash = 0
            elif defect == "reference-type": full.file_reference = "bytes"
            elif defect == "reference-bound": full.file_reference = b"x" * 4097
            elif defect == "thumb-type": compact.stripped_thumb = 0
            elif defect == "thumb-bound": compact.stripped_thumb = b"x" * 65537
            elif defect == "date": full.date = NOW.replace(tzinfo=None)
            elif defect == "flag": full.has_stickers = 0
            elif defect == "sizes-type": full.sizes = ()
            elif defect == "sizes-bound": full.sizes *= 6
            elif defect == "size-type": full.sizes[0] = tl.VideoSize("v", 1, 1, 1)
            elif defect == "size-field": full.sizes[1].size = True
            elif defect == "width": full.sizes[1].w = 0
            elif defect == "height": full.sizes[2].h = -1
            elif defect == "negative-size": full.sizes[1].size = -1
            elif defect == "progressive-empty": full.sizes[-1].sizes = []
            elif defect == "progressive-order": full.sizes[-1].sizes = [1, 1]
            elif defect == "progressive-bool": full.sizes[-1].sizes = [False, 1]
            elif defect == "progressive-bound": full.sizes[-1].sizes = list(range(33))
            elif defect == "bytes-type": full.sizes[2].bytes = bytearray(b"x")
            elif defect == "bytes-bound": full.sizes[3].bytes = b"x" * 65537
            elif defect == "total-bound": full.sizes = [full.sizes[1]] + [tl.PhotoStrippedSize("i", b"x" * 65536) for _ in range(4)]
            elif defect == "photo-extra": full.extra = True
            elif defect == "compact-extra": compact.extra = True
            else: result.chats[0].photo, result.full_chat.chat_photo = tl.ChatPhotoEmpty(), tl.PhotoEmpty(True)
            return result
        native.full_hook = changed
        conversation = await read(plugin, account, native)
        assert "group_photo" not in conversation.ext["telegram"]
        assert conversation.ext["telegram"]["chat_settings"]["mute_state"] == "inherited"
        assert account.data["chat_settings_work"][photos.FAMILY] is None
        with pytest.raises(rpc.Unavailable): await remove(plugin, account, native)
        assert not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("video", ["compact", "empty-vector", "video", "only-small"])
def test_recognized_unsupported_photo_is_explicit_unavailable_without_mutation_proof(video):
    async def run():
        plugin, account, _, native = fixture()
        if video == "compact": native.entity.photo.has_video = True
        elif video == "empty-vector": native.full.chat_photo.video_sizes = []
        elif video == "video": native.full.chat_photo.video_sizes = [tl.VideoSize("v", 100, 100, 200)]
        else: native.full.chat_photo.sizes = [tl.PhotoSizeEmpty("e"), tl.PhotoStrippedSize("i", b"x")]
        assert await check(plugin, account, native) == {"kind": "supergroup", "state": "unavailable", "can_remove": False}
        with pytest.raises(rpc.Unavailable): await remove(plugin, account, native)
        assert not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("drift", ["id", "hash", "reference", "reference-empty", "date", "dc", "stickers", "thumb-presence", "thumb-bytes", "size-order", "size-type", "size-width", "size-height", "size-bytes", "size-byte-count", "progressive", "title", "about", "defaults", "ttl", "slow", "notify", "username-presence", "self-role", "self-rank", "self-rights", "self-name"])
@pytest.mark.parametrize("after_dispatch", [False, True])
def test_entire_photo_and_all_original_counterparts_drift_refuses_or_stays_permanently_unknown(drift, after_dispatch):
    async def run():
        plugin, account, _, native = fixture()
        assert (await check(plugin, account, native))["can_remove"]
        def changed(value):
            photo = value.full.chat_photo
            if drift in ("id", "hash", "reference", "reference-empty", "date", "dc", "stickers", "thumb-presence", "thumb-bytes", "size-order", "size-type", "size-width", "size-height", "size-bytes", "size-byte-count", "progressive") and after_dispatch:
                # A surviving/replaced supported photo is also not empty.
                value.entity.photo = tl.ChatPhoto(91, 4)
                value.full.chat_photo = tl.Photo(91, -900, b"replacement", NOW, [tl.PhotoSize("m", 1, 1, 0)], 4)
                return
            if drift == "id": value.entity.photo.photo_id = photo.id = 92
            elif drift == "hash": photo.access_hash = -901
            elif drift == "reference": photo.file_reference += b"changed"
            elif drift == "reference-empty": photo.file_reference = b""
            elif drift == "date": photo.date += timedelta(seconds=1)
            elif drift == "dc": value.entity.photo.dc_id = photo.dc_id = 5
            elif drift == "stickers": photo.has_stickers = False
            elif drift == "thumb-presence": value.entity.photo.stripped_thumb = None
            elif drift == "thumb-bytes": value.entity.photo.stripped_thumb = b"changed"
            elif drift == "size-order": photo.sizes.reverse()
            elif drift == "size-type": photo.sizes[1].type = "z"
            elif drift == "size-width": photo.sizes[1].w += 1
            elif drift == "size-height": photo.sizes[1].h += 1
            elif drift == "size-bytes": photo.sizes[2].bytes += b"x"
            elif drift == "size-byte-count": photo.sizes[1].size += 1
            elif drift == "progressive": photo.sizes[-1].sizes[-1] += 1
            elif drift == "title": value.entity.title = "Renamed"
            elif drift == "about": value.full.about = "Changed"
            elif drift == "defaults": value.entity.default_banned_rights.change_info = True
            elif drift == "ttl": value.full.ttl_period = 60
            elif drift == "slow": value.full.slowmode_seconds, value.entity.slowmode_enabled = 5, True
            elif drift == "notify": value.full.notify_settings.silent = True
            elif drift == "username-presence": value.entity.usernames = []
            elif drift == "self-role": value.self_kind = "member"
            elif drift == "self-rank": value.self_rank = "Changed"
            elif drift == "self-rights": value.self_rights.ban_users = False
            elif drift == "self-name":
                async def renamed(user): user.first_name = "Changed"; return user
                value.me_hook = renamed
        if after_dispatch: native.after_write = changed
        else: changed(native)
        with pytest.raises(rpc.PluginError) as caught: await remove(plugin, account, native)
        if after_dispatch: unknown(caught.value)
        else: assert not caught.value.data.get("outcome")
        assert len(writes(native)) == int(after_dispatch)
        native.after_write, native.me_hook = None, None
        native.entity.photo, native.full.chat_photo = tl.ChatPhotoEmpty(), tl.PhotoEmpty(-100)
        assert not (await check(plugin, account, native))["can_remove"]
        with pytest.raises(rpc.Unavailable): await remove(plugin, account, native)
        assert len(writes(native)) == int(after_dispatch)
        account.conversations_upsert.assert_not_awaited()
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("authority", ["member", "default-change-info", "other-bit", "incoherent", "not-self", "no-receive-mask", "unknown-mask"])
def test_only_coherent_received_creator_or_targeted_self_change_info_admin_has_authority(authority):
    async def run():
        plugin, account, _, native = fixture()
        native.entity.creator, native.self_kind = False, "admin"
        native.self_rights = admin_rights(1 << wire.ADMIN_FIELDS["change_info"])
        native.entity.admin_rights = native.self_rights
        if authority in ("member", "default-change-info"):
            native.self_kind, native.entity.admin_rights = "member", None
        elif authority == "other-bit": native.self_rights = native.entity.admin_rights = admin_rights(1 << wire.ADMIN_FIELDS["invite_users"])
        elif authority == "incoherent": native.entity.admin_rights = admin_rights()
        elif authority == "unknown-mask": native.self_raw_mask = native.group_raw_mask = 1 << 31
        else:
            async def changed(result, own):
                if authority == "not-self": result.participant.is_self = False
                else: result.participant.admin_rights = codec(result.participant.admin_rights)
                if authority == "no-receive-mask":
                    result.participant.admin_rights = copy.deepcopy(result.participant.admin_rights)
                return result
            native.member_hook = changed
        state = await check(plugin, account, native)
        assert state["state"] == "present" and not state["can_remove"]
        with pytest.raises(rpc.Unavailable): await remove(plugin, account, native)
        assert not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("defect", ["bool", "dict", "short", "too-long", "date", "seq", "reversed", "updates", "users", "chats", "duplicate-user", "duplicate-channel", "foreign-channel", "channel-photo", "channel-title", "channel-defaults", "channel-rights", "channel-usernames", "foreign-service", "wrong-actor", "missing-actor", "bool-actor", "duplicate-service", "replacement", "edit-service", "wrong-wrapper", "pts", "message-id", "message-date", "message-flag"])
def test_strict_rich_invocation_ack_never_filters_optional_contradictions_into_success(defect):
    async def run():
        plugin, account, _, native = fixture()
        await check(plugin, account, native)
        native.include_channel = native.include_service = True
        def changed(reply):
            update = reply.updates[0]
            if defect == "bool": return True
            if defect == "dict": return {}
            if defect == "short": return tl.UpdateShort(tl.UpdateChannel(8), NOW)
            if defect == "too-long": return tl.UpdatesTooLong()
            if defect == "date": reply.date = NOW.replace(tzinfo=None)
            elif defect == "seq": reply.seq = True
            elif defect == "reversed": return tl.UpdatesCombined(reply.updates, reply.users, reply.chats, NOW, 2, 1)
            elif defect == "updates": reply.updates = [object()]
            elif defect == "users": reply.users = [object()]
            elif defect == "chats": reply.chats = [object()]
            elif defect == "duplicate-user": reply.users = [tl.UserEmpty(17), tl.UserEmpty(17)]
            elif defect == "duplicate-channel": reply.chats *= 2
            elif defect == "foreign-channel": reply.chats[0].id = 9
            elif defect == "channel-photo": reply.chats[0].photo = codec(tl.ChatPhoto(91, 4))
            elif defect == "channel-title": reply.chats[0].title = "Changed"
            elif defect == "channel-defaults": reply.chats[0].default_banned_rights.change_info = True
            elif defect == "channel-rights": reply.chats[0].admin_rights = admin_rights()
            elif defect == "channel-usernames": reply.chats[0].usernames = []
            elif defect == "foreign-service": update.message.peer_id = tl.PeerChannel(9)
            elif defect == "wrong-actor": update.message.from_id = tl.PeerUser(99)
            elif defect == "missing-actor": update.message.from_id = None
            elif defect == "bool-actor": update.message.from_id = tl.PeerUser(True)
            elif defect == "duplicate-service": reply.updates *= 2
            elif defect == "replacement": update.message.action = tl.MessageActionChatEditPhoto(tl.PhotoEmpty(91))
            elif defect == "edit-service": reply.updates = [tl.UpdateEditChannelMessage(update.message, 1, 1)]
            elif defect == "wrong-wrapper": reply.updates = [tl.UpdateNewMessage(update.message, 1, 1)]
            elif defect == "pts": update.pts = True
            elif defect == "message-id": update.message.id = 0
            elif defect == "message-flag": update.message.out = 0
            else: update.message.date = NOW.replace(tzinfo=None)
            return reply
        native.reply_hook = changed
        with pytest.raises(rpc.PluginError) as caught: await remove(plugin, account, native)
        unknown(caught.value)
        assert native.full_calls == 2 and len(writes(native)) == 1  # Bad ACK cannot be repaired by a later read.
        native.reply_hook = None
        assert (await check(plugin, account, native))["state"] == "absent"
        with pytest.raises(rpc.Unavailable): await remove(plugin, account, native)
        assert len(writes(native)) == 1
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("error", ["denied", "not-modified", "foreign-request", "local", "network"])
def test_only_exact_original_rpc_typed_denial_is_definite_refusal(error):
    async def run():
        plugin, account, _, native = fixture()
        await check(plugin, account, native)
        native.reject = (tg.ChatAdminRequiredError if error == "denied" else tg.ChatNotModifiedError if error == "not-modified"
            else tg.ChatAdminRequiredError(object()) if error == "foreign-request" else rpc.Forbidden() if error == "local" else OSError())
        with pytest.raises(rpc.PluginError) as caught: await remove(plugin, account, native)
        if error in ("denied", "not-modified"): assert not caught.value.data.get("outcome")
        else: unknown(caught.value)
        assert len(writes(native)) == 1
        with pytest.raises(rpc.Unavailable): await remove(plugin, account, native)
        assert len(writes(native)) == 1
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("defect", ["network", "partial", "foreign", "mixed", "self-denied", "role-denied"])
def test_valid_ack_is_never_confirmation_without_genuinely_new_complete_absence_readback(defect):
    async def run():
        plugin, account, _, native = fixture()
        original_photo = codec(native.full.chat_photo)
        await check(plugin, account, native)
        if defect == "self-denied":
            def after(value):
                async def denied(user): raise rpc.Forbidden()
                value.me_hook = denied
            native.after_write = after
        elif defect == "role-denied":
            async def denied(result, own):
                if native.removals: raise rpc.Forbidden()
                return result
            native.member_hook = denied
        else:
            async def changed(result):
                if native.removals:
                    if defect == "network": raise OSError()
                    if defect == "partial": result.full_chat = tl.PhotoEmpty(1)
                    elif defect == "foreign": result.chats[0].id = 9
                    else: result.full_chat.chat_photo = original_photo
                return result
            native.full_hook = changed
        with pytest.raises(rpc.PluginError) as caught: await remove(plugin, account, native)
        unknown(caught.value)
        assert native.removals == 1 and len(writes(native)) == 1
        native.full_hook, native.member_hook, native.me_hook, native.after_write = None, None, None, None
        assert (await check(plugin, account, native))["state"] == "absent"
        with pytest.raises(rpc.Unavailable): await remove(plugin, account, native)
        assert len(writes(native)) == 1
        account.conversations_upsert.assert_not_awaited()
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("defect", ["basicGroup", "broadcast", "public", "active-name", "linked", "giga", "mono", "community", "migration", "subscription", "banned", "left", "min", "foreign", "duplicate", "empty", "hash", "self-bot", "self-min", "self-hash"])
def test_unsupported_scope_identity_and_auxiliary_rows_cannot_issue_photo_proof(defect):
    async def run():
        plugin, account, _, native = fixture(defect if defect in ("basicGroup", "broadcast") else "supergroup")
        if defect == "public": native.entity.username = "public"
        elif defect == "active-name": native.entity.usernames = [tl.Username("active", active=True)]
        elif defect == "linked": native.entity.has_link, native.full.linked_chat_id = True, 9
        elif defect == "giga": native.entity.gigagroup = True
        elif defect == "mono": native.entity.monoforum = True
        elif defect == "community": native.entity.linked_community_id = 9
        elif defect == "migration": native.full.migrated_from_chat_id, native.full.migrated_from_max_id = 7, 10
        elif defect == "subscription": native.entity.subscription_until_date = NOW
        elif defect == "banned": native.entity.banned_rights = native.entity.default_banned_rights
        elif defect in ("left", "min"): setattr(native.entity, defect, True)
        elif defect == "hash": native.peer.access_hash = 0
        elif defect.startswith("self-"):
            async def changed(user):
                if defect == "self-bot": user.bot = True
                elif defect == "self-min": user.min = True
                else: user.access_hash = 2
                return user
            native.me_hook = changed
        else:
            async def changed(result):
                if defect == "foreign": result.chats.append(codec(tl.Channel(9, "Foreign", tl.ChatPhotoEmpty(), NOW, access_hash=2, megagroup=True)))
                elif defect == "duplicate": result.chats *= 2
                elif defect == "empty": result.chats = [tl.ChatEmpty(8)]
                return result
            native.full_hook = changed
        try:
            state = await check(plugin, account, native)
            assert state is None or not state["can_remove"]
        except rpc.PluginError:
            pass
        with pytest.raises(rpc.PluginError): await remove(plugin, account, native)
        assert not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("operation", ["read", "failed-read", "flags", "ttl", "title", "about", "slow", "link", "permissions", "contacts", "failed-contacts", "invite-preview", "invite-write", "ban-preview", "ban-write", "admin-preview", "admin-write", "requests-list", "requests-preview", "requests-answer", "photo"])
def test_every_existing_shared_admission_invalidates_photo_before_replacement_even_on_failure(operation):
    async def run():
        plugin, account, client, native = fixture()
        assert (await check(plugin, account, native))["can_remove"]
        old = account.data["chat_settings_work"][photos.FAMILY]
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
            else: await remove(plugin, account, native)
        except rpc.PluginError:
            pass
        assert account.data["chat_settings_work"][photos.FAMILY] is not old
        assert len(writes(native)) == int(operation == "photo")
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("operation", ["read", "photo", "failed-photo"])
def test_photo_admissions_invalidate_all_eight_siblings_and_invite_or_cursor_contexts(operation):
    async def run():
        plugin, account, _, native = fixture()
        await check(plugin, account, native)
        work = account.data["chat_settings_work"]
        old = {}
        for key in pairs.FAMILIES:
            if key != photos.FAMILY:
                old[key] = work[key] = {"expires": monotonic() + 60}
        if operation == "failed-photo": native.reject = tg.ChatAdminRequiredError
        try:
            if operation == "read": await check(plugin, account, native)
            else: await remove(plugin, account, native)
        except rpc.PluginError:
            pass
        assert all(work[key] is not value for key, value in old.items())
    asyncio.run(asyncio.wait_for(run(), 5))


def test_twelve_families_combined64_retain_live_siblings_and_readonly_photo_at_capacity():
    async def run():
        plugin, account, _, native = fixture()
        assert len(pairs.FAMILIES) == 16 and "folder_rules_view" in pairs.FAMILIES and "pinned_order_view" in pairs.FAMILIES and "chat_leave_view" in pairs.FAMILIES and "clear_view" in pairs.FAMILIES and photos.FAMILY in pairs.FAMILIES
        held = []
        for index in range(64):
            view = {"expires": monotonic() + 60}
            held.append(view)
            plugin.accounts[f"held-{index}"] = SimpleNamespace(id=f"held-{index}", data={"chat_settings_work": {pairs.FAMILIES[index % len(pairs.FAMILIES)]: view}})
        state = await check(plugin, account, native)
        assert state == {"kind": "supergroup", "state": "present", "can_remove": False} and pairs.proof_count(plugin) == 64
        assert all(plugin.accounts[f"held-{index}"].data["chat_settings_work"][pairs.FAMILIES[index % len(pairs.FAMILIES)]] is value for index, value in enumerate(held))
        with pytest.raises(rpc.Unavailable): await remove(plugin, account, native)
        assert not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("stage", ["lock", "preflight", "dispatch", "readback"])
def test_original60s_includes_lock_wait_preflight_one_mutation_and_new_readback(stage, monkeypatch):
    async def run():
        clock = [100.0]
        for module in (chat_flags, photos, pairs): monkeypatch.setattr(module, "monotonic", lambda: clock[0])
        plugin, account, _, native = fixture()
        async def elapsed_read(request):
            if type(request) in FULL: clock[0] = 125
        native.request_hook = elapsed_read
        assert (await check(plugin, account, native))["can_remove"]
        assert account.data["chat_settings_work"][photos.FAMILY]["expires"] == 160
        assert METHODS[photos.METHOD].timeout_seconds == 600 and METHODS[photos.METHOD].progress is True
        clock[0] = 150
        native.request_hook = None
        if stage == "lock":
            await account.data["sync_lock"].acquire()
            task = asyncio.create_task(remove(plugin, account, native)); await asyncio.sleep(0)
            clock[0] = 161; account.data["sync_lock"].release()
        else:
            async def elapsed(request):
                if (stage == "preflight" and type(request) in FULL or stage == "dispatch" and type(request) is EDIT
                        or stage == "readback" and native.removals and type(request) in FULL): clock[0] = 161
            native.request_hook = elapsed
            task = asyncio.create_task(remove(plugin, account, native))
        with pytest.raises(rpc.PluginError) as caught: await task
        if stage in ("dispatch", "readback"): unknown(caught.value)
        assert len(writes(native)) == int(stage in ("dispatch", "readback"))
        assert not plugin._chat_settings_pool["accounts"] and not account.data["sync_lock"].locked()
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("stage", ["read", "preflight", "dispatch"])
def test_caller_loss_holds_actual_slot_account_lane_lock_and_stop_drain_until_settlement(stage):
    async def run():
        plugin, account, _, native = fixture()
        if stage != "read": await check(plugin, account, native)
        entered, release = asyncio.Event(), asyncio.Event()
        async def hold(request):
            if type(request) is (EDIT if stage == "dispatch" else FULL[1]): entered.set(); await release.wait()
        native.request_hook = hold
        operation = check if stage == "read" else remove
        task = asyncio.create_task(operation(plugin, account, native)); await entered.wait(); task.cancel()
        with pytest.raises(rpc.PluginError) as caught: await task
        if stage == "dispatch": unknown(caught.value)
        assert plugin._chat_settings_pool["accounts"] == {"a"} and account.data["sync_lock"].locked()
        with pytest.raises(rpc.Unavailable): await remove(plugin, account, native)
        draining = asyncio.create_task(chat_flags.drain(account)); await asyncio.sleep(0)
        assert not draining.done()
        chat_flags.invalidate(account); release.set(); await draining; await asyncio.sleep(0)
        assert not plugin._chat_settings_pool["accounts"] and not account.data["sync_lock"].locked()
        assert len(writes(native)) == int(stage == "dispatch")
    asyncio.run(asyncio.wait_for(run(), 5))


def test_four_actual_settings_slots_are_shared_with_photo_and_retained_after_caller_loss():
    async def run():
        plugin, owners, releases = None, [], []
        for index in range(4):
            plugin, account, _, native = fixture(name=f"held-{index}", plugin=plugin)
            entered, release = asyncio.Event(), asyncio.Event()
            async def hold(request, entered=entered, release=release):
                if type(request) in FULL: entered.set(); await release.wait()
            native.request_hook = hold
            task = asyncio.create_task(check(plugin, account, native)); await entered.wait(); task.cancel()
            with pytest.raises(rpc.PluginError): await task
            owners.append(account); releases.append(release)
        plugin, account, _, native = fixture(name="overflow", plugin=plugin)
        with pytest.raises(rpc.Unavailable): await check(plugin, account, native)
        with pytest.raises(rpc.Unavailable): await page(plugin, account, native)
        assert len(plugin._chat_settings_pool["accounts"]) == 4 and not native.calls
        for release in releases: release.set()
        await asyncio.gather(*(chat_flags.drain(owner) for owner in owners))
        assert not plugin._chat_settings_pool["accounts"]
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("defect", ["stop", "client", "account", "self", "host-self", "ready", "caps", "caps-value", "api", "handshake", "handshake-value", "methods", "method-implementation"])
@pytest.mark.parametrize("dispatched", [False, True])
def test_original_owner_method_and_identity_replacement_never_adopted(defect, dispatched):
    async def run():
        plugin, account, _, native = fixture()
        await check(plugin, account, native)
        entered, release = asyncio.Event(), asyncio.Event()
        async def hold(request):
            if type(request) is (EDIT if dispatched else FULL[1]): entered.set(); await release.wait()
        native.request_hook = hold
        task = asyncio.create_task(remove(plugin, account, native)); await entered.wait()
        if defect == "stop": chat_flags.invalidate(account); account.running = False
        elif defect == "client": account.data["client"] = object()
        elif defect == "account": plugin.accounts[account.id] = SimpleNamespace(id=account.id, data={})
        elif defect == "self": native.owner_hash = 9
        elif defect == "host-self": account.data["chat_settings_self_key"] = (100, 9)
        elif defect == "ready": account.data.pop("chat_settings_ready")
        elif defect == "caps": plugin.capabilities = copy.deepcopy(plugin.capabilities)
        elif defect == "caps-value": plugin.capabilities["group.photo"] = False
        elif defect == "api": plugin.core_api_version = (1, 8, 0)
        elif defect == "handshake": plugin.init_params = replace(plugin.init_params)
        elif defect == "handshake-value": plugin.init_params.core_version = "changed"
        elif defect == "methods": plugin._handlers[photos.METHOD] = "group_edit_title"
        else: plugin.group_edit_photo = plugin.group_edit_title
        release.set()
        with pytest.raises(rpc.PluginError) as caught: await task
        if dispatched: unknown(caught.value)
        assert len(writes(native)) == int(dispatched)
        await chat_flags.drain(account)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("version", ["1.6.0", "1.7.0"])
def test_actual_sdk_raw_omitted_path_null_all_paths_extras_and_current_version_gate(tmp_path, version):
    root = Path(__file__).resolve().parents[1]
    bootstrap = """
import sys
def no_network(event, args):
    if event == 'socket.connect': raise AssertionError('Network is disabled in Telegram tests.')
sys.addaudithook(no_network)
sys.path.insert(0, 'tests')
from group_photo_native import GroupPhotoStub
from telegram_plugin.plugin import TelegramPlugin
TelegramPlugin(factory=GroupPhotoStub).run()
"""
    with FakeCore([sys.executable, "-c", bootstrap], plugin_dir=root, tmp=tmp_path,
                  env={**os.environ, "HOME": str(tmp_path / "home")}, check=schema_check(root.parents[1] / "schemas")) as core:
        caps = core.initialize(api_version=version)["capabilities"]
        assert caps.get("group.photo") is (True if version == "1.7.0" else None)
        core.start("a", {"api_id": 291}, {"api_hash": "fedcba98765432100123456789abcdef"})
        core.event("status", account_id="a", state="connected")
        before = len(core.all_events)
        params = {"account_id": "a", "chat_id": "-1000000000008"}
        for value in (None, "", "image.jpg", 0, False, {}, []):
            assert core.error(photos.METHOD, {**params, "path": value}, check=False)["data"]["code"] == "INVALID_PARAMS"
        for key in ("topic_id", "context", "access_hash", "force", "dry_run", "photo", "channel"):
            assert core.error(photos.METHOD, {**params, key: None}, check=False)["data"]["code"] == "INVALID_PARAMS"
        if version == "1.6.0":
            assert "group_photo" not in core.call("chats.get", params)["conversation"]["ext"]["telegram"]
            assert core.error(photos.METHOD, params)["data"]["code"] == "NOT_SUPPORTED"
        else:
            assert core.error(photos.METHOD, params)["data"]["code"] == "UNAVAILABLE"
            conversation = core.call("chats.get", params)["conversation"]
            assert conversation["ext"]["telegram"]["group_photo"] == {"kind": "supergroup", "state": "present", "can_remove": True}
            assert core.call(photos.METHOD, params) == {}
            assert core.error(photos.METHOD, params)["data"]["code"] == "UNAVAILABLE"
            assert core.call("chats.get", params)["conversation"]["ext"]["telegram"]["group_photo"]["state"] == "absent"
        assert len(core.all_events) == before  # No fabricated upload progress or update/cache events.
        assert core.shutdown() == 0


def test_ambiguous_optional_default_typed_direct_call_never_authorizes_removal():
    async def run():
        plugin, account, _, native = fixture()
        await check(plugin, account, native)
        before = len(native.calls)
        with pytest.raises(rpc.InvalidParams):
            await plugin.group_edit_photo(account, dto.GroupEditPhotoParams(account_id="a", chat_id=native.chat_id))
        assert len(native.calls) == before and not writes(native)
        assert await remove(plugin, account, native) == {}
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("defect", ["old-core", "old-init", "own-api", "truthy-cap", "cap-dict", "missing-cap", "missing-read", "missing-write"])
def test_actual_api_caps_and_both_registered_methods_are_required_without_network(defect):
    async def run():
        plugin, account, _, native = fixture()
        if defect == "old-core": plugin.core_api_version = (1, 6, 0)
        elif defect == "old-init": plugin.init_params.api_version = "1.6.0"
        elif defect == "own-api": plugin.api_version = "1.6.0"
        elif defect == "truthy-cap": plugin.capabilities["group.photo"] = "true"
        elif defect == "cap-dict": plugin.capabilities["group.photo"] = {}
        elif defect == "missing-cap": plugin.capabilities.pop("group.photo")
        elif defect == "missing-read": plugin._handlers.pop("chats.get")
        else: plugin._handlers.pop(photos.METHOD)
        with pytest.raises(rpc.NotSupported): await remove(plugin, account, native)
        assert not native.calls
        assert await check(plugin, account, native) is None
        assert not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


def test_photo_expiry_and_stop_cleanup_drop_private_facts_and_cannot_reissue_a_proof():
    async def run():
        plugin, account, _, native = fixture()
        await check(plugin, account, native)
        work = account.data["chat_settings_work"]
        timer = work["photo_timer"]
        timer._callback(*timer._args)
        assert work[photos.FAMILY] is None and "photo_timer" not in work
        timer.cancel()
        with pytest.raises(rpc.Unavailable): await remove(plugin, account, native)
        await check(plugin, account, native)
        timer = work["photo_timer"]
        chat_flags.invalidate(account)
        assert timer.cancelled() and work[photos.FAMILY] is None and "photo_timer" not in work
        assert not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


def test_admission_freezes_original_canonical_chat_and_account_intent():
    async def run():
        plugin, account, _, native = fixture()
        await check(plugin, account, native)
        params = SimpleNamespace(account_id="a", chat_id=native.chat_id)
        entered, release = asyncio.Event(), asyncio.Event()
        async def hold(request):
            if type(request) in FULL: entered.set(); await release.wait()
        native.request_hook = hold
        task = asyncio.create_task(plugin.group_edit_photo(account, params)); await entered.wait()
        params.account_id, params.chat_id, params.path = "other", "-1000000000009", "image.jpg"
        release.set()
        assert await task == {}
        request, = writes(native)
        assert request.channel == tl.InputChannel(8, 1) and type(request.photo) is tl.InputChatPhotoEmpty
    asyncio.run(asyncio.wait_for(run(), 5))


def test_raw_presence_is_checked_before_sdk_decode_even_for_literal_null(monkeypatch):
    async def run():
        plugin, _, _, _ = fixture()
        def decoding(*args): raise AssertionError("Forbidden forms must be refused before decoding.")
        monkeypatch.setattr(plugin, "_decode", decoding)
        for extra in ({"path": None}, {"path": ""}, {"path": "image.jpg"}, {"topic_id": None}):
            context = SimpleNamespace(method=photos.METHOD, raw_params={"account_id": "a", "chat_id": "-1000000000008", **extra})
            with pytest.raises(rpc.InvalidParams): await plugin._on_request(context)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("defect", ["caps", "method", "handshake", "host-self"])
def test_observed_authority_loss_then_restoration_cannot_resurrect_old_photo_proof(defect):
    async def run():
        plugin, account, _, native = fixture()
        await check(plugin, account, native)
        work = account.data["chat_settings_work"]
        if defect == "caps":
            original = plugin.capabilities["group.photo"]; plugin.capabilities["group.photo"] = False
        elif defect == "method":
            original = plugin._handlers[photos.METHOD]; plugin._handlers[photos.METHOD] = "group_edit_title"
        elif defect == "handshake":
            original = plugin.init_params.core_version; plugin.init_params.core_version = "changed"
        else:
            original = account.data["chat_settings_self_key"]; account.data["chat_settings_self_key"] = (100, 9)
        with pytest.raises(rpc.PluginError): await remove(plugin, account, native)
        assert all(work.get(key) is None for key in pairs.FAMILIES)
        if defect == "caps": plugin.capabilities["group.photo"] = original
        elif defect == "method": plugin._handlers[photos.METHOD] = original
        elif defect == "handshake": plugin.init_params.core_version = original
        else: account.data["chat_settings_self_key"] = original
        with pytest.raises(rpc.Unavailable): await remove(plugin, account, native)
        assert not writes(native)
        assert (await check(plugin, account, native))["can_remove"]
        assert await remove(plugin, account, native) == {}
    asyncio.run(asyncio.wait_for(run(), 5))
