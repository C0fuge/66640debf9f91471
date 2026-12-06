"""ADR0068 focused source regressions. Execution is combined-cloud only."""
import asyncio
import base64
import copy
import hashlib
import json
import struct
from dataclasses import replace
from datetime import timedelta
from types import SimpleNamespace
from unittest.mock import AsyncMock, Mock

import pytest
from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.transport import encode_frame
from telethon import TelegramClient, functions, types as tl
from telethon.sessions import MemorySession

from group_photo_upload_native import Harness, SAVE
from group_photo_native import EDIT
from group_metadata_native import FULL, codec
from group_member_ban_native import MEMBER
from group_member_admin_native import admin_rights
from stub import NOW
from telegram_plugin import chat_flags, group_photo as photo, group_photo_upload as upload
from telegram_plugin import group_photo_upload_wire as wire, group_member_invite as pairs, permissions_wire
from test_group_photo import check, remove


def run(coro):
    asyncio.run(asyncio.wait_for(coro, 8))


def failure(msg, *, unknown=False, phase=None):
    assert "result" not in msg and "error" in msg
    data = msg["error"]["data"]
    if unknown:
        assert data["outcome"] == "unknown" and data["retry_safe"] is False
        assert "group_photo_upload" not in data
    elif phase is not None:
        assert data["group_photo_upload"] == {"version": 1, "phase": phase,
            "final_dispatched": False, "retry_safe": False}
    return data


@pytest.mark.parametrize("cache", ["memory", "session", "miss"])
def test_real_pinned_client_photo_cache_resolution_never_enters_high_level_fallback(cache, monkeypatch):
    async def case():
        h = await Harness.create()
        client = TelegramClient(MemorySession(), 1, "0" * 32, request_retries=0,
            connection_retries=0, auto_reconnect=False, flood_sleep_threshold=0)
        client._sender = h.sender
        h.client = h.account.data["client"] = client
        if cache == "memory":
            client._mb_entity_cache.extend([], [h.native.entity])
        elif cache == "session":
            client.session.process_entities([h.native.entity])
        # These are the real pinned cache implementations, including the actual
        # MemorySession ValueError miss that formerly reached GetChannels/_call.
        read = Mock(wraps=client.session.get_input_entity)
        monkeypatch.setattr(client.session, "get_input_entity", read)
        forbidden = []
        for owner, name, async_method in ((client, "get_input_entity", True), (client, "_call", True),
                (client, "_switch_dc", True), (client, "connect", True), (client, "disconnect", True),
                (client.session, "process_entities", False), (client.session, "save", False),
                (client._mb_entity_cache, "extend", False), (client._mb_entity_cache, "put", False),
                (asyncio, "sleep", True)):
            poison = (AsyncMock if async_method else Mock)(side_effect=AssertionError(name))
            monkeypatch.setattr(owner, name, poison)
            forbidden.append(poison)
        memory_before = dict(client._mb_entity_cache.hash_map)
        session_before = set(client.session._entities)
        if cache == "miss":
            assert client._mb_entity_cache.get(8) is None
            with pytest.raises(ValueError):
                read(tl.PeerChannel(8))
            read.reset_mock()
            failure(await h.call())
            assert len(h.native.raw_requests) == 1  # fresh self only; no GetChannels fallback
            assert struct.unpack_from("<I", h.native.raw_requests[0])[0] == functions.users.GetUsersRequest.CONSTRUCTOR_ID
            assert read.call_args.args == (tl.PeerChannel(8),)
            assert read.call_count == 1 and not h.native.parts and not h.native.edits
        else:
            assert "result" in await h.call()
            assert "result" in await h.call(photo.METHOD)
            assert h.native.edits[0].channel == tl.InputChannel(8, 1)
            assert b"".join(part.bytes for part in h.native.parts) == h.data
            assert read.call_count == (4 if cache == "session" else 0)
        assert client._mb_entity_cache.hash_map == memory_before
        assert client.session._entities == session_before
        assert all(poison.call_count == 0 for poison in forbidden)
        await h.close()
    run(case())


