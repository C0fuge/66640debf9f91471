"""Synthetic API1.11 source regressions; no Native proof or remote authority."""
import asyncio
import copy
import dataclasses
import json
from datetime import UTC, datetime
from pathlib import Path

import pytest
from contact_hub_sdk import API_VERSION, Connection, DecodeError, METHODS, Plugin, from_wire, method, to_wire, types as T
from contact_hub_sdk.capabilities import ChatClearParams
from contact_hub_sdk.clear_history import (
    decode_json, decode_profile_request, decode_profile_result, decode_matching_profile_response,
    decode_read_request, decode_read_response_metadata, declarations_supported,
    profile_request_admission,
)
from contact_hub_sdk.transport import RequestContext, _current
from conftest import validate

REVIEW = {"proof_id": "a" * 64, "read_id": 41, "boundary_id": "2147483647"}
PARAMS = {"account_id": "synthetic", "chat_id": "42", "revoke": False, "topic_id": None, "review": REVIEW}
ACK = {"clear_history": {"version": 1, **REVIEW}}
META = {"version": 1, "can_clear": True, "kind": "dm", "boundary_id": REVIEW["boundary_id"], "peer_label": "Synthetic peer", "proof_id": REVIEW["proof_id"], "read_id": 41}
UNAVAILABLE = {"version": 1, "can_clear": False, **{k: None for k in ("kind", "boundary_id", "peer_label", "proof_id", "read_id")}}


class ClearHistoryPlugin(Plugin):
    """Minimal synthetic plugin satisfying the SDK's required handler contract."""

    @method("messages.fetch_recent")
    async def fetch(self, account, params: T.MessagesFetchRecentParams):
        return T.PagedMessagesResult(messages=[])

    @method("messages.send")
    async def send(self, account, params: T.MessagesSendParams):
        return T.MessageResult(message=T.Message(
            id="synthetic-message", chat_id=params.chat_id, direction="out",
            sent_at=datetime(2026, 12, 3, tzinfo=UTC), text=params.text))


@pytest.mark.parametrize("cls,value", [(T.ClearHistoryReview, REVIEW), (T.ClearHistoryProfileParams, PARAMS), (T.ClearHistoryProfileResult, ACK), (T.ClearHistoryMetadata, META), (T.ClearHistoryMetadata, UNAVAILABLE), (T.ClearHistoryReadParams, {"account_id": "synthetic", "chat_id": "42", "topic_id": None}), (T.ClearHistoryCapabilityParams, {"revoke": False, "review_profile": 1})])
def test_exact_required_fields_and_typed_null_roundtrip(cls, value):
    assert to_wire(decode_json(cls, json.dumps(value))) == value
    assert to_wire(to_wire(from_wire(cls, value))) == value
    validate(value, f"clear_history.json#/$defs/{cls.__name__}")
    for key in value:
        with pytest.raises(DecodeError): from_wire(cls, {k: v for k, v in value.items() if k != key})
    with pytest.raises(DecodeError): from_wire(cls, {**value, "extra": None})
    raw = json.dumps(value)
    key = next(iter(value))
    with pytest.raises(DecodeError): decode_json(cls, raw.replace('"' + key + '":', '"' + key + '":null,"' + key + '":', 1))


@pytest.mark.parametrize("key", ["kind", "boundary_id", "peer_label", "proof_id", "read_id"])
def test_nullable_matrix(key):
    for value in ({**META, key: None}, {**UNAVAILABLE, key: META[key]}):
        with pytest.raises(DecodeError): from_wire(T.ClearHistoryMetadata, value)
        with pytest.raises(Exception): validate(value, "clear_history.json#/$defs/ClearHistoryMetadata")


@pytest.mark.parametrize("key,bad", [("read_id", True), ("read_id", 41.0), ("read_id", "41"), ("read_id", 0), ("read_id", -1), ("read_id", 9223372036854775808), ("boundary_id", "01"), ("boundary_id", "0"), ("boundary_id", "+1"), ("boundary_id", "2147483648"), ("boundary_id", "١"), ("proof_id", "A" * 64), ("proof_id", "a" * 63)])
def test_no_scalar_coercion(key, bad):
    with pytest.raises(DecodeError): from_wire(T.ClearHistoryReview, {**REVIEW, key: bad})


