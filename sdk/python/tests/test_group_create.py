"""API1.9 wire syntax only. No test DTO grants original sender settlement."""
import asyncio
import ast
from clear_history_frozen import method_defs, class_view, rust_view
import hashlib
import json
from dataclasses import dataclass
from pathlib import Path

import pytest
from contact_hub_sdk import API_VERSION, Connection, METHODS, Plugin, PluginError, types as T
from contact_hub_sdk.group_create import (
    MAX_PREVIEW_BYTES, MAX_REFUSAL_ERROR_BYTES, GroupCreateDetail,
    GroupCreateRefusalData, GroupCreateRefusalError, GroupCreateRefusalResponse,
    declarations_supported, decode_json, decode_preview_request,
    decode_preview_response, decode_refusal_error, decode_refusal_response,
    validate_intent, validate_refusal_error, validate_refusal_response,
    match_refusal_error, match_refusal_response, raw_members,
)
from contact_hub_sdk.wire import DecodeError, from_wire, to_wire, _method_result_payload
from conftest import validate

PARAMS = {"account_id": "synthetic", "title": "Study group", "user_id": "42"}
PREVIEW = {"title": "Study group", "user_id": "42", "user_label": None, "kind": None,
           "auto_delete_seconds": None, "can_create": False}
DETAIL = {"version": 1, "outcome": "not_created", "basis": "not_dispatched", "retry_safe": False}
ERROR = {"code": -32602, "message": "The group was not created.", "data": {"code": "INVALID_PARAMS", "group_create": DETAIL}}


@pytest.mark.parametrize("cls,value", [(T.GroupPreviewCreateParams, PARAMS), (T.GroupPreviewCreateResult, PREVIEW), (GroupCreateDetail, DETAIL)])
def test_exact_required_fields_and_duplicates(cls, value):
    assert to_wire(from_wire(cls, value)) == value
    for key in value:
        with pytest.raises(DecodeError): from_wire(cls, {k: v for k, v in value.items() if k != key})
        duplicate = json.dumps(value)[:-1] + ',' + json.dumps(key) + ':' + json.dumps(value[key]) + '}'
        with pytest.raises(DecodeError):
            if cls is GroupCreateDetail:
                decode_refusal_error(json.dumps(ERROR).replace(json.dumps(DETAIL), duplicate))
            else:
                decode_json(cls, duplicate)
    with pytest.raises(DecodeError): from_wire(cls, {**value, "extra": None})


def test_required_nulls_roundtrip_nested_typed_repeated_and_frozen_create():
    @dataclass
    class Wrapped:
        items: list[T.GroupPreviewCreateResult]
        by_name: dict[str, T.GroupPreviewCreateResult]
    raw = {"items": [PREVIEW], "by_name": {"chosen": PREVIEW}}
    value = from_wire(Wrapped, raw)
    for _ in range(3):
        value = to_wire(value)
        assert value == raw
    assert to_wire(_method_result_payload(PREVIEW, T.GroupPreviewCreateResult)) == PREVIEW
    old = from_wire(T.GroupCreateParams, {"account_id": "a", "title": "x", "user_ids": [], "kind": None, "about": None, "extra": 1})
    assert to_wire(old) == {"account_id": "a", "title": "x", "user_ids": []}
    assert from_wire(T.GroupCreateParams, {"account_id": "a", "title": "x", "user_ids": [], "kind": "channel"}).kind == "channel"


@pytest.mark.parametrize("key,bad", [("title", " "), ("title", "a\n"), ("title", "a\u202e"), ("title", "😀" * 65), ("title", "x" * 129), ("title", "\ud800"), ("user_id", 42), ("kind", "channel"), ("kind", "group"), ("can_create", 1), ("can_create", None), ("auto_delete_seconds", True), ("auto_delete_seconds", 0.0), ("auto_delete_seconds", -1), ("auto_delete_seconds", 2147483648), ("user_label", "\u061c"), ("user_label", "x" * 32769)])
def test_strict_types_title_bounds_and_safe_observations(key, bad):
    with pytest.raises(DecodeError): from_wire(T.GroupPreviewCreateResult, {**PREVIEW, key: bad})