@pytest.mark.parametrize("kind", ["supergroup", "forum"])
@pytest.mark.parametrize("present", [False, True])
@pytest.mark.parametrize("evidence", ["channel", "service", "both"])
@pytest.mark.parametrize("combined", [False, True])
def test_original_source_raw_parts_exact_inputfile_new_identity_and_new_full_readback(kind, present, evidence, combined):
    async def case():
        h = await Harness.create(kind)
        n = h.native
        n.evidence, n.combined = evidence, combined
        if not present:
            n.entity.photo, n.full.chat_photo = tl.ChatPhotoEmpty(), tl.PhotoEmpty(-42)
        original = (bytes(n.entity.default_banned_rights), bytes(n.full.notify_settings), n.entity.title, n.full.about)
        view = (await h.call())["result"]
        assert view == {"context": h.preview_context, "title": "Original", "kind": "supergroup",
            "current": "present" if present else "absent", "operation": "replace" if present else "set", "source": h.descriptor}
        assert len(h.source_frames) == 1 and not n.parts and not n.edits
        saved = h.account.data["chat_settings_work"][photo.FAMILY]
        assert saved["upload"] is True and saved["snapshot"].base.metadata.raw_entity.photo is None
        assert saved["snapshot"].base.metadata.raw_full.chat_photo is None
        assert not any(isinstance(v, bytes) for v in saved.values())
        assert await h.call(photo.METHOD) == {"jsonrpc": "2.0", "id": 11, "result": {}}
        assert len(h.source_frames) == 2 and n.full_calls == 4
        if evidence in ("service", "both"):
            state, = [state for state in h.sent_states if type(state.request) is EDIT]
            reply = state.future.result().value  # actual pinned RPC receive, not the pre-serialization fixture
            message = reply.updates[0].message
            assert type(message) is tl.MessageService and message.message is None and message._client is None
            assert type(message.action) is tl.MessageActionChatEditPhoto
            assert message.action.photo.id == 92 and message.from_id == tl.PeerUser(100)
            # Normal patched-wrapper fields are valid; arbitrary extra fields
            # and coerced received flags must still fail closed.
            message.unexpected_photo_field = True
            with pytest.raises(rpc.PluginError): photo.ack(reply, saved["snapshot"], upload=True)
            del message.unexpected_photo_field
            message.out = 1
            with pytest.raises(rpc.PluginError): photo.ack(reply, saved["snapshot"], upload=True)
            message.out = True
            assert photo.ack(reply, saved["snapshot"], upload=True)
        assert b"".join(row.bytes for row in n.parts) == h.data
        assert [row.file_part for row in n.parts] == list(range(3))
        assert [len(row.bytes) for row in n.parts] == [upload.PART, upload.PART, 4]
        assert len({row.file_id for row in n.parts}) == 1
        request, = n.edits
        assert type(request.photo) is tl.InputChatUploadedPhoto
        handle = request.photo.file
        assert type(handle) is tl.InputFile and handle.id == n.parts[0].file_id and handle.parts == 3
        assert handle.name == "group-photo.png" and handle.md5_checksum == hashlib.md5(h.data).hexdigest()
        assert request.channel == tl.InputChannel(8, 1)
        assert request.photo.video is request.photo.video_start_ts is request.photo.video_emoji_markup is None
        assert struct.unpack_from("<II", n.raw_edits[0], 24) == (0xbdcdaec0, 1)
        assert all(struct.unpack_from("<I", data)[0] == 0xb304a621 for data in n.raw_parts)
        assert original == (bytes(n.entity.default_banned_rights), bytes(n.full.notify_settings), n.entity.title, n.full.about)
        assert h.account.data["chat_settings_work"][photo.FAMILY] is None
        assert h.sender._updates_queue.empty()  # actual pinned sender ingestion path was bypassed per request
        progress = [row for row in h.frames if row.get("method") == "transfer.progress"]
        assert progress and progress[-1]["params"]["done_bytes"] == len(h.data)
        assert progress[-1]["params"]["request_id"] == 11
        failure(await h.call(photo.METHOD), phase="before_remote")
        assert len(n.edits) == 1
        await h.close()
    run(case())


@pytest.mark.parametrize("size", [1, 128 * 1024, 128 * 1024 + 1, 1048576])
def test_one_to_eight_exact_parts_no_padding_and_signed64_random_id(size, monkeypatch):
    async def case():
        h = await Harness.create(data=b"x" * size)
        monkeypatch.setattr(upload.secrets, "randbits", lambda bits: 2**64 - 7)
        await h.call()
        assert "result" in await h.call(photo.METHOD)
        assert len(h.native.parts) == (size + upload.PART - 1) // upload.PART
        assert {row.file_id for row in h.native.parts} == {-7}
        assert b"".join(row.bytes for row in h.native.parts) == h.data
        await h.close()
    run(case())


@pytest.mark.parametrize("bad", [None, "", 1, False, [], {}])
def test_raw_null_nonstring_empty_never_becomes_removal_or_source(bad):
    async def case():
        h = await Harness.create()
        params = {"account_id": h.account.id, "chat_id": h.native.chat_id, "path": bad}
        assert failure(await h.call(photo.METHOD, params))["code"] == "INVALID_PARAMS"
        assert not h.source_frames and not h.native.raw_requests
        assert not h.conn.closed and not h.conn._inflight
        await h.close()
    run(case())


@pytest.mark.parametrize("extra", ["context", "source", "crop", "caption", "topic_id", "force", "digest", "dry_run"])
def test_exact_three_keys_and_raw_duplicate_envelope_or_nested_body_are_closed(extra):
    async def case():
        h = await Harness.create()
        p = {"account_id": h.account.id, "chat_id": h.native.chat_id, "path": h.path, extra: None}
        assert failure(await h.call(photo.METHOD, p))["code"] == "INVALID_PARAMS"
        for field in ("path", "id", "jsonrpc"):
            rid = h.next_id
            raw = json.dumps({"jsonrpc": "2.0", "id": rid, "method": photo.METHOD,
                "params": {"account_id": h.account.id, "chat_id": h.native.chat_id, "path": h.path}})
            if field == "path":
                raw = raw.replace('"path":', '"path":"foreign","path":')
            elif field == "id":
                raw = raw.replace('"id":', f'"id":{rid},"id":')
            else:
                raw = raw.replace('"jsonrpc":', '"jsonrpc":"2.0","jsonrpc":')
            failure(await h.wait(await h.begin(photo.METHOD, raw=raw.encode())))
        assert not h.source_frames and not h.native.raw_requests
        assert not h.conn.closed and not h.conn._inflight
        await h.close()
    run(case())