def test_raw_envelopes_all_params_aliases_and_tuple_correlation():
    raw = json.dumps({"jsonrpc": "2.0", "id": 42, "method": "chats.clear_history", "params": PARAMS})
    assert profile_request_admission(raw) == (42, True)
    for bad in [raw.replace('"id": 42', '"id":42,"\\u0069d":42'), raw.replace('"params":', '"params":{},"params":'), raw[:-1] + ',"params":{}}', raw.replace('"review":', '"review":null,"review":'), raw.replace('"proof_id":', '"proof_id":null,"proof_id":'), raw.replace('"read_id": 41', '"read_id":4.1e1'), raw.replace('"revoke": false', '"revoke":null'), raw.replace('"topic_id": null', '"topic_id":"1"')]:
        assert profile_request_admission(bad)[1] is False
        with pytest.raises((DecodeError, ValueError)): decode_profile_request(bad)
    response = json.dumps({"jsonrpc": "2.0", "id": 42, "result": ACK})
    assert decode_matching_profile_response(response, 42, REVIEW)["result"] == ACK
    for rid, review in [(True, REVIEW), (41, REVIEW), (42, {**REVIEW, "read_id": 42}), (42, {**REVIEW, "boundary_id": "1"}), (42, {**REVIEW, "proof_id": "b" * 64})]:
        with pytest.raises(DecodeError): decode_matching_profile_response(response, rid, review)
    with pytest.raises(DecodeError): decode_profile_result("{}")
    assert from_wire(T.Empty, {"future": None}) == T.Empty()


def test_original_read_metadata_and_missing_metadata():
    params = {"account_id": "synthetic", "chat_id": "42", "topic_id": None}
    request = {"jsonrpc": "2.0", "id": 41, "method": "chats.get", "params": params}
    assert decode_read_request(json.dumps(request)) == request
    for bad in [{k: v for k, v in params.items() if k != "topic_id"}, {**params, "extra": True}]:
        with pytest.raises(DecodeError): decode_read_request(json.dumps({**request, "params": bad}))
    response = {"jsonrpc": "2.0", "id": 41, "result": {"conversation": {"ext": {"telegram": {"clear_history": META, "other": None}, "vendor": {"field": True}}}}}
    text = json.dumps(response)
    assert decode_read_response_metadata(text, 41).can_clear is True
    for bad in [text.replace('"read_id": 41', '"read_id":42'), text.replace('"clear_history":', '"clear_history":null,"clear_history":')]:
        with pytest.raises(DecodeError): decode_read_response_metadata(bad, 41)
    assert decode_read_response_metadata(json.dumps({"jsonrpc": "2.0", "id": 41, "result": {"conversation": {"ext": None}}}), 41) is None


def test_declarations_old_caps_and_registry():
    assert API_VERSION == "1.17.0" and len(METHODS) == 133
    caps = {"chat.get": True, "chat.clear": {"revoke": False, "review_profile": 1}}
    methods = ["chats.get", "chats.clear_history"]
    assert declarations_supported("1.11.0", "1.12.0", caps, methods)
    for bad in ["1.10.0", "2.11.0", "bad", None]:
        assert not declarations_supported(bad, "1.11.0", caps, methods)
    for bad in [True, {}, {"revoke": False}, {"revoke": False, "review_profile": True}, {"revoke": False, "review_profile": 1.0}, {"revoke": False, "review_profile": 1, "extra": None}]:
        assert not declarations_supported("1.11.0", "1.11.0", {**caps, "chat.clear": bad}, methods)
    assert "review_profile" not in to_wire(ChatClearParams(revoke=False))
    old = from_wire(T.ChatsClearHistoryParams, {"account_id": "a", "chat_id": "local:old", "revoke": None, "topic_id": None, "old": True})
    assert old.review is None
    assert to_wire(from_wire(T.ChatsClearHistoryResult, {})) == {}


def test_actual_connection_admission_and_result_validation():
    async def run():
        replies, calls = [], []
        result = ACK
        async def write(frame): replies.append(json.loads(frame))
        async def handler(ctx):
            calls.append(ctx.method)
            return result
        conn = Connection(asyncio.StreamReader(), write, handler)
        request = json.dumps({"jsonrpc": "2.0", "id": 42, "method": "chats.clear_history", "params": PARAMS})
        await conn._dispatch((request[:-1] + ',"params":{}}').encode())
        assert not calls and "error" in replies[-1]
        for value, valid in [(ACK, True), ({}, False), ({"clear_history": {**ACK["clear_history"], "read_id": 42}}, False), ({"clear_history": {**ACK["clear_history"], "version": True}}, False), ({**ACK, "extra": None}, False)]:
            result = value
            await conn._dispatch(request.encode())
            await conn.finish_inflight(1)
            assert ("result" in replies[-1]) is valid
            if valid: assert replies[-1]["result"] == ACK
        result = {"conversation": {"ext": {"telegram": {"clear_history": UNAVAILABLE}}}}
        await conn._dispatch(json.dumps({"jsonrpc": "2.0", "id": 41, "method": "chats.get", "params": {"account_id": "synthetic", "chat_id": "42", "topic_id": None}}).encode())
        await conn.finish_inflight(1)
        assert replies[-1]["result"] == result
    asyncio.run(run())


