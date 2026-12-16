"""Original native file upload, delayed write, and scheduled queue provenance."""
import asyncio
import os
from dataclasses import replace
from datetime import UTC, datetime, timedelta
from types import SimpleNamespace

import pytest
from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.wire import to_wire
from telethon import functions as fn, types as tl
from telethon.tl.core.rpcresult import RpcResult

from stub import document, photo
from telegram_plugin import scheduled
from telegram_plugin.scheduled_create import ATTACHMENT_APIS, FILE_CAPABILITY, observe_native_api
from test_round_video_transport import unknown
from test_scheduled_create import CHAT, WHEN, harness
from test_uploads import fixture_mp4
from test_wire import ROOT, core, start


class NativeClient(SimpleNamespace):
    async def __call__(self, request):
        return await self._sender.send(request)


def fixture(tmp_path, kind="document"):
    value = harness(tmp_path)
    filename, content = {
        "photo": ("image.jpg", b"\xff\xd8\xfftest"),
        "document": ("report.bin", b"fixture"),
        "video": ("clip.mp4", fixture_mp4()),
    }[kind]
    value.path = tmp_path / filename
    value.path.write_bytes(content)
    value.client = NativeClient(**vars(value.client))
    value.account.data["client"] = value.client
    value.plugin._load_manifest(ROOT)
    value.plugin.init_params = dto.InitializeParams(
        api_version="1.19.0", core_version="fixture", plugin_dir=str(ROOT), locale="en-US", log_level="debug")
    value.plugin.core_api_version = (1, 19, 0)
    value.plugin._scheduled_attachment_apis[FILE_CAPABILITY] = observe_native_api(value.plugin, ATTACHMENT_APIS[FILE_CAPABILITY])
    value.plugin.capabilities[FILE_CAPABILITY] = True
    params = dto.MessagesSendFileParams(
        account_id=value.account.id, chat_id=CHAT, path=str(value.path), kind=kind,
        topic_id="42", reply_to=dto.ReplyTarget(message_id="7"),
        caption="😀literal", entities=[dto.Entity(type="bold", offset=2, length=7)],
        silent=True, spoiler=True, schedule_at=WHEN)
    return value, params


async def respond(current, request_id, value, trailing=False):
    encoded = bytes(value) + (b"x" if trailing else b"")
    await current.sender._handle_rpc_result(SimpleNamespace(obj=RpcResult(request_id, encoded, None)))


async def prepare(current, wire, params):
    mid, request = current.read_packet(await wire.packet(0))
    assert type(request) is fn.messages.UploadMediaRequest and request.peer == tl.InputPeerChannel(8, 765)
    uploaded = request.media
    assert uploaded.spoiler is True and uploaded.ttl_seconds is None
    if params.kind == "photo":
        assert type(uploaded) is tl.InputMediaUploadedPhoto
        stored = tl.MessageMediaPhoto(photo=photo())
    else:
        assert type(uploaded) is tl.InputMediaUploadedDocument
        assert bool(uploaded.force_file) == (params.kind == "document")
        assert uploaded.attributes[0] == tl.DocumentAttributeFilename(current.path.name)
        stored = tl.MessageMediaDocument(document=document(*uploaded.attributes, mime=uploaded.mime_type,
                                                            size=current.path.stat().st_size))
    assert len(current.held) == 1 and not current.held[0].closed
    await respond(current, mid, stored)
    stored.spoiler = True
    return stored


@pytest.mark.parametrize("damage", [None, "photo-short", "video", "hard-link", "normal", "mixed", "missing", "duplicate",
    "wrong-random", "wrong-peer", "wrong-topic", "wrong-date", "wrong-caption", "wrong-spoiler",
    "wrong-media", "wrong-filename", "rich-message", "rich-quote", "todo-reply", "poll-reply",
    "already-sent", "removed", "lost", "trailing"])