def test_true_requires_complete_supported_facts_and_exact_intent():
    with pytest.raises(DecodeError): from_wire(T.GroupPreviewCreateResult, {**PREVIEW, "can_create": True})
    for ttl in (0, 2147483647):
        complete = {**PREVIEW, "can_create": True, "user_label": "Person", "kind": "basicGroup", "auto_delete_seconds": ttl}
        assert to_wire(from_wire(T.GroupPreviewCreateResult, complete)) == complete
    validate_intent(PREVIEW, PARAMS)
    with pytest.raises(DecodeError): validate_intent(PREVIEW, {**PARAMS, "title": "Other"})


@pytest.mark.parametrize("basis,codes", [("not_dispatched", [("INVALID_PARAMS", -32602), ("NOT_SUPPORTED", -32001), ("AUTH_REQUIRED", -32002), ("UNAVAILABLE", -32009)]), ("telegram_rejected", [("INVALID_PARAMS", -32602), ("FORBIDDEN", -32005)])])
def test_exact_refusal_pairs_and_typed_raw_envelopes(basis, codes):
    for code, number in codes:
        value = {**ERROR, "code": number, "data": {"code": code, "group_create": {**DETAIL, "basis": basis}}}
        typed = decode_refusal_error(json.dumps(value))
        assert to_wire(validate_refusal_error(typed)) == value
        frame = {"jsonrpc": "2.0", "id": 1, "error": value}
        typed_frame = decode_refusal_response(json.dumps(frame))
        assert to_wire(validate_refusal_response(typed_frame)) == frame


@pytest.mark.parametrize("path,bad", [(path, bad) for path in [("code",), ("data", "code"), ("data", "group_create", "version"), ("data", "group_create", "outcome"), ("data", "group_create", "basis"), ("data", "group_create", "retry_safe")] for bad in [None, True, 0, 2, 1.0, "unknown"]])
def test_refusal_strict_required_literals_and_code_pairs(path, bad):
    value = json.loads(json.dumps(ERROR))
    node = value
    for key in path[:-1]: node = node[key]
    node[path[-1]] = bad
    with pytest.raises(DecodeError): validate_refusal_error(value)


@pytest.mark.parametrize("code,number", [("FORBIDDEN", -32005), ("INVALID_PARAMS", -32005), ("INTERNAL", -32603), ("NETWORK", -32006), ("TIMEOUT", -32007), ("FLOOD_WAIT", -32003), ("FUTURE", -32602)])
def test_unknown_generic_and_mismatched_errors_are_not_positive_matches(code, number):
    with pytest.raises(DecodeError): validate_refusal_error({**ERROR, "code": number, "data": {**ERROR["data"], "code": code}})
    generic = PluginError.from_wire({"code": number, "message": "translated error", "data": {"code": code, "extra": True}})
    assert generic.group_create_detail() is None


def test_raw_nested_duplicate_extra_conflicting_envelopes_and_byte_caps():
    frame = json.dumps({"jsonrpc": "2.0", "id": 1, "error": ERROR})
    for bad in [frame.replace('"version": 1', '"version": 1,"version":1'), frame.replace('"id": 1', '"id":1,"\\u0069d":1'), frame.replace('"2.0"', '"1.0"'), frame.replace('"error":', '"method":"group.create","error":'), frame.replace('"error":', '"result":{},"error":'), frame.replace('"data": {', '"data":{"outcome_unknown":true,'), frame.replace('"message":', '"extra":null,"message":')]:
        with pytest.raises((DecodeError, ValueError)): decode_refusal_response(bad)
    for raw, cap, decoder in [(json.dumps(PREVIEW), MAX_PREVIEW_BYTES, lambda s: decode_json(T.GroupPreviewCreateResult, s)), (json.dumps(ERROR), MAX_REFUSAL_ERROR_BYTES, decode_refusal_error)]:
        padded = ' ' * (cap - len(raw.encode())) + raw
        decoder(padded)
        with pytest.raises(DecodeError): decoder(padded + ' ')
        key = "result" if cap == MAX_PREVIEW_BYTES else "error"
        parse = decode_preview_response if key == "result" else decode_refusal_response
        parse('{"jsonrpc":"2.0","id":1,"' + key + '":' + padded + '}')
        with pytest.raises(DecodeError): parse('{"jsonrpc":"2.0","id":1,"' + key + '": ' + padded + '}')
    with pytest.raises(DecodeError): decode_refusal_error(json.dumps(ERROR).replace('"version": 1', '"version": NaN'))
    request = json.dumps({"jsonrpc": "2.0", "id": 1, "method": "group.preview_create", "params": PARAMS})
    assert decode_preview_request(request)["params"] == PARAMS
    for bad in [request.replace('"user_id":', '"user_id":"42","user_id":'), request.replace('"id": 1', '"id":true'), request.replace('"method":', '"extra":null,"method":'), request.replace('group.preview_create', 'group.create')]:
        with pytest.raises((DecodeError, ValueError)): decode_preview_request(bad)


