"""Bounded scheduled identities, one-attempt writes, confirmations and ownership."""
import asyncio
import copy
from datetime import UTC, datetime, timedelta
from types import SimpleNamespace
from unittest.mock import AsyncMock

import pytest
from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.registry import METHODS
from contact_hub_sdk.wire import to_wire
from telethon import errors as tg, functions, types as tl

from scheduled_native import Native, NOW, OLD_LINK, PLANNED, codec, formatted_preview_row, photo, preview, row
from telegram_plugin import scheduled, sync
from telegram_plugin.plugin import TelegramPlugin
from test_wire import core, start

CHAT = "-1000000000008"
WRITES = (functions.messages.EditMessageRequest, functions.messages.DeleteScheduledMessagesRequest,
          functions.messages.SendScheduledMessagesRequest)


def fixture(name="a", plugin=None):
    native = Native()
    client = AsyncMock(side_effect=native.__call__)
    client.get_me.side_effect = native.get_me
    client.get_input_entity.side_effect = native.entity
    owner = SimpleNamespace(id=name, running=True, state="connected", data={"client": client})
    plugin = plugin or TelegramPlugin()
    plugin.accounts[name] = owner
    return plugin, owner, client, native


async def listing(plugin, owner, chat=CHAT):
    return await plugin.scheduled_list(owner, dto.ChatParams(account_id=owner.id, chat_id=chat))


async def mutation(plugin, owner, kind, **changes):
    if kind == "edit":
        params = dict(account_id=owner.id, chat_id=CHAT, message_id="30", text="New 😀 <literal>")
        params.update(changes)
        return await plugin.scheduled_edit(owner, dto.ScheduledEditParams(**params))
    params = dict(account_id=owner.id, chat_id=CHAT, message_ids=["30"])
    params.update(changes)
    return await getattr(plugin, "scheduled_" + kind)(owner, dto.ChatMessagesParams(**params))


def writes(native):
    return [request for request in native.calls if isinstance(request, WRITES)]


def test_list_complete_scheduled_provenance_marked_peer_and_readonly_rows():
    async def run():
        plugin, owner, client, native = fixture()
        native.rows[31] = row(31, entities=[tl.MessageEntityBold(0, 3)])
        native.rows[32] = row(32, date=datetime.fromtimestamp(scheduled.ONLINE, UTC))
        # MessageMediaEmpty becomes None in Telethon's real Message decoder;
        # use actual opaque media that survives the transport boundary.
        native.rows[33] = row(33, media=tl.MessageMediaUnsupported())
        native.rows[34] = row(34, ttl_period=60)
        native.rows[35] = formatted_preview_row(35)
        native.rows[36] = row(36, message="", media=photo())
        native.rows[37] = row(37, schedule_repeat_period=3600)
        native.rows[38] = row(38, via_business_bot_id=99)
        native.rows[39] = row(39, grouped_id=12, media=photo())
        native.rows[40] = row(40, media=tl.MessageMediaDocument(document=tl.Document(
            20, 21, b"sample", NOW, "application/octet-stream", 12, 1, [])))
        result = to_wire(await listing(plugin, owner))
        assert len(result["messages"]) == 11
        assert all(item["chat_id"] == CHAT and item["is_scheduled"] is True for item in result["messages"])
        facts = [item["ext"]["telegram"] for item in result["messages"]]
        assert facts == [{"scheduled_manageable": manage, "scheduled_editable": edit} for manage, edit in (
            (True, True), (True, True), (False, False), (False, False), (False, False),
            (True, True), (True, False), (False, False), (False, False), (False, False),
            (True, False))]
        assert result["messages"][0]["text"] == "Literal <scheduled> 😀"
        assert result["messages"][3]["media"] == {"kind": "other", "has_spoiler": False}
        assert "media" not in result["messages"][5] and "entities" not in result["messages"][5]
        assert result["messages"][6]["media"] == {"kind": "photo", "has_spoiler": False}
        assert result["messages"][10]["media"] == {"kind": "document", "has_spoiler": False}
        assert isinstance(native.calls[0], functions.messages.GetScheduledHistoryRequest)
        assert native.calls[0].peer == tl.InputPeerChannel(8, 0) and native.calls[0].hash == 0
        assert client.get_me.await_count == 2 and not writes(native)
        # No ordinary lookup, events, fake row keys or delivery receipt.
        assert all(isinstance(req, functions.messages.GetScheduledHistoryRequest) for req in native.calls)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("mode", ["duplicate", "foreign", "overflow", "bytes", "missing_date", "prefix", "hash"])