@pytest.mark.parametrize("bad", [True, False, None, {}, {**wire.CAPABILITY, "extra": True},
    {**wire.CAPABILITY, "max_bytes": True}, {**wire.CAPABILITY, "max_bytes": 1048575},
    {**wire.CAPABILITY, "source": "path"}, {**wire.CAPABILITY, "image": "png"}])
def test_upload_requires_exact_capability_object_and_actual_host_handshake(bad):
    async def case():
        h = await Harness.create()
        h.plugin.capabilities[upload.CAP] = bad
        failure(await h.call())
        failure(await h.call(photo.METHOD))
        assert not h.source_frames and not h.native.raw_requests
        await h.close()
    run(case())


@pytest.mark.parametrize("defect", ["api", "initialize", "own", "hook", "sender-hook", "preview-method", "source-row"])
def test_no_upload_on_old_or_broken_actual_peer_or_missing_real_hook(defect, monkeypatch):
    async def case():
        h = await Harness.create()
        if defect == "api": h.plugin.core_api_version = (1, 7, 0)
        elif defect == "initialize": h.plugin.init_params = replace(h.plugin.init_params, api_version="1.7.0")
        elif defect == "own": h.plugin.api_version = "1.7.0"
        elif defect == "hook": h.conn._dispatch = h.plugin._photo_boundary.original
        elif defect == "sender-hook": monkeypatch.setattr(wire.MTProtoSender, "send", lambda self, request: None)
        elif defect == "preview-method": h.plugin._handlers[upload.PREVIEW] = "group_edit_title"
        else: monkeypatch.delitem(upload.METHODS, upload.SOURCE)
        failure(await h.call())
        assert not h.source_frames and not h.native.raw_requests
        await h.close()
    run(case())


@pytest.mark.parametrize("badid", [0, -1, True, "12", 1.0, 2**63])
def test_preview_requires_actual_positive_numeric_request_context_parent(badid):
    async def case():
        h = await Harness.create()
        raw = encode_frame({"jsonrpc": "2.0", "id": badid, "method": upload.PREVIEW,
            "params": {"account_id": h.account.id, "chat_id": h.native.chat_id, "path": h.path}})
        await h.conn._dispatch(raw)
        assert "error" in h.frames[-1] and not h.source_frames and not h.native.raw_requests
        # A fabricated DTO/direct call never obtains a live RequestContext.
        with pytest.raises(rpc.PluginError):
            await h.plugin.group_preview_photo(h.account, dto.GroupPreviewPhotoParams(
                account_id=h.account.id, chat_id=h.native.chat_id, path=h.path))
        await h.close()
    run(case())


@pytest.mark.parametrize("phase", ["preview", "final"])
@pytest.mark.parametrize("defect", ["path", "descriptor", "missing-null", "wrong-phase", "context", "sha", "size", "base64", "extra"])
def test_original_source_phase_path_descriptor_context_bytes_and_both_required_nulls(phase, defect):
    async def case():
        h = await Harness.create()
        if phase == "final": await h.call()
        # Syntactically malformed bodies stay outstanding until a genuine later
        # completion, while authority is permanently invalidated by the raw hook.
        malformed = defect in ("missing-null", "extra", "base64", "size")
        seen = asyncio.Event()
        original = []
        def alter(msg, method):
            original.append(copy.deepcopy(msg)); seen.set()
            r = msg["result"]
            if defect == "path": r["path"] += "/foreign"
            elif defect == "descriptor": r["source"]["width"] = r["source"]["height"] = 640
            elif defect == "missing-null": r.pop("bytes_base64")
            elif defect == "wrong-phase":
                r["review_context"] = "a" * 32 if phase == "preview" else None
                r["bytes_base64"] = base64.b64encode(h.data).decode() if phase == "preview" else None
            elif defect == "context": r["review_context"] = "b" * 32; r["bytes_base64"] = base64.b64encode(h.data).decode()
            elif defect == "sha": r["source"]["sha256"] = "0" * 64
            elif defect == "size": r["source"]["size"] = True
            elif defect == "base64": r["bytes_base64"] = "Y Q=="; r["review_context"] = "a" * 32
            else: r["extra"] = None
            return msg
        h.source_hook = alter
        rid = await h.begin(photo.METHOD if phase == "final" else upload.PREVIEW)
        await seen.wait()
        await asyncio.sleep(0)
        if malformed:
            assert rid not in h.responses and h.plugin._chat_settings_pool["accounts"] == {h.account.id}
            await h.conn._dispatch(encode_frame(original[0]))
        msg = await h.wait(rid)
        if phase == "preview" and defect in ("descriptor", "sha"):
            # Preview's attested descriptor is original authority; a final callback
            # must match it. Native intentionally has no independent decoder/hash
            # of bytes during descriptor-only review.
            assert "result" in msg
        else:
            failure(msg, phase="before_remote" if phase == "final" else None)
        assert not h.native.parts and not h.native.edits
        await h.close()
    run(case())


