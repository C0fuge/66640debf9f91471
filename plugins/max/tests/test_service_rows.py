"""Locked PyMax CONTROL/CALL models projected through message reads and events."""
import asyncio
from types import SimpleNamespace
from unittest.mock import AsyncMock

import pytest
from contact_hub_sdk import PluginError
from contact_hub_sdk.wire import to_wire
from pydantic import ValidationError
from pymax.fsm.storage import InMemoryFSMStorage
from pymax.protocol import Command, InboundFrame, Opcode, OutboundFrame
from pymax.protocol.tcp import TcpProtocol
from pymax.session.models import SessionInfo
from pymax.transport import websocket
from pymax.types.domain.attachments import CallAttachment, ControlAttachment
from pymax.types.domain.login import LoginResponse

from max_plugin import mapping, service_receive
from max_plugin.adapter import PyMaxAdapter, native_message
from max_plugin.settings import Settings
from max_plugin.state import PrivateState
from test_discovery import chat, install_pinned_dispatch_client

STAMP = 1767225600000


def row(attachment=None, **changes):
    value = {"id": 71, "chatId": 10, "sender": 5, "time": STAMP, "type": "USER", "text": "Literal"}
    if attachment is not None:
        value["attaches"] = [attachment]
    return value | changes


def reply(opcode, payload, command=Command.RESPONSE):
    protocol = TcpProtocol()
    return protocol.decode(protocol.encode(OutboundFrame(ver=protocol.version, opcode=opcode,
        cmd=command, seq=1, payload=payload)))


def test_web_login_and_chat_paging_omit_only_invalid_previews(tmp_path, monkeypatch):
    malformed = row({"_type": "FILE", "fileId": 17, "name": "fixture.txt", "size": 13})
    valid = row({"_type": "CALL", "duration": 19, "contactIds": [1, 42]}, id=72, chatId=12, sender=1)
    initial = chat(10, text="shadowed alias").model_dump(by_alias=False, exclude_none=True)
    listed = [chat(index).model_dump(by_alias=True, exclude_none=True) for index in (11, 12)]
    login = {"chatMarker": 100, "profile": {"contact": {"id": 1}}, "token": "fixture-rotated-token",
             "chats": [initial | {"lastMessage": malformed, "new_messages": 3}],
             "messages": {10: [row(id=73, text="Retained history")]}}
    page = {"chats": [listed[0] | {"last_message": malformed}, listed[1] | {"lastMessage": valid}], "marker": 0}

    # Confirm that the pinned decoder rejects the unmodified synthetic reply.
    with pytest.raises(ValidationError) as err:
        LoginResponse.model_validate(login)
    assert all(error["loc"][:4] == ("chats", 0, "lastMessage", "attaches") for error in err.value.errors())

    async def scenario():
        protocol = TcpProtocol()
        responses = asyncio.Queue()

        async def send(data):
            request = protocol.decode(data)
            if request.opcode == Opcode.LOGIN:
                assert request.payload["token"] == "fixture-original-token"
            elif request.opcode == Opcode.CHATS_LIST:
                assert request.payload == {"marker": 100}
            payload = {Opcode.SESSION_INIT: {"callsSeed": 1}, Opcode.PING: {}, Opcode.LOGIN: login,
                       Opcode.CHATS_LIST: page}[request.opcode]
            await responses.put(protocol.encode(OutboundFrame(ver=protocol.version, opcode=request.opcode,
                cmd=Command.RESPONSE, seq=request.seq, payload=payload)))

        async def recv(*, decode):
            return await responses.get()

        socket = SimpleNamespace(close_code=None, send=send, recv=recv,
                                 close=AsyncMock(), wait_closed=AsyncMock())
        monkeypatch.setattr(websocket.client, "connect", AsyncMock(return_value=socket))
        store = PrivateState(tmp_path / "state", "max")
        account = SimpleNamespace(plugin=SimpleNamespace(_redact=set()))
        adapter = PyMaxAdapter(account, store, Settings(2, None), AsyncMock(), sleep=AsyncMock())
        try:
            await store.save_session(SessionInfo(token="fixture-original-token", phone="",
                                                 device_id=store.identity["device_id"]))
            await adapter.connect("qr", False)
            assert adapter.client.chats[0].model_extra["last_message"] == initial["last_message"]
            assert (await store.load_session()).token == "fixture-rotated-token"
            me, _, chats, messages = await adapter.snapshot()
            assert me.id == "1"
            assert [(item.id, item.unread_count) for item in chats] == [("10", 3), ("11", 0), ("12", 0)]
            result = {item.id: to_wire(item) for item in messages}
            assert result.keys() == {"72", "73"}
            assert result["73"]["text"] == "Retained history"
            assert result["72"]["action"] == {"kind": "call", "actor_id": "1", "seconds": 19,
                                               "target_ids": ["42"]}
        finally:
            await adapter.close()
            store.release()

    asyncio.run(scenario())