def test_list_refuses_incomplete_or_invalid_whole_queue_and_revokes_old_view(mode):
    async def run():
        plugin, owner, _, native = fixture()
        await listing(plugin, owner)
        async def hook(request, result):
            if isinstance(request, functions.messages.GetScheduledHistoryRequest):
                if mode == "duplicate": result.messages *= 2
                elif mode == "foreign": result.messages[0].peer_id = tl.PeerChannel(9)
                elif mode == "overflow": result.messages = [row(i) for i in range(1, 130)]
                elif mode == "bytes": result.messages[0].message = "x" * (scheduled.MAX_BYTES + 1)
                elif mode == "missing_date": result.messages[0].date = None
                elif mode == "prefix": return tl.messages.MessagesSlice(2, result.messages, [], [], [])
                elif mode == "hash": return tl.messages.MessagesNotModified(1)
            return result
        native.hook = hook
        with pytest.raises(rpc.PluginError): await listing(plugin, owner)
        assert owner.data["scheduled_work"]["view"] is None
        with pytest.raises(rpc.PluginError): await mutation(plugin, owner, "delete")
        assert not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("shape", ["text", "date", "both"])
def test_edit_uses_concrete_date_and_exact_scheduled_confirmation(shape):
    async def run():
        plugin, owner, _, native = fixture()
        await listing(plugin, owner)
        target = PLANNED + timedelta(hours=1)
        result = to_wire(await mutation(plugin, owner, "edit", text=None if shape == "date" else "New 😀 <literal>",
                                       schedule_at=None if shape == "text" else target))["message"]
        request, = writes(native)
        assert request.peer == tl.InputPeerChannel(8, 0) and request.id == 30
        assert request.schedule_date == (PLANNED if shape == "text" else target)
        assert request.message == (None if shape == "date" else "New 😀 <literal>")
        assert request.entities == (None if shape == "date" else [])
        assert request.no_webpage is False
        assert result["text"] == ("Literal <scheduled> 😀" if shape == "date" else "New 😀 <literal>")
        assert result["is_scheduled"] is True and result["chat_id"] == CHAT
        assert sum(isinstance(req, functions.messages.GetScheduledMessagesRequest) for req in native.calls) == 2
        assert not any(isinstance(req, (functions.messages.GetMessagesRequest, functions.channels.GetMessagesRequest)) for req in native.calls)
        with pytest.raises(rpc.PluginError): await mutation(plugin, owner, "edit")
        assert len(writes(native)) == 1
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("same_text", [False, True])
def test_time_only_preserves_exact_formatted_preview_and_reply(same_text):
    async def run():
        plugin, owner, _, native = fixture()
        original = formatted_preview_row()
        native.rows[30] = copy.deepcopy(original)
        await listing(plugin, owner)
        target = PLANNED + timedelta(hours=1)
        result = await mutation(plugin, owner, "edit", schedule_at=target,
                                text=original.message if same_text else None)
        request, = writes(native)
        assert request.schedule_date == target
        assert request.message is None and request.entities is None and request.media is None
        assert request.invert_media is True and request.no_webpage is False
        assert result.message.text == original.message and result.message.sent_at == target
        original.date, original.edit_date = target, NOW
        assert bytes(native.rows[30]) == bytes(original)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("media_variant", ["absent", "decoded_empty", "explicit_empty", "changed_empty", "unexpected_preview"])