@pytest.mark.parametrize("defect", ["duplicate", "version", "member", "body-leading-cap", "method-disguised"])
def test_actual_correlated_source_raw_invalid_frames_do_not_settle_original_work(defect):
    async def case():
        h = await Harness.create()
        await h.call()
        captured, entered = [], asyncio.Event()
        def alter(msg, method):
            captured.append(copy.deepcopy(msg)); entered.set()
            raw = json.dumps(msg)
            if defect == "duplicate": raw = raw.replace('"result":', '"result":{},"result":')
            elif defect == "version": raw = raw.replace('"2.0"', '"1.0"', 1)
            elif defect == "member": raw = raw[:-1] + ',"extra":null}'
            elif defect == "body-leading-cap": raw = raw.replace('"result":', '"result":' + " " * 1572865)
            else: raw = raw[:-1] + ',"method":"ping"}'
            return raw.encode()
        h.source_hook = alter
        rid = await h.begin(photo.METHOD)
        await entered.wait(); await asyncio.sleep(0)
        assert rid not in h.responses and h.account.data["sync_lock"].locked()
        assert not h.native.parts and not h.native.edits
        await h.conn._dispatch(encode_frame(captured[0]))
        failure(await h.wait(rid), phase="before_remote")
        assert not h.native.parts
        await h.close()
    run(case())


@pytest.mark.parametrize("ack", [False, b"\x3f\xed\xf5\x3f"])  # false, malformed/unknown constructor
@pytest.mark.parametrize("index", [0, 1, 2])
def test_each_part_once_exact_literal_true_ack_no_retry_or_final(ack, index):
    async def case():
        h = await Harness.create()
        await h.call()
        h.native.part_ack = lambda request: ack if request.file_part == index else True
        failure(await h.call(photo.METHOD), phase="upload_only")
        assert [row.file_part for row in h.native.parts] == list(range(index + 1))
        assert not h.native.edits
        failure(await h.call(photo.METHOD), phase="before_remote")
        assert len(h.native.parts) == index + 1
        await h.close()
    run(case())


@pytest.mark.parametrize("stage", ["before-parts", "after-parts"])
@pytest.mark.parametrize("field", ["title", "about", "reference", "sizes", "absent", "role", "notify", "defaults"])
def test_both_fresh_full_preflights_refuse_every_old_photo_or_preservation_drift(stage, field):
    async def case():
        h = await Harness.create()
        await h.call()
        def drift():
            if field == "title": h.native.entity.title += " changed"
            elif field == "about": h.native.full.about += " changed"
            elif field == "reference": h.native.full.chat_photo.file_reference += b"changed"
            elif field == "sizes": h.native.full.chat_photo.sizes[1].size += 1
            elif field == "absent": h.native.entity.photo, h.native.full.chat_photo = tl.ChatPhotoEmpty(), tl.PhotoEmpty(0)
            elif field == "role": h.native.self_rank = "changed"
            elif field == "notify": h.native.full.notify_settings.silent = True
            else: h.native.entity.default_banned_rights.invite_users = True
        if stage == "before-parts": drift()
        else:
            async def hook(request):
                if type(request) is SAVE and request.file_part == 2: drift()
            h.native.hook = hook
        failure(await h.call(photo.METHOD), phase="before_remote" if stage == "before-parts" else "upload_only")
        assert len(h.native.parts) == (0 if stage == "before-parts" else 3) and not h.native.edits
        await h.close()
    run(case())


@pytest.mark.parametrize("defect", ["empty", "bare", "short", "old-id", "other-actor", "foreign-peer", "duplicate-service",
    "duplicate-channel", "conflict", "video", "removed", "bad-pts", "changed-title", "reference"])
def test_final_ack_requires_bounded_coherent_exact_target_new_identity_and_full_static_facts(defect):
    async def case():
        h = await Harness.create()
        await h.call()
        def alter(reply):
            if defect == "empty": reply.updates = []; reply.chats = []
            elif defect == "bare": reply.updates = [tl.UpdateChannel(8)]; reply.chats = []
            elif defect == "short": return tl.UpdatesTooLong()
            elif defect == "old-id":
                reply.chats[0].photo.photo_id = 91; reply.updates[0].message.action.photo.id = 91
            elif defect == "other-actor": reply.updates[0].message.from_id = tl.PeerUser(17)
            elif defect == "foreign-peer": reply.updates[0].message.peer_id = tl.PeerChannel(9)
            elif defect == "duplicate-service": reply.updates *= 2
            elif defect == "duplicate-channel": reply.chats *= 2
            elif defect == "conflict": reply.chats[0].photo.photo_id = 93
            elif defect == "video": reply.chats[0].photo.has_video = True
            elif defect == "removed": reply.updates[0].message.action = tl.MessageActionChatDeletePhoto()
            elif defect == "bad-pts": reply.updates[0].pts = -1
            elif defect == "changed-title": reply.chats[0].title += " changed"
            elif defect == "reference": reply.updates[0].message.action.photo.file_reference += b"changed"
            return reply
        h.native.ack_hook = alter
        failure(await h.call(photo.METHOD), unknown=True)
        assert len(h.native.edits) == 1 and len(h.native.parts) == 3
        assert h.account.data["chat_settings_work"][photo.FAMILY] is None
        # A later matching state/read never recreates this upload review.
        h.native.ack_hook = None
        failure(await h.call(photo.METHOD), phase="before_remote")
        assert len(h.native.edits) == 1
        await h.close()
    run(case())


