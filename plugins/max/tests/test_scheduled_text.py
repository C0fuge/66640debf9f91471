"""Exercise the locked MAX delayed-text codec and pending transport offline."""
import asyncio
from dataclasses import replace
from datetime import UTC, datetime, timedelta
from types import SimpleNamespace
from unittest.mock import AsyncMock
from zoneinfo import ZoneInfo

import msgpack
import pytest
import zstandard
from contact_hub_sdk import InvalidParams, NotSupported, PluginError, types as T
from contact_hub_sdk.wire import to_wire
from pymax.app import App
from pymax.connection.connection import ConnectionManager
from pymax.protocol import Command, Opcode, OutboundFrame
from pymax.protocol.tcp.protocol import TcpProtocol
from pymax.protocol.ws.protocol import WsProtocol
from pymax.types.domain.message import Message

from max_plugin import scheduled_text
from max_plugin.adapter import PyMaxAdapter
from max_plugin.plugin import MaxPlugin, Runtime
from max_plugin.settings import Settings
from max_plugin.state import PrivateState

FIRE = datetime(2030, 11, 3, 5, 30, tzinfo=UTC)
MILLIS = 1919914200000
TEXT = 'Literal **markup** and 2*3*4'


def configured_plugin():
    plugin = MaxPlugin()
    plugin.core_api_version = (1, 18, 0)
    plugin.manifest = SimpleNamespace(id="max", api_version=plugin.api_version)
    return plugin


def test_original_capability_only_when_pinned_native_available(monkeypatch):
    import pymax

    plugin = configured_plugin()
    assert plugin.get_capabilities()["send.schedule"] is True
    assert "scheduled" not in plugin.get_capabilities()
    offline = configured_plugin()
    offline.adapter_factory = object
    assert "send.schedule" not in offline.get_capabilities()
    monkeypatch.setattr(pymax, "__version__", "synthetic-other-version")
    assert "send.schedule" not in plugin.get_capabilities()


def test_date_rejects_noncanonical_times_and_preserves_dst_selection(monkeypatch):
    assert scheduled_text.deadline(FIRE) == MILLIS
    selected = datetime(2030, 11, 3, 1, 30, tzinfo=ZoneInfo("America/New_York"))
    assert scheduled_text.deadline(selected) == MILLIS
    assert scheduled_text.deadline(selected.replace(fold=1)) == MILLIS + 3600000
    assert scheduled_text.deadline(datetime(2099, 12, 31, tzinfo=UTC)) > MILLIS
    for bad in (FIRE.replace(tzinfo=None), FIRE.replace(microsecond=1), datetime(1969, 12, 31, tzinfo=UTC)):
        with pytest.raises(InvalidParams):
            scheduled_text.deadline(bad)
    monkeypatch.setattr(scheduled_text, "time_ns", lambda: (MILLIS - 60_000) * 1_000_000)
    scheduled_text.require_future(MILLIS)
    with pytest.raises(InvalidParams):
        scheduled_text.require_future(MILLIS - 1000)


def confirmed_row(sent, *, reply=False):
    row = Message(id=20, sender=1, time=MILLIS - 150_000, text=TEXT, type="USER",
                  delayed_attributes={"timeToFire": MILLIS, "notifySender": True, "notifyOpponents": True})
    response = row.model_dump(by_alias=True, exclude_none=True)
    if reply:
        source = Message(id=19, sender=2, time=MILLIS - 155_000, text="source", type="USER")
        response["link"] = {"type": "REPLY", "chatId": 10,
                            "message": source.model_dump(by_alias=True, exclude_none=True)}
        response.update(chatId=10, cid=sent["cid"])
    return response


def native_response(protocol, frame, opcode, row, variant):
    native = protocol.encode(OutboundFrame(ver=protocol.version, opcode=opcode, cmd=Command.RESPONSE,
                                           seq=frame.seq, payload=row))
    if variant == "ws-escaped-duplicate":
        member = f'"timeToFire":{MILLIS}'
        assert member in native
        return native.replace(member, f'"timeToFire":{MILLIS + 1000},"\\u0074imeToFire":{MILLIS}', 1)
    if variant == "ws-header-duplicate":
        member = f'"seq":{frame.seq}'
        assert member in native
        return native.replace(member, f'"seq":{frame.seq + 1},{member}', 1)
    if variant == "ws-trailing":
        return native + '{}'
    if variant == "tcp-trailing-packet":
        return native + b"\xc0"
    if variant.startswith("tcp-"):
        packer = msgpack.Packer(use_bin_type=True)
        body = packer.pack(row)
        flags = 0
        if variant == "tcp-trailing-value":
            body += packer.pack({"other": True})
        elif variant in {"tcp-compressed", "tcp-zstd-extra"}:
            compressor = zstandard.ZstdCompressor()
            body = compressor.compress(body)
            flags = 0xFF
            if variant == "tcp-zstd-extra":
                body += compressor.compress(packer.pack({"other": True}))
        else:
            key = "timeToFire" if variant != "tcp-alias" else b"timeToFire"
            observed = row["delayedAttributes"]
            data = (packer.pack_map_header(len(observed) + 1) + packer.pack(key) + packer.pack(MILLIS + 1000)
                    + b"".join(packer.pack(key) + packer.pack(value) for key, value in observed.items()))
            if variant == "tcp-wrapped-duplicate":
                data = packer.pack(msgpack.ExtType(1, data))
            body = (packer.pack_map_header(len(row))
                    + b"".join(packer.pack(key) + (data if key == "delayedAttributes" else packer.pack(value))
                               for key, value in row.items()))
        return protocol.framer.pack(ver=protocol.version, cmd=Command.RESPONSE, seq=frame.seq, opcode=opcode,
                                    flags=flags, payload_bytes=body)
    return native