def test_time_only_preserves_observed_link_suppression(media_variant):
    async def run():
        plugin, owner, _, native = fixture()
        original = row(message=OLD_LINK, entities=[tl.MessageEntityUrl(0, len(OLD_LINK))])
        if media_variant != "absent":
            original.media = tl.MessageMediaEmpty()
        if media_variant == "decoded_empty":
            original.message = "Visit this page"
            original.entities = [tl.MessageEntityTextUrl(0, len(original.message), OLD_LINK)]
        assert codec(original).media is None
        native.rows[30] = copy.deepcopy(original)
        target = PLANNED + timedelta(hours=1)

        async def hook(request, result):
            if isinstance(request, functions.messages.EditMessageRequest):
                if media_variant == "unexpected_preview":
                    native.rows[30].media = preview(OLD_LINK)
            elif media_variant in ("explicit_empty", "changed_empty"):
                # The pinned decoder normalizes an empty constructor. Also
                # exercise a boundary that exposes the explicit TL object.
                for message in result.messages:
                    if media_variant == "explicit_empty" or message.date == PLANNED:
                        message.media = tl.MessageMediaEmpty()
            return result

        native.hook = hook
        observed, = (await listing(plugin, owner)).messages
        assert observed.media is None
        assert observed.ext["telegram"] == {"scheduled_manageable": True, "scheduled_editable": True}
        if media_variant in ("changed_empty", "unexpected_preview"):
            with pytest.raises(rpc.PluginError) as error:
                await mutation(plugin, owner, "edit", text=None, schedule_at=target)
            assert error.value.data["outcome"] == "unknown" and error.value.data["retry_safe"] is False
        else:
            result = await mutation(plugin, owner, "edit", text=None, schedule_at=target)
            assert result.message.text == original.message and result.message.sent_at == target
            original.date, original.edit_date = target, NOW
            assert bytes(native.rows[30]) == bytes(original)
        request, = writes(native)
        assert request.no_webpage is True
        assert request.message is None and request.entities is None and request.media is None
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("field", ["entities", "media"])
def test_time_only_mismatched_formatted_preview_readback_is_unknown(field):
    async def run():
        plugin, owner, _, native = fixture()
        native.rows[30] = formatted_preview_row()
        await listing(plugin, owner)

        async def hook(request, result):
            if isinstance(request, functions.messages.EditMessageRequest):
                setattr(native.rows[30], field, None)
            return result

        native.hook = hook
        with pytest.raises(rpc.PluginError) as error:
            await mutation(plugin, owner, "edit", text=None, schedule_at=PLANNED + timedelta(hours=1))
        assert error.value.data["outcome"] == "unknown" and len(writes(native)) == 1
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("outcome", ["no_preview", "automatic", "previously_suppressed", "unrelated", "manual", "formatting", "split_emoji"])
def test_replacement_checks_default_preview_and_unformatted_readback(outcome):
    async def run():
        plugin, owner, _, native = fixture()
        native.rows[30] = formatted_preview_row()
        if outcome == "previously_suppressed":
            native.rows[30].media = tl.MessageMediaEmpty()
        await listing(plugin, owner)
        link = "https://example.test/new"
        text = f"😀 {link}"

        async def hook(request, result):
            if isinstance(request, functions.messages.EditMessageRequest) and outcome != "no_preview":
                current = native.rows[30]
                current.entities = [tl.MessageEntityUrl(1 if outcome == "split_emoji" else 3, len(link))]
                if outcome == "formatting":
                    current.entities.append(tl.MessageEntityBold(0, 2))
                current.media = preview(OLD_LINK if outcome == "unrelated" else link, manual=outcome == "manual")
            return result

        native.hook = hook
        if outcome in ("no_preview", "automatic", "previously_suppressed"):
            result = await mutation(plugin, owner, "edit", text=text)
            assert result.message.text == text and result.message.sent_at == PLANNED
        else:
            with pytest.raises(rpc.PluginError) as error:
                await mutation(plugin, owner, "edit", text=text)
            assert error.value.data["outcome"] == "unknown" and error.value.data["retry_safe"] is False
        request, = writes(native)
        assert request.message == text and request.entities == [] and request.media is None
        assert request.no_webpage is False and request.invert_media is False
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("changes", [{"text": None}, {"text": ""}, {"entities": [dto.Entity(type="bold", offset=0, length=1)]},
    {"text": None, "entities": []}, {"schedule_at": datetime.fromtimestamp(scheduled.ONLINE, UTC)},
    {"schedule_at": NOW + timedelta(seconds=30)}, {"schedule_at": PLANNED.replace(microsecond=1)}])
def test_edit_invalid_or_unsupported_options_never_dispatch(changes):
    async def run():
        plugin, owner, _, native = fixture()
        await listing(plugin, owner)
        with pytest.raises(rpc.PluginError): await mutation(plugin, owner, "edit", **changes)
        assert not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("change", ["text", "peer", "missing", "entities", "preview", "ttl", "raw_event", "restart"])