def test_actual_wire_admission_precedes_generic_decoding_and_preserves_frozen_create(monkeypatch):
    async def exercise():
        calls, replies, generic = [], [], []
        original_loads = json.loads
        def loads(raw, *args, **kwargs):
            if not kwargs and isinstance(raw, str) and '"jsonrpc"' in raw: generic.append(raw)
            return original_loads(raw, *args, **kwargs)
        monkeypatch.setattr(json, "loads", loads)
        async def write(frame): replies.append(original_loads(frame))
        async def handler(ctx): calls.append(ctx.method); return PREVIEW if ctx.method == "group.preview_create" else {"chat_id": "synthetic"}
        conn = Connection(asyncio.StreamReader(), write, handler)
        for body in [json.dumps({**PARAMS, "extra": None}), json.dumps(PARAMS)[:-1] + ',"title":"Other"}', ' ' * MAX_PREVIEW_BYTES + json.dumps(PARAMS)]:
            await conn._dispatch(('{"jsonrpc":"2.0","id":17,"method":"group.preview_create","params":' + body + '}\n').encode())
        assert not calls and not generic
        assert all(r["error"]["data"]["code"] == "INVALID_PARAMS" for r in replies)
        await conn._dispatch(b'{"jsonrpc":"2.0","id":18,"method":"group.create","params":{"account_id":"a","title":"x","user_ids":[],"kind":null,"about":null,"old":1,"old":2}}\n')
        await conn.finish_inflight(1)
        assert calls == ["group.create"] and len(generic) == 1
    asyncio.run(exercise())


def test_api19_negotiation_requires_both_versions_methods_and_literal_flags():
    assert API_VERSION == "1.18.0" and len(METHODS) == 134
    assert len([m for m in METHODS.values() if m.direction == "core_to_plugin"]) == 131
    row = METHODS["group.preview_create"]
    assert (row.timeout_seconds, row.progress, row.capability) == (60, False, "group.create.preview")
    caps = dict.fromkeys(("contacts.list", "chat.get", "group.create", "group.create.preview"), True)
    methods = ("contacts.list", "chats.get", "group.create", "group.preview_create")
    assert declarations_supported("1.9.0", "1.9.0", caps, methods)
    for old in ("1.8.0", "1.0.0", "2.9.0", "bad", None):
        assert not declarations_supported(old, "1.9.0", caps, methods)
        assert not declarations_supported("1.9.0", old, caps, methods)
    for bad in (False, None, {}, {"enabled": True}, 1, "true"):
        malformed = {**caps, "group.create.preview": bad}
        assert not Plugin._enabled(malformed, "group.create.preview")
        assert not declarations_supported("1.9.0", "1.9.0", malformed, methods)
    assert not declarations_supported("1.9.0", "1.9.0", caps, methods[:-1])