@pytest.mark.parametrize("field", ["id", "dc", "reference", "thumb", "title", "about", "role", "notify", "video", "absent"])
def test_postread_is_genuinely_new_and_compares_every_ack_photo_and_original_counterpart(field):
    async def case():
        h = await Harness.create()
        await h.call()
        def after(n):
            if field == "id": n.entity.photo.photo_id = n.full.chat_photo.id = 93
            elif field == "dc": n.entity.photo.dc_id = n.full.chat_photo.dc_id = 5
            elif field == "reference": n.full.chat_photo.file_reference += b"changed"
            elif field == "thumb": n.entity.photo.stripped_thumb += b"changed"
            elif field == "title": n.entity.title += " changed"
            elif field == "about": n.full.about += " changed"
            elif field == "role": n.self_rank = "changed"
            elif field == "notify": n.full.notify_settings.silent = True
            elif field == "video": n.entity.photo.has_video = True
            else: n.entity.photo, n.full.chat_photo = tl.ChatPhotoEmpty(), tl.PhotoEmpty(0)
        h.native.after_write = after
        failure(await h.call(photo.METHOD), unknown=True)
        assert len(h.native.edits) == 1 and h.native.full_calls == 4
        await h.close()
    run(case())


@pytest.mark.parametrize("boundary", ["source", "self", "preflight", "part0", "part1", "part2", "second-preflight", "final", "readback"])
@pytest.mark.parametrize("loss", ["caller", "owner", "deadline"])
def test_every_await_boundary_holds_actual_tasks_lane_and_source_completion_until_settled(boundary, loss, monkeypatch):
    async def case():
        clock = [100.0]
        for module in (chat_flags, upload, photo, pairs):
            monkeypatch.setattr(module, "monotonic", lambda: clock[0])
        h = await Harness.create()
        await h.call()
        entered, release = asyncio.Event(), asyncio.Event()
        full = [0]
        if boundary == "source":
            h.source_gate = release
            def source_hook(msg, method): entered.set(); return msg
            # Outbound frame proves the callback task is actually pending before
            # its body is delivered. Keep that real callback held by gate.
            async def monitor():
                while len(h.source_frames) < 2: await asyncio.sleep(0)
                entered.set()
            h.spawn(monitor())
        async def hold(request):
            if type(request) in FULL: full[0] += 1
            target = (boundary == "self" and type(request) is functions.users.GetUsersRequest
                or boundary == "preflight" and type(request) in FULL and full[0] == 1
                or boundary.startswith("part") and type(request) is SAVE and request.file_part == int(boundary[-1])
                or boundary == "second-preflight" and type(request) in FULL and full[0] == 2
                or boundary == "final" and type(request) is EDIT
                or boundary == "readback" and type(request) in FULL and full[0] == 3)
            if target:
                entered.set(); await release.wait()
        h.native.hook = hold
        rid = await h.begin(photo.METHOD)
        await entered.wait()
        if loss == "caller":
            await h.conn._dispatch(encode_frame({"jsonrpc": "2.0", "method": "$/cancelRequest", "params": {"id": rid}}))
        elif loss == "owner":
            chat_flags.invalidate(h.account)
        else: clock[0] = 701
        await asyncio.sleep(0); await asyncio.sleep(0)
        assert rid not in h.responses
        assert h.plugin._chat_settings_pool["accounts"] == {h.account.id}
        assert h.account.data["sync_lock"].locked()
        drain = asyncio.create_task(chat_flags.drain(h.account)); await asyncio.sleep(0)
        assert not drain.done()
        release.set()
        msg = await h.wait(rid)
        failure(msg, unknown=boundary in ("final", "readback"),
            phase=None if boundary in ("final", "readback") else "before_remote" if boundary in ("source", "self", "preflight") else "upload_only")
        await drain
        assert len(h.native.edits) == int(boundary in ("final", "readback"))
        # Original work is physically done, not a local cancellation/completion flag.
        await h.close()
    run(case())


@pytest.mark.parametrize("loss", ["client", "self", "host-self", "caps", "caps-object", "initialize", "method", "sender"])
def test_observed_original_owner_loss_cannot_be_repaired_by_restoration(loss):
    async def case():
        h = await Harness.create()
        await h.call()
        entered, release = asyncio.Event(), asyncio.Event()
        async def hold(request):
            if type(request) is SAVE and request.file_part == 1: entered.set(); await release.wait()
        h.native.hook = hold
        rid = await h.begin(photo.METHOD); await entered.wait()
        if loss == "client": h.account.data["client"] = object()
        elif loss == "self": h.native.owner_hash += 1
        elif loss == "host-self": h.account.data["chat_settings_self_key"] = (100, 8)
        elif loss == "caps": h.plugin.capabilities[upload.CAP]["max_bytes"] = True
        elif loss == "caps-object": h.plugin.capabilities = copy.deepcopy(h.plugin.capabilities)
        elif loss == "initialize": h.plugin.init_params.core_version = "changed"
        elif loss == "method": h.plugin._handlers[upload.PREVIEW] = "group_edit_title"
        else: h.client._sender = object()
        release.set()
        failure(await h.wait(rid), phase="upload_only")
        assert not h.native.edits
        # No proof survives a failed or consumed original invocation.
        assert h.account.data.get("chat_settings_work", {}).get(photo.FAMILY) is None
        await h.close()
    run(case())