def test_original_view_fences_changed_preflight_and_no_history_identity_authority(change):
    async def run():
        plugin, owner, client, native = fixture()
        await listing(plugin, owner)
        if change == "text": native.rows[30].message = "Another client's change"
        elif change == "peer": native.rows[30].peer_id = tl.PeerChannel(9)
        elif change == "missing": native.rows.clear()
        elif change == "entities": native.rows[30].entities = [tl.MessageEntityBold(0, 2)]
        elif change == "preview": native.rows[30].media = preview(OLD_LINK)
        elif change == "ttl": owner.data["scheduled_work"]["view"]["expires"] = 0
        elif change == "raw_event": await sync.raw_update(owner, tl.UpdateDeleteScheduledMessages(tl.PeerChannel(8), [30]), client)
        else: scheduled.invalidate(owner); owner.data["scheduled_ready"] = True
        with pytest.raises(rpc.PluginError): await mutation(plugin, owner, "delete")
        assert not writes(native) and not hasattr(owner, "messages_deleted")
        assert owner.data["scheduled_work"]["view"] is None
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("kind", ["delete", "send_now"])
def test_delete_and_send_only_confirm_matching_scheduled_ack(kind):
    async def run():
        plugin, owner, _, native = fixture()
        await listing(plugin, owner)
        assert to_wire(await mutation(plugin, owner, kind)) == {}
        request, = writes(native)
        assert request.id == [30] and request.peer == tl.InputPeerChannel(8, 0)
        assert sum(isinstance(req, functions.messages.GetScheduledMessagesRequest) for req in native.calls) == 1
        assert all(not isinstance(req, (functions.messages.GetMessagesRequest, functions.channels.GetMessagesRequest)) for req in native.calls)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("kind", ["delete", "send_now"])
@pytest.mark.parametrize("content", ["formatted_preview", "photo"])
def test_manage_original_preview_or_media_with_independent_edit_gate(kind, content):
    async def run():
        plugin, owner, _, native = fixture()
        native.rows[30] = formatted_preview_row() if content == "formatted_preview" else row(message="", media=photo())
        await listing(plugin, owner)
        if content == "photo":
            with pytest.raises(rpc.NotSupported):
                await mutation(plugin, owner, "edit", text=None, schedule_at=PLANNED + timedelta(hours=1))
            assert not writes(native)
            await listing(plugin, owner)
        assert to_wire(await mutation(plugin, owner, kind)) == {}
        request, = writes(native)
        assert request.id == [30] and request.peer == tl.InputPeerChannel(8, 0)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("empty", [False, True])
def test_delete_valid_ack_can_confirm_exact_scheduled_absence(empty):
    async def run():
        plugin, owner, _, native = fixture()
        await listing(plugin, owner)
        native.ack = tl.UpdatesTooLong()
        native.missing_empty = empty
        assert to_wire(await mutation(plugin, owner, "delete")) == {}
        assert sum(isinstance(req, functions.messages.GetScheduledMessagesRequest) for req in native.calls) == 2
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("mode", ["no_mapping", "wrong_peer", "bad_length", "duplicate", "wrong_id", "bad_real", "ambiguous"])
def test_sendnow_missing_or_bad_association_is_unknown_never_inferred_from_absence(mode):
    async def run():
        plugin, owner, _, native = fixture()
        await listing(plugin, owner)
        removal = tl.UpdateDeleteScheduledMessages(tl.PeerChannel(8), [30], sent_messages=[930])
        if mode == "no_mapping": removal.sent_messages = None
        elif mode == "wrong_peer": removal.peer = tl.PeerChannel(9)
        elif mode == "bad_length": removal.sent_messages = []
        elif mode == "duplicate": removal.messages, removal.sent_messages = [30, 30], [930, 931]
        elif mode == "wrong_id": removal.messages = [31]
        elif mode == "bad_real": removal.sent_messages = [0]
        native.ack = tl.Updates([removal, copy.deepcopy(removal)] if mode == "ambiguous" else [removal], [], [], NOW, 1)
        with pytest.raises(rpc.PluginError) as error: await mutation(plugin, owner, "send_now")
        assert error.value.data["outcome"] == "unknown" and error.value.data["retry_safe"] is False
        assert len(writes(native)) == 1
        with pytest.raises(rpc.PluginError): await mutation(plugin, owner, "send_now")
        assert len(writes(native)) == 1
        # No extra read can transform queue disappearance into a send receipt.
        assert sum(isinstance(req, functions.messages.GetScheduledMessagesRequest) for req in native.calls) == 1
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("point", ["account", "client", "caps", "self", "stop"])
def test_original_authority_revoked_during_preflight_never_dispatches(point):
    async def run():
        plugin, owner, client, native = fixture()
        await listing(plugin, owner)
        async def hook(request, result):
            if isinstance(request, functions.messages.GetScheduledMessagesRequest):
                if point == "account": plugin.accounts[owner.id] = SimpleNamespace(id=owner.id)
                elif point == "client": owner.data["client"] = object()
                elif point == "caps": plugin.capabilities["scheduled"] = False
                elif point == "self": native.me = 101
                else: scheduled.invalidate(owner)
            return result
        native.hook = hook
        with pytest.raises(rpc.PluginError): await mutation(plugin, owner, "delete")
        assert not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