def test_preview_compatibility_leaves_other_validation_boundaries_intact():
    malformed = row({"_type": "FILE"})
    conversation = {"id": 10, "type": "DIALOG", "status": "ACTIVE", "lastMessage": malformed,
                    "pinnedMessage": malformed}
    payload = {"chats": [conversation], "profile": {"contact": {}}, "messages": {10: [malformed]}}
    login = reply(Opcode.LOGIN, payload)
    service_receive.observe(login)
    with pytest.raises(ValidationError) as err:
        LoginResponse.model_validate(login.payload)
    locations = {error["loc"][:3] for error in err.value.errors()}
    assert locations == {("chats", 0, "owner"), ("chats", 0, "pinnedMessage"),
                         ("profile", "contact", "id"), ("messages", "10", 0)}
    assert login.raw["chats"][0]["lastMessage"] == malformed

    for opcode, command in [(Opcode.LOGIN, Command.ERROR), (Opcode.MSG_SEND, Command.RESPONSE),
                            (Opcode.CHATS_LIST, Command.EVENT)]:
        frame = reply(opcode, payload, command)
        original = frame.payload
        service_receive.observe(frame)
        assert frame.payload is original


@pytest.mark.parametrize("event,title,expected", [
    ("new", "A group", {"kind": "created", "title": "A group"}),
    ("CHAT_TITLE_CHANGED", "New name", {"kind": "title_changed", "title": "New name"}),
    ("CHAT_TITLE_CHANGED", "😀" * 129, {"kind": "title_changed"}),
    ("SOMETHING_ELSE", "Do not expose original title", {"kind": "other"}),
    ("UNOBSERVED_CHAT_TITLE_CHANGED_EXTENSION", "Do not infer a title edit", {"kind": "other"}),
])
def test_original_control_attachment_is_one_safe_service_action(event, title, expected):
    body = row({"_type": "CONTROL", "event": event, "title": title, "unknown": "Synthetic unmodeled content"},
               type="Unknown native message label")
    parsed = native_message(reply(Opcode.MSG_GET, body).payload, 10, view_service=True)
    assert type(parsed.attaches[0]) is ControlAttachment
    result = to_wire(mapping.message(parsed, 5, 10))
    assert result["action"] == expected | {"actor_id": "5"}
    assert result["chat_id"] == "10" and result["sender_id"] == "5" and result["direction"] == "out"
    assert "text" not in result and "media" not in result
    assert result["ext"] == {"max": {"has_attachments": True}}