def test_frozen_registry_schema_and_generated_dto_definitions():
    root = Path(__file__).resolve().parents[3]
    fixture = json.loads((Path(__file__).parent / "fixtures/group_create_frozen.json").read_text())
    digest = lambda value: hashlib.sha256(json.dumps(value, sort_keys=True, separators=(",", ":")).encode()).hexdigest()
    from max_desktop_frozen import registry_view
    registry = json.loads((root / "schemas/methods/registry.json").read_text())
    assert digest([r for r in registry_view(registry["methods"]) if r["name"] not in {"group.preview_create", "group.preview_join_by_link", "chats.preview_pinned_order", "folders.preview_rules", "account.preview_sign_out"}]) == fixture["registry"]
    schemas = {}
    for file in sorted((root / "schemas/methods").glob("*.json")):
        if file.name == "registry.json": continue
        defs = method_defs(json.loads(file.read_text())["$defs"])
        schemas[file.name] = {key: value for key, value in defs.items() if not key.startswith(("group.preview_create.", "group.preview_join_by_link."))}
    assert digest(schemas) == fixture["method_defs"]
    for name in ("types", "capabilities"):
        tree = ast.parse((root / f"sdk/python/src/contact_hub_sdk/{name}.py").read_text())
        classes = [class_view(node) for node in tree.body if isinstance(node, ast.ClassDef) and class_view(node) is not None and node.name not in {"GroupPreviewCreateParams", "GroupPreviewCreateResult", "GroupPreviewJoinByLinkParams", "GroupPreviewJoinByLinkResult"}]
        assert digest(classes) == fixture[name + "_classes"]
    for name in ("methods", "dto", "common", "capabilities_gen"):
        text = rust_view((root / f"crates/ch-protocol/src/{name}.rs").read_text(), name)
        if name == "methods":
            text = text.split("\n// API1.9 additive closed preview;")[0]
        if name == "capabilities_gen":
            text = text.replace('        GroupJoinByLinkPreview = "group.join_by_link.preview",\n', '')
            text = text.replace('        GroupCreatePreview = "group.create.preview",\n', '')
        text = text.replace("API v1.10.0", "API v1.8.0")
        assert hashlib.sha256(text.encode()).hexdigest() == fixture["rust_" + name]



def test_schema_definitions_and_required_nulls_agree_with_new_codecs():
    for value, ref in [(PARAMS, "methods/groups.json#/$defs/group.preview_create.params"),
                       (PREVIEW, "methods/groups.json#/$defs/group.preview_create.result"),
                       (DETAIL, "errors.json#/$defs/GroupCreateDetail")]:
        validate(value, ref)
        for field in value:
            with pytest.raises(AssertionError): validate({key: v for key, v in value.items() if key != field}, ref)
        with pytest.raises(AssertionError): validate({**value, "extra": None}, ref)
    with pytest.raises(AssertionError): validate({**PREVIEW, "can_create": True}, "methods/groups.json#/$defs/group.preview_create.result")
    for bad in (True, 1.5, {}):
        with pytest.raises(AssertionError): validate({**PREVIEW, "auto_delete_seconds": bad}, "methods/groups.json#/$defs/group.preview_create.result")


def test_message_matchers_require_the_fixed_local_constant_and_never_accept_generic_errors():
    message = "The group was not created."
    frame = {"jsonrpc": "2.0", "id": 1, "error": ERROR}
    assert match_refusal_error(json.dumps(ERROR), message) is not None
    assert match_refusal_response(json.dumps(frame), message) is not None
    assert match_refusal_response(decode_refusal_response(json.dumps(frame)), message) is not None
    assert match_refusal_error({**ERROR, "message": "translated remote error"}, message) is None
    assert match_refusal_response({**frame, "extra": None}, message) is None
    assert match_refusal_error(PluginError.from_wire(ERROR), message) is None
    assert match_refusal_response(frame, "bad\nconstant") is None


def test_actual_preview_result_encoding_rejects_malformed_handler_results():
    async def exercise():
        for malformed in (None, False, {}, {key: value for key, value in PREVIEW.items() if key != "kind"}, {**PREVIEW, "can_create": True}, {**PREVIEW, "extra": None}):
            replies = []
            async def write(frame): replies.append(json.loads(frame))
            async def handler(ctx): return malformed
            conn = Connection(asyncio.StreamReader(), write, handler)
            await conn._dispatch((json.dumps({"jsonrpc": "2.0", "id": 1, "method": "group.preview_create", "params": PARAMS}) + "\n").encode())
            await conn.finish_inflight(1)
            assert "result" not in replies[-1]
            assert replies[-1]["error"]["data"]["code"] == "INTERNAL"
            assert "group_create" not in replies[-1]["error"]["data"]
    asyncio.run(exercise())


def test_raw_presence_helper_preserves_nulls_escaped_duplicate_keys_and_nested_bytes():
    fields = raw_members('{"kind": null,"\\u006bind":"group","about":null,"nested": {"x":1,"x":2}}')
    assert [key for key, raw in fields] == ["kind", "kind", "about", "nested"]
    assert fields[0][1] == " null"
    assert [key for key, raw in raw_members(fields[-1][1])] == ["x", "x"]