def test_lost_caller_keeps_actual_account_and_plugin_capacity_until_settlement():
    async def run():
        plugin, owner, _, native = fixture()
        await listing(plugin, owner)
        entered, release = asyncio.Event(), asyncio.Event()
        async def hook(request, result):
            if isinstance(request, functions.messages.SendScheduledMessagesRequest):
                entered.set()
                await release.wait()
            return result
        native.hook = hook
        caller = asyncio.create_task(mutation(plugin, owner, "send_now"))
        await entered.wait()
        caller.cancel()
        with pytest.raises(rpc.PluginError) as error: await caller
        assert error.value.data["retry_safe"] is False
        with pytest.raises(rpc.Unavailable): await listing(plugin, owner)
        assert owner.id in plugin._scheduled_pool["accounts"] and owner.data["scheduled_tasks"]
        drain = asyncio.create_task(scheduled.drain(owner))
        await asyncio.sleep(0)
        assert not drain.done()
        release.set()
        await drain
        assert not plugin._scheduled_pool["accounts"] and len(writes(native)) == 1
    asyncio.run(asyncio.wait_for(run(), 5))


def test_global_four_actual_jobs_no_wait_queue_and_raw_events_do_not_emit_history():
    async def run():
        plugin = TelegramPlugin()
        release, entered = asyncio.Event(), asyncio.Queue()
        tasks, owners = [], []
        for i in range(4):
            _, owner, _, native = fixture(str(i), plugin)
            owners.append(owner)
            async def hook(request, result):
                if isinstance(request, functions.messages.GetScheduledHistoryRequest):
                    await entered.put(True)
                    await release.wait()
                return result
            native.hook = hook
            tasks.append(asyncio.create_task(listing(plugin, owner)))
        for _ in range(4): await entered.get()
        _, fifth, _, _ = fixture("fifth", plugin)
        with pytest.raises(rpc.Unavailable): await listing(plugin, fifth)
        release.set()
        await asyncio.gather(*tasks)
        owner = owners[0]
        await sync.raw_update(owner, tl.UpdateNewScheduledMessage(row()))
        assert owner.data["scheduled_work"]["view"] is None
        assert not hasattr(owner, "messages_upsert") and not hasattr(owner, "messages_deleted")
    asyncio.run(asyncio.wait_for(run(), 5))


def test_original_view_expiring_during_preflight_cannot_dispatch():
    async def run():
        plugin, owner, _, native = fixture()
        await listing(plugin, owner)
        view = owner.data["scheduled_work"]["view"]
        async def hook(request, result):
            if isinstance(request, functions.messages.GetScheduledMessagesRequest):
                view["expires"] = 0
            return result
        native.hook = hook
        with pytest.raises(rpc.PluginError): await mutation(plugin, owner, "delete")
        assert not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("kind", ["edit", "delete", "send_now"])
@pytest.mark.parametrize("ambiguous", [False, True])
def test_mutation_refusal_keeps_typed_error_but_network_loss_is_unknown(kind, ambiguous):
    async def run():
        plugin, owner, _, native = fixture()
        await listing(plugin, owner)
        native.write_error = OSError("private transport text") if ambiguous else tg.ChatWriteForbiddenError(None)
        with pytest.raises(rpc.PluginError) as error: await mutation(plugin, owner, kind)
        assert error.value.data.get("outcome") == ("unknown" if ambiguous else None)
        if not ambiguous: assert isinstance(error.value, rpc.Forbidden)
        assert "private transport" not in str(error.value) and len(writes(native)) == 1
        with pytest.raises(rpc.PluginError): await mutation(plugin, owner, kind)
        assert len(writes(native)) == 1
    asyncio.run(asyncio.wait_for(run(), 5))


def test_edit_unchanged_field_mismatch_after_write_is_unknown_not_fabricated_message():
    async def run():
        plugin, owner, _, native = fixture()
        await listing(plugin, owner)
        async def hook(request, result):
            if isinstance(request, functions.messages.EditMessageRequest):
                native.rows[30].silent = True
            return result
        native.hook = hook
        with pytest.raises(rpc.PluginError) as error: await mutation(plugin, owner, "edit")
        assert error.value.data["outcome"] == "unknown" and len(writes(native)) == 1
    asyncio.run(asyncio.wait_for(run(), 5))