def test_original_scheduled_file_and_exact_upload_identity(tmp_path, damage):
    async def scenario():
        kind = {"photo-short": "photo", "video": "video"}.get(damage, "document")
        current, params = fixture(tmp_path, kind)
        if damage == "hard-link":
            os.link(current.path, tmp_path / "linked-report.bin")
        sender = current.sender
        wire = current.connect()
        task = asyncio.create_task(current.plugin.send_file(current.account, params))
        try:
            media = await prepare(current, wire, params)
            mid, original = current.read_packet(await wire.packet(1))
            assert type(original) is fn.messages.SendMediaRequest
            assert original.peer == tl.InputPeerChannel(8, 765) and original.schedule_date == WHEN
            assert original.message == params.caption and original.entities == [tl.MessageEntityBold(2, 7)]
            assert original.silent and original.media.spoiler
            assert (original.reply_to.top_msg_id, original.reply_to.reply_to_msg_id) == (42, 7)
            assert type(original.media) is (tl.InputMediaPhoto if kind == "photo" else tl.InputMediaDocument)
            expected_media_id = (media.photo if kind == "photo" else media.document).id
            assert original.media.id.id == expected_media_id
            state = sender._pending_state[mid]
            assert state.request.random_id == original.random_id

            header = tl.MessageReplyHeader(reply_to_msg_id=7, reply_to_top_id=42, forum_topic=True)
            raw = tl.Message(71, tl.PeerChannel(8), WHEN, original.message, out=True, silent=True,
                reply_to=header, entities=original.entities, media=media)
            mapping = tl.UpdateMessageID(71, original.random_id)
            queued = tl.UpdateNewScheduledMessage(raw)
            normal = tl.UpdateNewChannelMessage(raw, 1, 1)
            rows = [mapping, queued]
            if damage == "normal":
                rows = [mapping, normal]
            elif damage == "mixed":
                rows.append(normal)
            elif damage == "missing":
                rows.pop()
            elif damage == "duplicate":
                rows.append(queued)
            elif damage == "wrong-random":
                mapping.random_id += 1
            elif damage == "wrong-peer":
                raw.peer_id = tl.PeerChannel(9)
            elif damage == "wrong-topic":
                header.reply_to_top_id = 43
            elif damage == "wrong-date":
                raw.date += timedelta(seconds=1)
            elif damage == "wrong-caption":
                raw.message = "different"
            elif damage == "wrong-spoiler":
                media.spoiler = False
            elif damage == "wrong-media":
                media.document.id += 1
            elif damage == "wrong-filename":
                media.document.attributes = [tl.DocumentAttributeFilename("other.bin")]
            elif damage == "rich-message":
                raw.rich_message = tl.RichMessage([tl.PageBlockParagraph(tl.TextPlain("Extra content"))], [], [])
            elif damage == "rich-quote":
                header.quote_rich = [tl.TextPlain("Quoted content")]
            elif damage == "todo-reply":
                header.todo_item_id = 19
            elif damage == "poll-reply":
                header.poll_option = b"choice"
            elif damage == "already-sent":
                raw.from_scheduled = True
            elif damage == "removed":
                rows.append(tl.UpdateDeleteScheduledMessages(tl.PeerChannel(8), [71]))

            if damage == "lost":
                # The native bad-salt handler requeues the exact same request.
                await sender._handle_bad_server_salt(SimpleNamespace(obj=tl.BadServerSalt(mid, 1, 48, 123)))
                assert state in sender._send_queue._deque
                await sender._disconnect()
            else:
                ack = tl.UpdateShort(queued, WHEN) if damage == "photo-short" else tl.Updates(rows, [], [], WHEN, 0)
                await respond(current, mid, ack, trailing=damage == "trailing")
                if damage != "trailing":
                    assert sender._updates_queue.get_nowait()._self_outgoing is True
            if damage in (None, "photo-short", "video", "hard-link"):
                item = to_wire(await asyncio.wait_for(task, 1))["message"]
                assert (item["id"], item["chat_id"], item["topic_id"]) == ("71", CHAT, "42")
                assert item["is_scheduled"] is True and item["sent_at"] == WHEN.strftime("%Y-%m-%dT%H:%M:%S.000Z")
                assert item["direction"] == "out" and item["text"] == params.caption and item["silent"] is True
                assert item["entities"] == to_wire(params.entities) and item["reply_to"] == {"message_id": "7"}
                assert item["media"]["kind"] == kind and item["media"]["has_spoiler"] is True
                assert current.held[0].closed
            else:
                await unknown(task, current.held)
            assert len(wire.packets) == 2
            current.client.get_messages.assert_not_awaited()
            current.account.messages_upsert.assert_not_awaited()
            if damage == "lost":
                replacement = current.connect()
                sender.send(fn.help.GetConfigRequest())
                _, following = current.read_packet(await replacement.packet(0))
                assert type(following) is fn.help.GetConfigRequest and len(replacement.packets) == 1
                assert state not in sender._pending_state.values()
        finally:
            await sender._disconnect()
            await asyncio.gather(task, return_exceptions=True)

    asyncio.run(scenario())