def test_whole_frame_caps_include_outer_whitespace_without_consuming_body_budget():
    from contact_hub_sdk.group_create import MAX_PREVIEW_FRAME_BYTES, MAX_REFUSAL_FRAME_BYTES
    for cap, frame, decoder in [(MAX_PREVIEW_FRAME_BYTES, {"jsonrpc": "2.0", "id": 1, "result": PREVIEW}, decode_preview_response),
                                (MAX_REFUSAL_FRAME_BYTES, {"jsonrpc": "2.0", "id": 1, "error": ERROR}, decode_refusal_response)]:
        raw = json.dumps(frame)
        padded = ' ' * (cap - len(raw.encode())) + raw
        decoder(padded)
        with pytest.raises(DecodeError): decoder(padded + ' ')
    observed = {**PREVIEW, "user_label": "я" * 16384}
    from_wire(T.GroupPreviewCreateResult, observed)
    with pytest.raises(DecodeError): from_wire(T.GroupPreviewCreateResult, {**observed, "user_label": observed["user_label"] + "я"})


@pytest.mark.parametrize("label", [None, "Person", "Участник"])
def test_nullable_label_schema_applies_unsafe_pattern_only_to_strings(label):
    value = {**PREVIEW, "user_label": label}
    validate(value, "methods/groups.json#/$defs/group.preview_create.result")
    assert to_wire(from_wire(T.GroupPreviewCreateResult, value)) == value
    for bad in ("", " ", "bad\nlabel", "bad\u202elabel"):
        with pytest.raises(AssertionError):
            validate({**value, "user_label": bad}, "methods/groups.json#/$defs/group.preview_create.result")


@pytest.mark.parametrize("basis,code,number", [
    ("not_dispatched", "INVALID_PARAMS", -32602),
    ("not_dispatched", "NOT_SUPPORTED", -32001),
    ("not_dispatched", "AUTH_REQUIRED", -32002),
    ("not_dispatched", "UNAVAILABLE", -32009),
    ("telegram_rejected", "INVALID_PARAMS", -32602),
    ("telegram_rejected", "FORBIDDEN", -32005),
])
@pytest.mark.parametrize("suffix", [".0", "e0", "E+0", ".0e0"])
def test_matching_float_refusal_codes_are_rejected_raw_dict_and_typed(basis, code, number, suffix):
    detail = {**DETAIL, "basis": basis}
    value = {**ERROR, "code": number, "data": {"code": code, "group_create": detail}}
    message = value["message"]
    frame = {"jsonrpc": "2.0", "id": 1, "error": value}
    # The integer pair is valid; spelling that same number as a float must fail.
    assert match_refusal_error(value, message) is not None
    assert match_refusal_response(frame, message) is not None
    raw = json.dumps(value).replace('"code": ' + str(number), '"code": ' + str(number) + suffix, 1)
    raw_frame = json.dumps(frame).replace('"code": ' + str(number), '"code": ' + str(number) + suffix, 1)
    for malformed in (raw, json.loads(raw)):
        assert match_refusal_error(malformed, message) is None
    for malformed in (raw_frame, json.loads(raw_frame)):
        assert match_refusal_response(malformed, message) is None
    with pytest.raises(DecodeError): decode_refusal_error(raw)
    with pytest.raises(DecodeError): decode_refusal_response(raw_frame)
    with pytest.raises(DecodeError): validate_refusal_error(json.loads(raw))
    with pytest.raises(DecodeError): validate_refusal_response(json.loads(raw_frame))
    typed = GroupCreateRefusalError(code=float(number), message=message,
        data=GroupCreateRefusalData(code=code, group_create=GroupCreateDetail(**detail)))
    typed_frame = GroupCreateRefusalResponse(jsonrpc="2.0", id=1, error=typed)
    with pytest.raises(DecodeError): validate_refusal_error(typed)
    with pytest.raises(DecodeError): validate_refusal_response(typed_frame)
    assert match_refusal_error(typed, message) is None
    assert match_refusal_response(typed_frame, message) is None


def test_specialized_refusal_integer_guard_preserves_generic_wire_coercion():
    @dataclass
    class ExistingIntegerPolicy:
        code: int
    assert from_wire(ExistingIntegerPolicy, {"code": -32602.0}).code == -32602