def test_original_preview_and_final_admission_clamps_do_not_double_count_elapsed_review(monkeypatch):
    async def case():
        clock = [100.0]
        for module in (chat_flags, upload, photo, pairs): monkeypatch.setattr(module, "monotonic", lambda: clock[0])
        h = await Harness.create()
        h.remaining = 550000
        def preview_budget(msg, method): clock[0] = 120; return msg
        h.source_hook = preview_budget
        await h.call()
        saved = h.account.data["chat_settings_work"][photo.FAMILY]
        assert saved["expires"] == 650  # preview admission100 +550, not receipt120 +550
        clock[0] = 500
        h.remaining = 140000
        def final_budget(msg, method): clock[0] = 510; return msg
        h.source_hook = final_budget
        async def hold(request):
            if type(request) is SAVE and request.file_part == 2: clock[0] = 641
        h.native.hook = hold
        failure(await h.call(photo.METHOD), phase="upload_only")
        assert len(h.native.parts) == 3 and not h.native.edits
        # 500+140=640 clamps the final budget. 100+140=240 would wrongly refuse
        # before parts; receipt510+140=650 would wrongly permit the final write.
        await h.close()
    run(case())


def test_preview_rpc60_is_distinct_from_stored600_and_slow_preview_cannot_publish(monkeypatch):
    async def case():
        clock = [100.0]
        for module in (chat_flags, upload, photo, pairs): monkeypatch.setattr(module, "monotonic", lambda: clock[0])
        h = await Harness.create()
        async def elapsed(request):
            if type(request) in FULL: clock[0] = 161
        h.native.hook = elapsed
        failure(await h.call())
        assert h.account.data["chat_settings_work"][photo.FAMILY] is None and not h.native.parts
        await h.close()
    run(case())


def test_old_exact_two_key_removal_stays_separate_and_upload_review_never_authorizes_it():
    async def case():
        h = await Harness.create()
        await h.call()
        with pytest.raises(rpc.PluginError): await remove(h.plugin, h.account, h.native)
        assert not h.native.edits
        # Old verified direct omission path still uses its own original60 proof.
        h.client.side_effect = h.native.__call__
        h.client.get_me.side_effect = h.native.me
        assert (await check(h.plugin, h.account, h.native))["can_remove"] is True
        assert await remove(h.plugin, h.account, h.native) == {}
        assert h.native.removals == 1 and not h.native.edits and not h.native.parts
        assert len(h.source_frames) == 1
        await h.close()
    run(case())


@pytest.mark.parametrize("family", pairs.FAMILIES)
def test_upload_preview_and_all_twelve_families_share_combined64_and_invalidate_both_ways(family):
    async def case():
        h = await Harness.create()
        held = []
        for index in range(64):
            view = {"expires": 10**15}
            held.append(view)
            h.plugin.accounts[f"held-{index}"] = SimpleNamespace(id=f"held-{index}", data={"chat_settings_work": {pairs.FAMILIES[index % len(pairs.FAMILIES)]: view}})
        failure(await h.call())
        assert pairs.proof_count(h.plugin) == 64 and not h.native.parts
        assert all(h.plugin.accounts[f"held-{index}"].data["chat_settings_work"][pairs.FAMILIES[index % len(pairs.FAMILIES)]] is view
            for index, view in enumerate(held))
        for index in range(64): h.plugin.accounts.pop(f"held-{index}")
        await h.call()
        work = h.account.data["chat_settings_work"]
        old = {key: work[key] for key in pairs.FAMILIES}
        work[family] = {"expires": 10**15}
        await h.call()
        assert len(pairs.FAMILIES) == 16 and "folder_rules_view" in pairs.FAMILIES and "pinned_order_view" in pairs.FAMILIES and "chat_leave_view" in pairs.FAMILIES and "clear_view" in pairs.FAMILIES and all(work[key] is None for key in pairs.FAMILIES if key != photo.FAMILY)
        assert work[photo.FAMILY] is not old[photo.FAMILY]
        # Existing public read admission consumes the upload variant as well.
        h.client.side_effect, h.client.get_me.side_effect = h.native.__call__, h.native.me
        await check(h.plugin, h.account, h.native)
        assert work[photo.FAMILY].get("upload") is not True
        failure(await h.call(photo.METHOD), phase="before_remote")
        assert not h.native.parts
        await h.close()
    run(case())


def test_source_snapshot_byte_substitution_and_truthy_tl_ack_are_never_accepted():
    async def case():
        for defect in ("bytes", "truthy-ack"):
            h = await Harness.create()
            await h.call()
            if defect == "bytes": h.data = b"z" * len(h.data)
            else: h.native.part_ack = bytes(tl.DataJSON("{}"))
            failure(await h.call(photo.METHOD), phase="before_remote" if defect == "bytes" else "upload_only")
            assert len(h.native.parts) == (0 if defect == "bytes" else 1) and not h.native.edits
            await h.close()
    run(case())


def test_original_path_is_compared_literally_without_stat_open_or_normalization(monkeypatch):
    async def case():
        import builtins
        import os
        from pathlib import Path
        h = await Harness.create()
        original_open, original_stat, original_resolve = builtins.open, os.stat, Path.resolve
        forbidden = "/synthetic/arbitrary/private/source"
        touched = []
        def opened(path, *args, **kwargs):
            if str(path) == forbidden: touched.append("open"); raise AssertionError("caller path opened")
            return original_open(path, *args, **kwargs)
        def statted(path, *args, **kwargs):
            if str(path) == forbidden: touched.append("stat"); raise AssertionError("caller path statted")
            return original_stat(path, *args, **kwargs)
        def resolved(path, *args, **kwargs):
            if str(path) == forbidden: touched.append("resolve"); raise AssertionError("caller path normalized")
            return original_resolve(path, *args, **kwargs)
        monkeypatch.setattr(builtins, "open", opened)
        monkeypatch.setattr(os, "stat", statted)
        monkeypatch.setattr(Path, "resolve", resolved)
        p = {"account_id": h.account.id, "chat_id": h.native.chat_id, "path": forbidden}
        failure(await h.call(upload.PREVIEW, p))
        assert len(h.source_frames) == 1 and not touched and not h.native.raw_requests
        await h.close()
    run(case())