@pytest.mark.parametrize("fields,expected", [
    ({"callType": "AUDIO", "hangupType": "MISSED", "contactIds": [5, 42]},
     {"video": False, "missed": True, "target_ids": ["42"]}),
    ({"callType": "VIDEO", "hangupType": "HUNGUP", "duration": 72, "contactIds": [5, 42, 42]},
     {"video": True, "missed": False, "seconds": 72, "target_ids": ["42"]}),
    ({"hangupType": "CANCELED", "duration": -1, "contactIds": [5, 42, -7]}, {"missed": True}),
    ({"hangupType": "REJECTED", "duration": 0}, {"missed": True, "seconds": 0}),
    ({"duration": 2**40, "contactIds": list(range(5, 135))}, {}),
    ({"duration": True, "contactIds": ["42", True]}, {}),
    ({"duration": "13", "contactIds": [42], "contact_ids": [43]}, {}),
    ({}, {}),
])
def test_original_call_attachment_only_publishes_available_bounded_metadata(fields, expected):
    body = row({"_type": "CALL", "conversationId": "synthetic-call-secret", **fields})
    parsed = native_message(reply(Opcode.MSG_GET, body).payload, 10, view_service=True)
    assert type(parsed.attaches[0]) is CallAttachment
    result = to_wire(mapping.message(parsed, 6, 10))
    assert result["direction"] == "in" and "text" not in result
    assert result["action"] == {"kind": "call", "actor_id": "5", **expected}
    assert "synthetic-call-secret" not in str(result)


def test_known_senderless_service_reads_and_live_dispatch_keep_ordinary_sender_gate(tmp_path, monkeypatch):
    async def scenario():
        pending = row({"_type": "CONTROL", "event": "CHAT_TITLE_CHANGED", "title": "New name"}, sender=None)
        created = install_pinned_dispatch_client(monkeypatch, {"chatMarker": 0}, [])
        store = PrivateState(tmp_path / "state", "max")
        events = AsyncMock()
        adapter = PyMaxAdapter(SimpleNamespace(), store, Settings(30, None), events)
        try:
            with pytest.raises(PluginError):
                native_message(pending, 10)  # Internal addressed preflight remains sender-strict.
            with pytest.raises(PluginError):
                native_message(row(sender=None), 10, view_service=True)
            with pytest.raises(PluginError):
                native_message(pending | {"chatId": 11}, 10, view_service=True)
            with pytest.raises(PluginError):
                native_message(pending | {"sender": True}, 10, view_service=True)
            await adapter.connect("qr", True)
            client = created[0]
            client._app.api = SimpleNamespace(messages=object())
            client._app.fsm_storage = InMemoryFSMStorage()
            client.messages = {10: [native_message(pending, 10, view_service=True)]}
            _, _, _, snapshot = await adapter.snapshot()
            assert len(snapshot) == 1 and snapshot[0].action.actor_id is None
            client._app.invoke = AsyncMock(side_effect=[reply(Opcode.CHAT_HISTORY, {"messages": [pending]}),
                                                        reply(Opcode.MSG_GET, {"messages": [pending]})])
            recent = await adapter.recent(10, 4)
            fetched = await adapter.get_message(10, 71)
            assert client._app.invoke.await_count == 2  # A service row has no poll/reaction lookup fanout.
            await client.dispatcher.dispatch(InboundFrame(opcode=Opcode.NOTIF_MESSAGE, cmd=Command.REQUEST,
                                                           seq=1, payload=pending))
            assert events.await_count == 1 and events.await_args.args[0] == "message"
            for projected in (recent[0], fetched, events.await_args.args[1]):
                visible = to_wire(projected)
                assert visible["direction"] == "in" and "sender_id" not in visible and "text" not in visible
                assert visible["action"] == {"kind": "title_changed", "title": "New name"}
        finally:
            await adapter.close()
            store.release()

    asyncio.run(scenario())


def test_ordinary_native_text_file_and_reply_still_project_without_service_action():
    source = row(id=70)
    body = row({"_type": "FILE", "fileId": 17, "name": "fixture.txt", "size": 13, "token": "synthetic-token"},
               link={"type": "REPLY", "chatId": 10, "message": source})
    parsed = native_message(reply(Opcode.MSG_GET, body).payload, 10, view_service=True)
    result = to_wire(mapping.message(parsed, 5, 10))
    assert result["text"] == "Literal" and "action" not in result
    assert result["reply_to"] == {"message_id": "70", "chat_id": "10"}
    assert result["media"] == {"kind": "document", "filename": "fixture.txt", "bytes": 13, "has_spoiler": False}
    assert result["ext"] == {"max": {"has_attachments": True, "message_type": "USER"}}