@pytest.mark.parametrize("change", ["account", "date", "peer", "video-note", "ttl", "core", "plugin", "manifest"])
def test_scheduled_file_bad_intent_never_uploads_or_writes(tmp_path, change):
    async def scenario():
        current, original = fixture(tmp_path)
        wire = current.connect()
        params = original
        error = rpc.InvalidParams
        if change == "account":
            params = replace(params, account_id="another")
        elif change == "date":
            params = replace(params, schedule_at=datetime.fromtimestamp(scheduled.ONLINE, UTC))
        elif change == "peer":
            current.client.get_input_entity.return_value = tl.InputPeerChannel(9, 765)
            error = rpc.Internal
        elif change == "video-note":
            params, error = replace(params, kind="video_note"), rpc.NotSupported
        elif change == "ttl":
            params, error = replace(params, ttl_seconds=4), rpc.NotSupported
        elif change == "core":
            current.plugin.init_params.api_version, error = "1.19.0-rc.1", rpc.NotSupported
        elif change == "plugin":
            current.plugin.api_version, error = "1.18.0", rpc.NotSupported
        elif change == "manifest":
            current.plugin.manifest.api_version, error = "1.18.0", rpc.NotSupported
        try:
            with pytest.raises(error):
                await current.plugin.send_file(current.account, params)
            assert not wire.packets and not current.held
            current.account.progress.assert_not_awaited()
        finally:
            await current.sender._disconnect()

    asyncio.run(scenario())


@pytest.mark.parametrize("change", ["expired", "replaced", "modified", "mtime-restored", "core", "plugin", "manifest"])
def test_scheduled_file_rechecks_original_inputs_at_physical_handoff(tmp_path, monkeypatch, change):
    async def scenario():
        current, params = fixture(tmp_path)
        sender = current.sender
        wire = current.connect()
        expired = False
        valid_date = scheduled.date_for_write

        def date_for_write(value):
            if expired:
                raise rpc.InvalidParams(field="schedule_at")
            return valid_date(value)

        monkeypatch.setattr(scheduled, "date_for_write", date_for_write)
        task = asyncio.create_task(current.plugin.send_file(current.account, params))
        try:
            await wire.packet(0)
            # The upload registration has a physical packet stuck in drain.
            # Keep an ordinary predecessor in the connection queue so the
            # delayed request must wait in the native packer.
            sender.send(fn.help.GetConfigRequest())
            await current.until(lambda: sender._connection._send_queue.full())
            await prepare(current, wire, params)
            state = await current.until(lambda: next((state for state in sender._send_queue._deque
                                      if type(state.request) is fn.messages.SendMediaRequest), None))
            if change == "expired":
                expired = True
            elif change == "replaced":
                current.plugin.accounts[current.account.id] = SimpleNamespace(id=current.account.id)
            elif change == "core":
                current.plugin.init_params.api_version = "1.19.0-rc.1"
            elif change == "plugin":
                current.plugin.api_version = "1.18.0"
            elif change == "manifest":
                current.plugin.manifest.api_version = "1.18.0"
            elif change == "mtime-restored":
                previous = current.path.stat()
                current.path.write_bytes(b"changed")
                os.utime(current.path, ns=(previous.st_atime_ns, previous.st_mtime_ns))
                changed = current.path.stat()
                assert (changed.st_size, changed.st_mtime_ns) == (previous.st_size, previous.st_mtime_ns)
                assert changed.st_ctime_ns != previous.st_ctime_ns
            else:
                with current.path.open("ab") as source:
                    source.write(b"x")
            wire.flush.set()
            await unknown(task, current.held)
            assert type(current.read_packet(await wire.packet(1))[1]) is fn.help.GetConfigRequest
            assert len(wire.packets) == 2 and state.msg_id is None and state not in sender._pending_state.values()
            current.account.messages_upsert.assert_not_awaited()
        finally:
            await sender._disconnect()
            await asyncio.gather(task, return_exceptions=True)

    asyncio.run(scenario())


@pytest.mark.parametrize("core,api,enabled", [
    ("default", "1.18.0", False), ("default", "1.19.0-rc.1", False),
    ("default", "1.20.0-alpha", False),
    ("legacy", "1.19.0", False), ("default", "1.19.0", True),
], indirect=["core"])
def test_scheduled_file_capability_requires_compatible_core_and_plugin(core, tmp_path, api, enabled):
    capabilities = core.initialize(api_version=api)["capabilities"]
    assert capabilities["send.schedule"] is True and (capabilities.get(FILE_CAPABILITY) is True) == enabled
    start(core)
    selected = tmp_path / "report.bin"
    selected.write_bytes(b"fixture")
    error = core.error("messages.send_file", {"account_id": "a", "chat_id": "17", "path": str(selected),
                                            "schedule_at": WHEN.isoformat()})["data"]
    if enabled:
        # This stdio fixture has no pinned native writer; it cannot fall
        # back to the ordinary upload path even under compatible negotiation.
        assert error["code"] == "UNAVAILABLE"
    else:
        assert error == {"code": "NOT_SUPPORTED", "capability": FILE_CAPABILITY}