def test_actual_plugin_projection_precedes_null_omission():
    async def run():
        p = ClearHistoryPlugin()
        conn = Connection(asyncio.StreamReader(), lambda _: None, lambda _: None)
        ctx = RequestContext(conn, 41, "chats.get", {"account_id": "synthetic", "chat_id": "42", "topic_id": None})
        result = {"conversation": {"ext": {"telegram": {"clear_history": UNAVAILABLE}}}}
        async def handler(account, params): return result
        token = _current.set(ctx)
        try:
            assert await p._call(handler, None, {}, T.ChatsGetResult) == result
            ctx.method, ctx.id, ctx.raw_params = "chats.clear_history", 42, PARAMS
            result = ACK
            assert await p._call(handler, None, {}, T.ChatsClearHistoryResult) == ACK
            result = {}
            with pytest.raises(DecodeError): await p._call(handler, None, {}, T.ChatsClearHistoryResult)
        finally: _current.reset(token)
    asyncio.run(run())


@pytest.mark.parametrize("metadata,mutation", [
    (META, None),
    (UNAVAILABLE, None),
    (META, ("read_id", True)),
    (META, ("version", 1.0)),
    (META, ("can_clear", False)),
    (UNAVAILABLE, ("boundary_id", "1")),
])
def test_actual_typed_getter_results_accept_encoded_metadata_and_reject_mutations(metadata, mutation):
    async def run():
        encoded = to_wire(from_wire(T.ClearHistoryMetadata, metadata))
        if mutation is not None:
            encoded[mutation[0]] = mutation[1]
        result = T.ChatsGetResult(conversation=T.Conversation(
            id="42", kind="dm", ext={"telegram": {"clear_history": encoded}}))
        expected = {"conversation": {"id": "42", "kind": "dm",
                                   "ext": {"telegram": {"clear_history": metadata}}}}
        params = {"account_id": "synthetic", "chat_id": "42", "topic_id": None}
        replies = []
        async def write(frame): replies.append(json.loads(frame))
        async def connection_handler(ctx): return result
        async def plugin_handler(account, params): return result
        conn = Connection(asyncio.StreamReader(), write, connection_handler)
        plugin = ClearHistoryPlugin()
        token = _current.set(RequestContext(conn, 41, "chats.get", params))
        try:
            if mutation is None:
                assert await plugin._call(plugin_handler, None, {}, T.ChatsGetResult) == expected
            else:
                with pytest.raises(DecodeError):
                    await plugin._call(plugin_handler, None, {}, T.ChatsGetResult)
        finally:
            _current.reset(token)
        await conn._dispatch(json.dumps({"jsonrpc": "2.0", "id": 41,
                                         "method": "chats.get", "params": params}).encode())
        await conn.finish_inflight(1)
        if mutation is None:
            assert replies == [{"jsonrpc": "2.0", "id": 41, "result": expected}]
        else:
            assert len(replies) == 1 and "error" in replies[0] and "result" not in replies[0]
    asyncio.run(run())


def test_shared_frozen_raw_negative_table():
    fixture = json.loads((Path(__file__).parent / "fixtures/clear_history_raw.json").read_text())
    for case in fixture:
        assert profile_request_admission(case["raw"])[1] is case["valid"], case["name"]


def test_required_nulls_survive_nested_typed_wrappers():
    @dataclasses.dataclass
    class Wrapper:
        observations: list[T.ClearHistoryMetadata]
        final: T.ClearHistoryProfileParams
    value = Wrapper(observations=[UNAVAILABLE], final=PARAMS)
    expected = {"observations": [UNAVAILABLE], "final": PARAMS}
    assert to_wire(value) == expected
    assert to_wire(to_wire(value)) == expected
    typed = from_wire(T.ClearHistoryReview, REVIEW)
    typed.read_id = True
    with pytest.raises(DecodeError): to_wire(typed)