def test_same_four_actual_settings_slots_hold_upload_and_other_accounts_during_caller_drain():
    async def case():
        from test_group_photo import fixture as old_fixture
        h = await Harness.create()
        held, gates, operations = [], [], []
        for index in range(3):
            _, account, _, n = old_fixture(name=f"held-{index}", plugin=h.plugin)
            entered, gate = asyncio.Event(), asyncio.Event()
            async def block(request, entered=entered, gate=gate):
                if type(request) in FULL: entered.set(); await gate.wait()
            n.request_hook = block
            task = asyncio.create_task(check(h.plugin, account, n))
            await entered.wait()
            held.append(account); gates.append(gate); operations.append(task)
        # A new owner value never heals the three detached old jobs. They still
        # physically occupy the shared pool until their own actual reads end.
        h.plugin.core_api_version = (1, 8, 0)
        h.plugin.init_params = replace(h.plugin.init_params, api_version="1.8.0")
        entered, release = asyncio.Event(), asyncio.Event()
        async def hold(request):
            if type(request) in FULL: entered.set(); await release.wait()
        h.native.hook = hold
        rid = await h.begin(); await entered.wait()
        assert len(h.plugin._chat_settings_pool["accounts"]) == 4
        _, overflow, _, n = old_fixture(name="overflow", plugin=h.plugin)
        with pytest.raises(rpc.Unavailable): await check(h.plugin, overflow, n)
        assert not n.calls
        await h.conn._dispatch(encode_frame({"jsonrpc": "2.0", "method": "$/cancelRequest", "params": {"id": rid}}))
        await asyncio.sleep(0)
        assert rid not in h.responses and len(h.plugin._chat_settings_pool["accounts"]) == 4
        for gate in gates: gate.set()
        release.set()
        await asyncio.gather(*operations, return_exceptions=True)
        failure(await h.wait(rid))
        await h.close()
    run(case())


@pytest.mark.parametrize("denial", ["ChatAdminRequiredError", "ChannelPrivateError", "ChatNotModifiedError"])
def test_only_genuine_exact_final_denials_are_definite_and_never_equal_image_success(denial):
    async def case():
        from telethon import errors as tg
        h = await Harness.create()
        await h.call()
        original = h.native.body
        async def body(request):
            if type(request) is EDIT:
                raise getattr(tg, denial)(request)
            return await original(request)
        h.native.body = body
        data = failure(await h.call(photo.METHOD))
        assert data["code"] == "FORBIDDEN" and "outcome" not in data and "group_photo_upload" not in data
        assert h.account.data["chat_settings_work"][photo.FAMILY] is None
        await h.close()
    run(case())


@pytest.mark.parametrize("method", ["ping", upload.PREVIEW, photo.METHOD])
def test_duplicate_host_parent_cannot_overwrite_original_context_or_emit_early_completion(method):
    async def case():
        h = await Harness.create()
        await h.call()
        entered, release = asyncio.Event(), asyncio.Event()
        async def hold(request):
            if type(request) is SAVE and request.file_part == 0: entered.set(); await release.wait()
        h.native.hook = hold
        rid = await h.begin(photo.METHOD); await entered.wait()
        original = h.conn._inflight[rid]
        await h.conn._dispatch(encode_frame({"jsonrpc": "2.0", "id": rid, "method": method,
            "params": {} if method == "ping" else {"account_id": h.account.id, "chat_id": h.native.chat_id, "path": h.path}}))
        await asyncio.sleep(0)
        assert rid not in h.responses and h.conn._inflight[rid] is original
        assert h.account.data["sync_lock"].locked()
        release.set()
        failure(await h.wait(rid), phase="upload_only")
        await original[0]
        assert rid not in h.conn._inflight
        assert sum(row.get("id") == rid and "method" not in row for row in h.frames) == 1
        assert len(h.native.parts) == 1 and not h.native.edits
        await h.close()
    run(case())


def collision_frame(h, rid, kind):
    msg = {"jsonrpc": "2.0", "id": rid, "method": "ping" if kind == "ping" else photo.METHOD,
        "params": {} if kind == "ping" else {"account_id": h.account.id, "chat_id": h.native.chat_id, "path": h.path}}
    if kind == "malformed":
        msg["params"]["extra"] = True
    return encode_frame(msg)


@pytest.mark.parametrize("method", [upload.PREVIEW, photo.METHOD])
@pytest.mark.parametrize("duplicate", ["ping", "photo", "malformed"])
def test_actual_dispatch_queued_photo_collision_keeps_same_context_and_sole_completion(method, duplicate):
    async def case():
        h = await Harness.create()
        if method == photo.METHOD:
            await h.call()
        sources, requests = len(h.source_frames), len(h.native.raw_requests)
        rid = await h.begin(method)
        original = h.conn._inflight[rid]
        tasks = asyncio.all_tasks()
        assert original[1].account is None and not h.plugin._photo_boundary.parents
        # Deliberately NO yield to _serve between the two real dispatches.
        await h.conn._dispatch(collision_frame(h, rid, duplicate))
        assert h.conn._inflight[rid] is original and original[1].cancelled
        assert asyncio.all_tasks() == tasks and rid not in h.responses
        assert len(h.source_frames) == sources and len(h.native.raw_requests) == requests
        await original[0]
        failure(await h.wait(rid))
        assert rid not in h.conn._inflight
        assert len(h.source_frames) == sources and len(h.native.raw_requests) == requests
        assert sum(row.get("id") == rid and "method" not in row for row in h.frames) == 1
        await h.close()
    run(case())