def test_four_scheduled_methods_cross_real_sdk_stdio_with_independent_creation_boundary(core):
    assert core.initialize()["capabilities"]["send.schedule"] is True
    start(core, mode=201)
    params = {"account_id": "a", "chat_id": CHAT}
    result = core.call("scheduled.list", params)
    rich, attachment = result["messages"]
    assert rich["is_scheduled"] is True and attachment["is_scheduled"] is True
    assert rich["ext"]["telegram"] == {"scheduled_manageable": True, "scheduled_editable": True}
    assert attachment["ext"]["telegram"] == {"scheduled_manageable": True, "scheduled_editable": False}
    schedule_at = (PLANNED + timedelta(hours=1)).isoformat()
    moved = core.call("scheduled.edit", {**params, "message_id": "30", "schedule_at": schedule_at})
    assert moved["message"]["text"] == rich["text"]
    assert core.call("scheduled.list", params)["messages"][0] == moved["message"]
    updated = core.call("scheduled.edit", {**params, "message_id": "30", "text": "Wire <literal> 😀"})
    assert updated["message"]["text"] == "Wire <literal> 😀"
    # View is consumed; a new explicit list is needed before another action.
    assert "error" not in core.call("scheduled.list", params)
    assert core.call("scheduled.send_now", {**params, "message_ids": ["31"]}) == {}
    assert core.call("scheduled.list", params) == {"messages": [updated["message"]]}
    assert core.call("scheduled.delete", {**params, "message_ids": ["30"]}) == {}
    start(core, mode=201, name="b")
    other = {"account_id": "b", "chat_id": CHAT}
    core.call("scheduled.list", other)
    assert core.call("scheduled.delete", {**other, "message_ids": ["30"]}) == {}
    assert core.error("scheduled.delete", {**params, "message_ids": ["30"]})["data"]["code"] in ("UNAVAILABLE", "NOT_SUPPORTED")
    future = (datetime.now(UTC).replace(microsecond=0) + timedelta(days=1)).isoformat()
    assert core.error("messages.send", {**params, "text": "Future", "schedule_at": future})["data"]["code"] == "UNAVAILABLE"


@pytest.mark.parametrize("core", ["without-scheduled"], indirect=True)
def test_scheduled_capabilities_gate_real_dispatch(core):
    start(core, mode=201)
    params = {"account_id": "a", "chat_id": CHAT}
    for method, extra in [("scheduled.list", {}), ("scheduled.edit", {"message_id": "30", "text": "New"}),
                          ("scheduled.delete", {"message_ids": ["30"]}), ("scheduled.send_now", {"message_ids": ["30"]})]:
        assert core.error(method, {**params, **extra})["data"]["code"] == "NOT_SUPPORTED"


@pytest.mark.parametrize("kind", ["edit", "delete", "send_now"])
def test_opaque_media_survives_pinned_codec_and_never_grants_write_authority(kind):
    async def run():
        plugin, owner, _, native = fixture()
        opaque = row(media=tl.MessageMediaUnsupported())
        decoded = codec(opaque)
        assert isinstance(decoded.media, tl.MessageMediaUnsupported)
        native.rows = {30: decoded}
        result = to_wire(await listing(plugin, owner))["messages"][0]
        assert result["media"] == {"kind": "other", "has_spoiler": False}
        assert result["ext"]["telegram"]["scheduled_manageable"] is False
        with pytest.raises(rpc.NotSupported): await mutation(plugin, owner, kind)
        assert not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


def test_scheduled_text_capability_does_not_enable_other_scheduled_sends(core, tmp_path):
    assert core.initialize()["capabilities"]["send.schedule"] is True
    start(core)
    base = {"account_id": "a", "chat_id": "17", "schedule_at": "2030-01-02T03:04:05Z"}
    for method, params in [
        ("messages.send_file", {"path": str(tmp_path / "absent")}),
        ("messages.send_album", {"items": [{"path": str(tmp_path / "absent")}] * 2}),
        ("messages.forward", {"from_chat_id": "18", "to_chat_id": "17", "message_ids": ["7"]}),
        ("polls.create", {"question": "Schedule?", "options": ["Yes", "No"]}),
        ("stickers.send", {"sticker_id": "synthetic-sticker"}),
    ]:
        scope = {k: v for k, v in base.items() if k != "chat_id" or method != "messages.forward"}
        data = core.error(method, {**scope, **params})["data"]
        assert data == {"code": "NOT_SUPPORTED", "capability": "send.schedule"}
    assert core.shutdown() == 0