@pytest.mark.parametrize("pinned", [True, False])
def test_original_receive_binds_only_uncoerced_service_metadata_in_snapshot_and_live(tmp_path, monkeypatch, pinned):
    import pymax
    from pymax.app import App
    from pymax.types.domain.user import User

    valid = row({"_type": "CALL", "callType": "VIDEO", "duration": 19, "contactIds": [1, 42]}, sender=1)
    malformed = row({"_type": "CALL", "callType": "VIDEO", "duration": True, "contactIds": ["42", True]},
                    id=72, sender=True)
    fake_marker = {"sender": 1, "duration": 100, "contacts": [42], "attachment": "CALL",
                   "message_id": "72", "chat_id": "10"}
    malformed["_ch_observed_service_numbers"] = fake_marker
    control = row({"_type": "CONTROL", "event": "CHAT_TITLE_CHANGED", "title": "New title"}, id=73, sender=True)
    ordinary = row(id=74, sender=True)
    last = chat(10).model_dump(by_alias=True, exclude_none=True) | {"lastMessage": control}
    conflict = {"chatId": 10, "message": valid | {"id": 75, "chatId": 11}}
    foreign_parent = valid | {"id": 76, "chatId": 11}
    post_scoped = [valid | {"id": 83, "postId": 33},
                   {"chatId": 10, "message": valid | {"id": 84, "postId": 33}},
                   {"chatId": 10, "post_id": 33, "message": valid | {"id": 85}},
                   {"chatId": 10, "postId": 33, "message": valid | {"id": 86, "postId": None}},
                   {"chatId": 10, "postId": None, "message": valid | {"id": 87, "post_id": 33}}]
    non_post = {"chatId": 10, "postId": None, "message": valid | {"id": 88, "postId": None}}
    post_ordinary = ordinary | {"id": 89, "postId": 33}
    login = {"chatMarker": 0, "messages": {10: [valid, malformed, ordinary, conflict, *post_scoped,
                                               non_post, post_ordinary]}, "chats": [last]}
    if pinned:
        login["messages"][10].append(foreign_parent)

    async def start(app):
        # Exercise the actual connection handoff to both the pending original
        # login reader and the detached native dispatcher without network I/O.
        app.connection._is_open = True
        app.started = True
        app.me = SimpleNamespace(contact=User(id=1))
        original = reply(Opcode.LOGIN, login)
        pending = app.connection.requests.create(original.seq)
        await app.connection._handle_inbound(original)
        received = LoginResponse.model_validate((await pending).payload)
        app.messages, app.chats = received.messages, received.chats
        assert app.messages[10][1].sender == 1 and app.messages[10][1].sender is not True
        assert app.messages[10][1].attaches[0].duration == 1
        assert app.messages[10][1].attaches[0].contact_ids == [42, 1]
        assert original.raw["messages"]["10"][1]["sender"] is True
        assert original.raw["messages"]["10"][1]["_ch_observed_service_numbers"] == fake_marker

    monkeypatch.setattr(App, "start", start)
    if not pinned:
        monkeypatch.setattr(pymax, "__version__", "synthetic-other-version")

    async def scenario():
        store = PrivateState(tmp_path / "state", "max")
        events = AsyncMock()
        adapter = PyMaxAdapter(SimpleNamespace(), store, Settings(30, None), events)
        try:
            await adapter.connect("qr", True)
            connection = adapter.client._connection
            _, _, _, snapshot = await adapter.snapshot()
            messages = {item.id: to_wire(item) for item in snapshot}
            live = [valid, malformed, control, ordinary]
            for index, value in enumerate(live):
                payload = value if index % 2 == 0 else {"chatId": 10, "message": value}
                await connection._handle_inbound(reply(Opcode.NOTIF_MESSAGE, payload, Command.REQUEST))
            await connection._handle_inbound(reply(Opcode.NOTIF_MESSAGE, conflict, Command.REQUEST))
            # Canonical identical or absent inner IDs keep the original outer scope.
            edited = {"chatId": 10, "message": valid | {"id": 77, "chatId": None, "status": "EDITED"}}
            await connection._handle_inbound(reply(Opcode.MSG_EDIT, edited, Command.REQUEST))
            ignored = reply(Opcode.MSG_EDIT, {"chatId": 10, "message": valid | {"id": 78, "status": "EDITED"}},
                            Command.EVENT)
            await connection._handle_inbound(ignored)
            assert "_ch_observed_service_numbers" not in ignored.payload["message"]
            conflict_ordinary = {"chatId": 10, "message": ordinary | {"id": 79, "chatId": 11}}
            await connection._handle_inbound(reply(Opcode.NOTIF_MESSAGE, conflict_ordinary, Command.REQUEST))
            for index, additional in enumerate(({"chatId": True}, {"chat_id": 11}, {"chatId": "01"}), 80):
                ambiguous = {"chatId": 10, "message": valid | {"id": index, **additional}}
                await connection._handle_inbound(reply(Opcode.NOTIF_MESSAGE, ambiguous, Command.REQUEST))
            for payload in (*post_scoped, non_post, post_ordinary):
                await connection._handle_inbound(reply(Opcode.NOTIF_MESSAGE, payload, Command.REQUEST))
            await asyncio.gather(*connection._event_tasks)
            pushed = {call.args[1].id: to_wire(call.args[1]) for call in events.await_args_list}
            assert "78" not in pushed
            assert pushed["77"]["chat_id"] == "10" and pushed["77"]["edited"] is True
            assert pushed["77"]["action"] == pushed["71"]["action"]
            assert pushed["79"]["chat_id"] == "10" and "action" not in pushed["79"]
            if pinned:
                assert messages.keys().isdisjoint({"75", "76"})
                assert pushed.keys().isdisjoint({"75", "80", "81", "82"})
                for observed in (messages, pushed):
                    assert observed.keys().isdisjoint({"83", "84", "85", "86", "87"})
            else:
                assert pushed["75"]["action"] == {"kind": "call", "video": True}
            for observed in (messages, pushed):
                good = {"kind": "call", "video": True}
                if pinned:
                    good |= {"actor_id": "1", "seconds": 19, "target_ids": ["42"]}
                assert observed["71"]["action"] == observed["88"]["action"] == good
                assert "action" not in observed["89"] and observed["89"]["text"] == "Literal"
                assert observed["71"]["direction"] == ("out" if pinned else "in")
                assert observed["72"]["action"] == {"kind": "call", "video": True}
                assert observed["73"]["action"] == {"kind": "title_changed", "title": "New title"}
                for key in ("72", "73"):
                    assert "sender_id" not in observed[key] and observed[key]["direction"] == "in"
                assert observed["74"]["sender_id"] == "1" and observed["74"]["direction"] == "out"
                assert observed["74"]["text"] == "Literal" and "action" not in observed["74"]
        finally:
            await adapter.close()
            store.release()

    asyncio.run(scenario())


def test_original_addressed_parent_scopes_missing_native_chat_and_rejects_wrapped_conflict():
    incoming = row({"_type": "CALL", "duration": 12, "contactIds": [9]})
    del incoming["chatId"]
    parsed = native_message(reply(Opcode.MSG_GET, incoming).payload, 10, view_service=True)
    observed = to_wire(mapping.message(parsed, 5, 10))
    assert observed["action"] == {"kind": "call", "actor_id": "5", "seconds": 12, "target_ids": ["9"]}
    assert to_wire(mapping.message(parsed, 5, 11))["action"] == {"kind": "call"}
    for hidden in ({"chatId": 11}, {"postId": 33}, {"post_id": 33}):
        nested = row(chatId=10, message=incoming | hidden)
        with pytest.raises(PluginError, match="scope is contradictory"):
            native_message(reply(Opcode.MSG_GET, nested).payload, 10, view_service=True)