SCHEDULE_CASES = [
    (codec, reply, variant)
    for codec, reply in ((TcpProtocol, False), (WsProtocol, True))
    for variant in ("ok", "null-echo", "immediate", "wrong-date", "coerced-date", "missing-flag", "wrong-chat",
                    "wrong-cid", "wrong-sender", "wrong-opcode", "wrong-text", "wrong-link", "connection-lost",
                    "account-replaced", "too-soon", "foreign-account", "silent", "bad-version", "parallel-normal")
] + [
    (TcpProtocol, True, variant) for variant in ("tcp-duplicate", "tcp-alias", "tcp-wrapped-duplicate",
                                                 "tcp-trailing-value", "tcp-trailing-packet", "tcp-compressed",
                                                 "tcp-zstd-extra")
] + [
    (WsProtocol, True, variant) for variant in ("ws-escaped-duplicate", "ws-header-duplicate", "ws-trailing")
]


@pytest.mark.parametrize("codec,reply,variant", SCHEDULE_CASES)
def test_original_one_write_and_exact_delayed_ack(tmp_path, monkeypatch, codec, reply, variant):
    monkeypatch.setattr(scheduled_text, "time_ns", lambda: (MILLIS - 150_000) * 1_000_000)

    async def exercise():
        plugin = configured_plugin()
        account = SimpleNamespace(id="max", data={}, running=True, state="connected", messages_upsert=AsyncMock())
        plugin.accounts[account.id] = account
        store = PrivateState(tmp_path / "state", account.id)
        state = Runtime(store=store, settings=Settings(30, None))
        account.data["max"] = state
        adapter = PyMaxAdapter(account, store, state.settings, None)
        adapter.me = 1
        adapter._profile_active = True
        state.ready, state.adapter = True, adapter
        calls = []
        protocol = codec()

        async def send(wire):
            frame = protocol.decode(wire)
            if frame.opcode == Opcode.PING:
                ordinary = native_response(protocol, frame, Opcode.PING, {"notify": True},
                                           "tcp-trailing-value" if codec is TcpProtocol else "normal")
                if codec is WsProtocol:
                    ordinary = ordinary.replace('"notify":true', '"notify":false,"notify":true')
                await connection._handle_inbound(protocol.decode(ordinary))
                return
            if variant == "parallel-normal":
                ordinary = await asyncio.create_task(app.invoke(Opcode.PING, {"ordinary": True}))
                assert ordinary.payload == {"notify": True}
            calls.append(frame)
            assert frame.opcode == Opcode.MSG_SEND and frame.cmd == Command.REQUEST
            message = frame.payload["message"]
            assert frame.payload == {"chatId": 10, "message": message, "notify": True}
            expected = {"text": TEXT, "cid": message["cid"], "elements": [], "attaches": [],
                        "delayedAttributes": {"timeToFire": MILLIS, "notifySender": True}}
            if reply:
                expected["link"] = {"type": "REPLY", "messageId": 19}
            assert message == expected
            row = confirmed_row(message, reply=reply)
            if variant == "null-echo":
                row.update(chatId=None, cid=None)
            elif variant == "immediate":
                del row["delayedAttributes"]
            elif variant == "wrong-date":
                row["delayedAttributes"]["timeToFire"] += 1000
            elif variant == "coerced-date":
                row["delayedAttributes"]["timeToFire"] = str(MILLIS)
            elif variant == "missing-flag":
                del row["delayedAttributes"]["notifyOpponents"]
            elif variant == "wrong-chat":
                row["chatId"] = 11
            elif variant == "wrong-cid":
                row["cid"] = message["cid"] + 1
            elif variant == "wrong-sender":
                row["sender"] = 2
            elif variant == "wrong-text":
                row["text"] = "other"
            elif variant == "wrong-link":
                row["link"] = {"type": "REPLY", "chatId": 11, "message": {"id": 88}}
            elif variant == "connection-lost":
                adapter._profile_epoch += 1
            elif variant == "account-replaced":
                account.data["max"] = None
            opcode = Opcode.MSG_GET if variant == "wrong-opcode" else Opcode.MSG_SEND
            response = native_response(protocol, frame, opcode, row, variant)
            await connection._handle_inbound(protocol.decode(response))

        connection = ConnectionManager(None, SimpleNamespace(send=send), protocol)
        app = App.__new__(App)
        app.connection = connection
        app.config = SimpleNamespace(request_timeout=1)
        adapter.client = SimpleNamespace(_app=app)
        account_id = "other" if variant == "foreign-account" else "max"
        fire = FIRE - timedelta(seconds=91) if variant == "too-soon" else FIRE
        params = T.MessagesSendParams(account_id=account_id, chat_id="10", text=TEXT, schedule_at=fire,
                                      client_id="schedule-origin", silent=False if variant == "silent" else None,
                                      reply_to=T.ReplyTarget(message_id="19") if reply else None)
        try:
            if variant in {"ok", "null-echo", "parallel-normal", "tcp-compressed"}:
                result = to_wire(await plugin.send(account, params))["message"]
                assert result["is_scheduled"] is True and result["sent_at"] == "2030-11-03T05:30:00.000Z"
                assert (result["direction"], result["sender_id"], result["chat_id"], result["text"]) == ("out", "1", "10", TEXT)
                assert result["ext"]["max"]["client_id"] == "schedule-origin"
                assert result.get("reply_to") == ({"chat_id": "10", "message_id": "19"} if reply else None)
                # Recover the exact prior result after the selected deadline without resubmitting it.
                monkeypatch.setattr(scheduled_text, "time_ns", lambda: MILLIS * 1_000_000)
                assert (await plugin.send(account, params))["message"] == result
                adapter.me = 3
                with pytest.raises(PluginError, match="Previous MAX scheduled confirmation is unavailable"):
                    await plugin.send(account, params)
            elif variant in {"too-soon", "foreign-account", "silent", "bad-version"}:
                if variant == "bad-version":
                    import pymax
                    monkeypatch.setattr(pymax, "__version__", "synthetic-other-version")
                with pytest.raises((InvalidParams, NotSupported)):
                    await plugin.send(account, params)
                assert not calls and not store.ledger
                return
            else:
                with pytest.raises(PluginError) as raised:
                    await plugin.send(account, params)
                assert raised.value.code == "NETWORK"
                assert raised.value.data == {"outcome": "unknown", "retry_safe": False}
                account.data["max"] = state
                with pytest.raises(PluginError, match="Previous MAX send outcome is unknown"):
                    await plugin.send(account, params)
                with pytest.raises(InvalidParams, match="client_id was already used"):
                    await plugin.send(account, replace(params, schedule_at=None))
            assert len(calls) == 1
            assert "request" not in vars(connection) and "decode" not in vars(protocol)
            account.messages_upsert.assert_not_awaited()
        finally:
            store.release()

    asyncio.run(exercise())