@pytest.mark.parametrize("method", [upload.PREVIEW, photo.METHOD])
@pytest.mark.parametrize("duplicate", ["ping", "photo", "malformed"])
@pytest.mark.parametrize("written", [False, True])
def test_actual_dispatch_response_write_cleanup_photo_collision_retains_original_response_owner(method, duplicate, written):
    async def case():
        h = await Harness.create()
        if method == photo.METHOD:
            await h.call()
        entered, release = asyncio.Event(), asyncio.Event()
        rid = h.next_id
        original_write = h.conn._write
        async def hold_response(data):
            msg = json.loads(data)
            if msg.get("id") == rid and "method" not in msg:
                if written:
                    await original_write(data)
                entered.set()
                await release.wait()
                if not written:
                    await original_write(data)
                return
            await original_write(data)
        h.conn._write = hold_response
        assert await h.begin(method) == rid
        original = h.conn._inflight[rid]
        await entered.wait()
        # perform has ended; the real SDK still owns its response and context.
        assert not h.plugin._photo_boundary.parents and original[1]._timeout is None
        assert not h.tasks and not h.conn._pending
        assert h.plugin._chat_settings_pool["accounts"] == set()
        sources, requests = len(h.source_frames), len(h.native.raw_requests)
        tasks = asyncio.all_tasks()
        await h.conn._dispatch(collision_frame(h, rid, duplicate))
        assert h.conn._inflight[rid] is original and original[1].cancelled
        assert not original[0].done() and asyncio.all_tasks() == tasks
        assert (rid in h.responses) is written
        assert len(h.source_frames) == sources and len(h.native.raw_requests) == requests
        release.set()
        await original[0]
        assert "result" in await h.wait(rid)  # original already-computed response only
        assert rid not in h.conn._inflight
        assert sum(row.get("id") == rid and "method" not in row for row in h.frames) == 1
        await h.close()
    run(case())


def test_source30_alarm_revokes_but_does_not_cancel_or_complete_actual_callback(monkeypatch):
    async def case():
        h = await Harness.create()
        await h.call()
        h.source_gate = asyncio.Event()
        original_wait, alarms = asyncio.wait, []
        async def alarm(tasks, *, timeout=None, **kwargs):
            if timeout is not None and 29 <= timeout <= 30:
                alarms.append(timeout)
                await asyncio.sleep(0)
                return set(), set(tasks)
            return await original_wait(tasks, timeout=timeout, **kwargs)
        monkeypatch.setattr(asyncio, "wait", alarm)
        rid = await h.begin(photo.METHOD)
        while len(h.source_frames) < 2: await asyncio.sleep(0)
        await asyncio.sleep(0)
        assert alarms and rid not in h.responses and h.conn._pending
        assert h.account.data["sync_lock"].locked()
        h.source_gate.set()
        failure(await h.wait(rid), phase="before_remote")
        assert not h.native.parts and not h.native.edits
        await h.close()
    run(case())


def test_cancelled_raw_future_never_fabricates_settlement_before_known_process_exit(tmp_path):
    import os
    from pathlib import Path
    import subprocess
    import sys
    root = Path(__file__).resolve().parents[1]
    bootstrap = r'''
import asyncio, os, sys
sys.addaudithook(lambda event, args: (_ for _ in ()).throw(AssertionError("network")) if event == "socket.connect" else None)
sys.path.insert(0, "tests")
from group_photo_upload_native import Harness, SAVE
from telegram_plugin import group_photo as photo
async def main():
    h = await Harness.create()
    await h.call()
    entered, release = asyncio.Event(), asyncio.Event()
    async def hold(request):
        if type(request) is SAVE: entered.set(); await release.wait()
    h.native.hook = hold
    rid = await h.begin(photo.METHOD)
    await entered.wait()
    actual = h.sent_states[-1]
    assert type(actual.request) is SAVE
    actual.future.cancel()
    await asyncio.sleep(0); await asyncio.sleep(0)
    assert rid not in h.responses and h.account.data["sync_lock"].locked()
    assert h.tasks  # original receiver coroutine still running
    release.set()
    await asyncio.gather(*tuple(h.tasks), return_exceptions=True)
    await asyncio.sleep(0); await asyncio.sleep(0)
    assert rid not in h.responses and h.account.data["sync_lock"].locked()
    assert h.plugin._chat_settings_pool["accounts"] == {h.account.id}
    print("actual-receiver-ended-parent-still-draining", flush=True)
    os._exit(0)  # genuine termination of the owned process and all its tasks
asyncio.run(main())
'''
    result = subprocess.run([sys.executable, "-c", bootstrap], cwd=root,
        env={**os.environ, "HOME": str(tmp_path / "isolated-home")},
        capture_output=True, text=True, timeout=15)
    assert result.returncode == 0, result.stderr
    assert result.stdout.strip() == "actual-receiver-ended-parent-still-draining"