def test_original_delayed_notification_never_enters_history_before_fire(tmp_path, monkeypatch):
    from pymax.protocol import InboundFrame
    from pymax.fsm.storage import InMemoryFSMStorage
    from test_discovery import install_pinned_dispatch_client

    async def exercise():
        created = install_pinned_dispatch_client(monkeypatch, {"chatMarker": 0}, [])
        store = PrivateState(tmp_path / "state", "max")
        events = AsyncMock()
        adapter = PyMaxAdapter(SimpleNamespace(), store, Settings(30, None), events)
        try:
            await adapter.connect("qr", True)
            created[0]._app.api = SimpleNamespace(messages=object())
            created[0]._app.fsm_storage = InMemoryFSMStorage()
            pending = confirmed_row({}) | {"chatId": 10}
            created[0].messages = {10: [Message.model_validate(pending)]}
            selected = created[0].chats[0]
            selected.last_message = Message.model_validate(pending)
            selected.last_event_time = MILLIS
            _, _, chats, messages = await adapter.snapshot()
            assert messages == [] and chats[0].last_message_at is None
            selected.last_event_time = MILLIS + 1000
            _, _, chats, _ = await adapter.snapshot()
            assert chats[0].last_message_at == FIRE + timedelta(seconds=1)
            await created[0].dispatcher.dispatch(InboundFrame(opcode=Opcode.NOTIF_MESSAGE, cmd=Command.REQUEST,
                                                              seq=1, payload=pending))
            events.assert_not_awaited()
            fired = {**pending, "time": MILLIS}
            del fired["delayedAttributes"]
            await created[0].dispatcher.dispatch(InboundFrame(opcode=Opcode.NOTIF_MESSAGE, cmd=Command.REQUEST,
                                                              seq=2, payload=fired))
            assert events.await_count == 1
            kind, message = events.await_args.args
            assert kind == "message" and message.id == "20" and message.text == TEXT
            assert message.is_scheduled is None and message.sent_at == FIRE
        finally:
            await adapter.close()
            store.release()

    asyncio.run(exercise())
