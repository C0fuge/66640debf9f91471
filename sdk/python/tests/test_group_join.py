"""Synthetic API1.10 source foundation boundaries; no Telegram or private authority."""
import ast
from clear_history_frozen import method_defs, class_view, rust_view
import asyncio
import copy
import dataclasses
import hashlib
import json
from pathlib import Path

import pytest

from contact_hub_sdk import API_VERSION, Connection, DecodeError, METHODS, Plugin, PluginError, from_wire, to_wire, types as T
from contact_hub_sdk.group_join import (
    MAX_PREVIEW_BYTES, MAX_PREVIEW_FRAME_BYTES, MAX_REFUSAL_ERROR_BYTES, MAX_REFUSAL_FRAME_BYTES,
    MAX_TEXT_BYTES, REFUSAL_MESSAGE, GroupJoinByLinkProfileParams, GroupJoinByLinkProfileResult,
    GroupJoinDetail, GroupJoinRefusalData, GroupJoinRefusalError, GroupJoinRefusalResponse,
    canonical_channel_id, declarations_supported, decode_json, decode_preview_request,
    decode_preview_response, decode_profile_request, decode_profile_result,
    decode_profile_response, decode_refusal_error, decode_refusal_response, invite_hash,
    match_refusal_error, match_refusal_response, preview_request_admission,
)
from contact_hub_sdk.wire import _method_result_payload
from conftest import validate

PARAMS = {"account_id": "synthetic", "link": "https://t.me/+Synthetic_42-"}
PREVIEW = {"chat_id": "-1000000000042", "title": "Synthetic group", "about": "", "kind": "supergroup", "state": "eligible", "can_join": True}
UNAVAILABLE = {"chat_id": None, "title": None, "about": None, "kind": None, "state": "unavailable", "can_join": False}
DETAIL = {"version": 1, "outcome": "not_performed", "basis": "not_dispatched", "retry_safe": False}
ERROR = {"code": -32602, "message": REFUSAL_MESSAGE, "data": {"code": "INVALID_PARAMS", "group_join": DETAIL}}


@pytest.mark.parametrize("cls,value", [(T.GroupPreviewJoinByLinkParams, PARAMS), (T.GroupPreviewJoinByLinkResult, PREVIEW), (T.GroupPreviewJoinByLinkResult, UNAVAILABLE), (GroupJoinByLinkProfileParams, PARAMS), (GroupJoinByLinkProfileResult, {"chat_id": PREVIEW["chat_id"], "pending": False}), (GroupJoinDetail, DETAIL), (GroupJoinRefusalError, ERROR)])
def test_exact_required_fields_raw_dict_typed_roundtrip(cls, value):
    assert to_wire(from_wire(cls, value)) == value
    assert to_wire(decode_json(cls, json.dumps(value))) == value
    assert to_wire(from_wire(cls, dataclasses.asdict(from_wire(cls, value)))) == value
    for key in value:
        with pytest.raises(DecodeError): from_wire(cls, {k: v for k, v in value.items() if k != key})
    with pytest.raises(DecodeError): from_wire(cls, {**value, "extra": None})
    raw = json.dumps(value)
    key = next(iter(value))
    with pytest.raises(DecodeError): decode_json(cls, raw.replace('"' + key + '":', '"' + key + '":null,"' + key + '":', 1))


def test_required_nulls_survive_nested_and_actual_method_encoding():
    @dataclasses.dataclass
    class Wrapper:
        items: list[T.GroupPreviewJoinByLinkResult]
        mapping: dict[str, T.GroupPreviewJoinByLinkResult]
    result = Wrapper(items=[UNAVAILABLE], mapping={"one": UNAVAILABLE})
    wire = to_wire(result)
    assert wire == {"items": [UNAVAILABLE], "mapping": {"one": UNAVAILABLE}}
    assert to_wire(wire) == wire
    assert to_wire(_method_result_payload(UNAVAILABLE, T.GroupPreviewJoinByLinkResult)) == UNAVAILABLE
    # Unrelated dictionaries retain the frozen omit-null behavior.
    assert to_wire({"chat_id": None}) == {}


@pytest.mark.parametrize("link", ["https://t.me/+A", "https://t.me/joinchat/A_9-", "https://t.me/+" + "x" * (2048 - len("https://t.me/+"))])
def test_literal_invite(link):
    assert invite_hash(link) == link.rsplit("/", 1)[-1].removeprefix("+")
    validate({**PARAMS, "link": link}, "methods/groups.json#/$defs/group.preview_join_by_link.params")


@pytest.mark.parametrize("link", ["", " https://t.me/+A", "https://t.me/+A ", "https://t.me/+A\n", "https://t.me/+A\x00", "https://t.me/+A?x", "https://t.me/+A#x", "https://t.me/+A/", "https://t.me/+", "https://t.me/joinchat/", "https://T.me/+A", "http://t.me/+A", "https://t.me:443/+A", "https://u@t.me/+A", "https://t.me/+%41", "https://t.me/username", "tg://join?invite=A", "https://t.me/+А", "https://t.me/\\+A", "https://t.me/+" + "x" * 2036, None, 1])
def test_literal_invite_rejects_normalization_and_other_inputs(link):
    with pytest.raises(DecodeError): invite_hash(link)
    with pytest.raises(DecodeError): from_wire(T.GroupPreviewJoinByLinkParams, {**PARAMS, "link": link})
    with pytest.raises(AssertionError): validate({**PARAMS, "link": link}, "methods/groups.json#/$defs/group.preview_join_by_link.params")


def test_complete_coherence_matrix_and_safe_observed_unavailable_nulls():
    for value in [PREVIEW, {**PREVIEW, "state": "already_member", "can_join": False}, *[{**UNAVAILABLE, "title": title, "about": about} for title in [None, "Observed", ""] for about in [None, "Observed", ""]]]:
        assert to_wire(from_wire(T.GroupPreviewJoinByLinkResult, value)) == value
        validate(value, "methods/groups.json#/$defs/group.preview_join_by_link.result")
    for state in ["eligible", "already_member", "unavailable", "alreadyMember", None]:
        for can in [True, False, None, 0, 1]:
            value = {**PREVIEW, "state": state, "can_join": can}
            valid = (state == "eligible" and can is True) or (state == "already_member" and can is False)
            if valid: continue
            with pytest.raises(DecodeError): from_wire(T.GroupPreviewJoinByLinkResult, value)
    for key, bad in [("chat_id", None), ("title", None), ("title", " "), ("about", None), ("kind", None), ("kind", "channel"), ("title", "x\n"), ("about", "\u202e"), ("title", "\ud800"), ("about", "x" * (MAX_TEXT_BYTES + 1))]:
        with pytest.raises(DecodeError): from_wire(T.GroupPreviewJoinByLinkResult, {**PREVIEW, key: bad})
    for key in ("chat_id", "kind"):
        with pytest.raises(DecodeError): from_wire(T.GroupPreviewJoinByLinkResult, {**UNAVAILABLE, key: PREVIEW[key]})


@pytest.mark.parametrize("chat_id,valid", [("-1000000000001", True), ("-9223373036854775807", True), ("-1000000000000", False), ("-9223373036854775808", False), ("-01000000000001", False), ("-1000000000042\n", False), ("42", False), ("-42", False), (None, False), (True, False), ("-١٠٠٠٠٠٠٠٠٠٠٠١", False)])
def test_canonical_marked_channel_ids(chat_id, valid):
    assert canonical_channel_id(chat_id) is valid
    for cls in [T.GroupPreviewJoinByLinkResult, GroupJoinByLinkProfileResult]:
        value = {**PREVIEW, "chat_id": chat_id} if cls is T.GroupPreviewJoinByLinkResult else {"chat_id": chat_id, "pending": False}
        if valid: from_wire(cls, value)
        else:
            with pytest.raises(DecodeError): from_wire(cls, value)
    if valid: validate({**PREVIEW, "chat_id": chat_id}, "methods/groups.json#/$defs/group.preview_join_by_link.result")
    else:
        with pytest.raises(AssertionError): validate({**PREVIEW, "chat_id": chat_id}, "methods/groups.json#/$defs/group.preview_join_by_link.result")


def test_profile_success_is_separate_from_frozen_final_dto():
    @dataclasses.dataclass
    class FrozenInteger:
        value: int
    # The new strict fields do not change the generic decoder's old float policy.
    assert from_wire(FrozenInteger, {"value": 1.0}).value == 1
    assert decode_profile_result(json.dumps({"chat_id": PREVIEW["chat_id"], "pending": False})).pending is False
    for value in [{"pending": False}, {"chat_id": None, "pending": False}, {"chat_id": PREVIEW["chat_id"], "pending": True}, {"chat_id": PREVIEW["chat_id"], "pending": 0}, {"chat_id": PREVIEW["chat_id"], "pending": False, "extra": 1}]:
        with pytest.raises(DecodeError): decode_profile_result(json.dumps(value))
    for value in [{"pending": True}, {"chat_id": None, "pending": False}, {"pending": False, "extra": 1}]:
        assert from_wire(T.GroupJoinByLinkResult, value).chat_id is None
        validate(value, "methods/groups.json#/$defs/group.join_by_link.result")
    assert to_wire(from_wire(T.GroupJoinByLinkParams, {**PARAMS, "link": "frozen unsupported syntax", "extra": True}))["link"] == "frozen unsupported syntax"


@pytest.mark.parametrize("basis,codes", [("not_dispatched", {"INVALID_PARAMS": -32602, "NOT_SUPPORTED": -32001, "AUTH_REQUIRED": -32002, "UNAVAILABLE": -32009}), ("telegram_rejected", {"INVALID_PARAMS": -32602, "FORBIDDEN": -32005})])
def test_refusal_exact_pairs_and_fixed_message(basis, codes):
    for code, number in codes.items():
        error = {**ERROR, "code": number, "data": {"code": code, "group_join": {**DETAIL, "basis": basis}}}
        for value in [error, json.dumps(error), from_wire(GroupJoinRefusalError, error)]:
            assert match_refusal_error(value) is not None
        response = {"jsonrpc": "2.0", "id": 1, "error": error}
        for value in [response, json.dumps(response), from_wire(GroupJoinRefusalResponse, response)]:
            assert match_refusal_response(value) is not None


@pytest.mark.parametrize("path,bad", [(("code",), -32602.0), (("code",), True), (("code",), -32005), (("message",), REFUSAL_MESSAGE + " "), (("data", "code"), "UNKNOWN"), (("data", "code"), "FORBIDDEN"), (("data", "group_join", "version"), 1.0), (("data", "group_join", "version"), True), (("data", "group_join", "outcome"), "not_created"), (("data", "group_join", "basis"), "unknown"), (("data", "group_join", "retry_safe"), 0)])
def test_refusal_rejects_coercion_unknown_pairs_and_foreign_details(path, bad):
    error = copy.deepcopy(ERROR)
    parent = error
    for key in path[:-1]: parent = parent[key]
    parent[path[-1]] = bad
    assert match_refusal_error(error) is None
    assert match_refusal_error(json.dumps(error)) is None
    with pytest.raises(DecodeError): from_wire(GroupJoinRefusalError, error)


def test_raw_refusals_duplicates_exponents_bounds_and_typed_mutation():
    raw = json.dumps(ERROR)
    for broken in [raw.replace('"code": -32602', '"code": -32602.0'), raw.replace('"code": -32602', '"code": -3.2602e4'), raw.replace('"version": 1', '"version": 1e0'), raw.replace('"version": 1', '"version": 1,"version":1'), raw.replace('"data":', '"extra":null,"data":'), raw.replace('"group_join":', '"group_create":'), raw.replace('"code": "INVALID_PARAMS"', '"code": "INVALID_PARAMS","extra":null')]:
        assert match_refusal_error(broken) is None
    assert decode_refusal_error(" " * (MAX_REFUSAL_ERROR_BYTES - len(raw)) + raw)
    assert match_refusal_error(" " * (MAX_REFUSAL_ERROR_BYTES + 1 - len(raw)) + raw) is None
    typed = from_wire(GroupJoinRefusalError, ERROR)
    typed.code = float(typed.code)
    assert match_refusal_error(typed) is None
    typed = from_wire(GroupJoinRefusalError, ERROR)
    typed.data.group_join.version = 1.0
    assert match_refusal_error(typed) is None
    generic = PluginError.from_wire({**ERROR, "data": {**ERROR["data"], "extra": 1}})
    assert generic.group_join_detail() is not None
    assert match_refusal_error(generic.to_wire()) is None
    assert PluginError.from_wire({**ERROR, "data": {"code": "INVALID_PARAMS", "group_join": {**DETAIL, "version": 1.0}}}).group_join_detail() is None


def test_raw_envelopes_strict_ids_body_bounds_and_foreign_methods():
    request = json.dumps({"jsonrpc": "2.0", "id": 1, "method": "group.preview_join_by_link", "params": PARAMS})
    assert decode_preview_request(request)["params"] == PARAMS
    assert decode_profile_request(request.replace('group.preview_join_by_link', 'group.join_by_link'))["params"] == PARAMS
    for raw_id in ["true", "null", '"1"', "1.0", "1e0", "0", "-1", "9223372036854775808"]:
        with pytest.raises(DecodeError): decode_preview_request(request.replace('"id": 1', '"id": ' + raw_id))
    for broken in [request.replace('"id": 1', '"id":1,"id":1'), request.replace('"method":', '"extra":null,"method":'), request.replace('"link":', '"link":"x","link":'), request.replace('group.preview_join_by_link', 'group.create')]:
        with pytest.raises(DecodeError): decode_preview_request(broken)
    assert preview_request_admission(request) == (1, True)
    assert preview_request_admission(request.replace('"id": 1', '"id":1.0')) == (1.0, False)
    assert preview_request_admission(request.replace('group.preview_join_by_link', 'group.join_by_link')) is None
    response = json.dumps({"jsonrpc": "2.0", "id": 1, "result": UNAVAILABLE})
    assert decode_preview_response(response)["result"] == UNAVAILABLE
    assert decode_profile_response(json.dumps({"jsonrpc": "2.0", "id": 1, "result": {"chat_id": PREVIEW["chat_id"], "pending": False}}))
    for broken in [response.replace('"id": 1', '"id": 1e0'), response.replace('"result":', '"error":null,"result":'), response.replace('"about": null', '"about":null,"about":null')]:
        with pytest.raises(DecodeError): decode_preview_response(broken)
    for cap, raw, decoder in [(MAX_PREVIEW_BYTES, json.dumps(UNAVAILABLE), lambda s: decode_json(T.GroupPreviewJoinByLinkResult, s)), (MAX_PREVIEW_FRAME_BYTES, response, decode_preview_response), (MAX_REFUSAL_FRAME_BYTES, json.dumps({"jsonrpc": "2.0", "id": 1, "error": ERROR}), decode_refusal_response)]:
        assert decoder(" " * (cap - len(raw)) + raw)
        with pytest.raises(DecodeError): decoder(" " * (cap + 1 - len(raw)) + raw)
    # Padding of the original nested body counts even inside a valid frame cap.
    with pytest.raises(DecodeError): decode_preview_response(response.replace('"result": ', '"result": ' + ' ' * MAX_PREVIEW_BYTES))


def test_api_arithmetic_literal_capability_and_old_declaration_preservation():
    assert API_VERSION == "1.18.0" and len(METHODS) == 134
    assert sum(m.direction == "core_to_plugin" for m in METHODS.values()) == 131
    row = METHODS["group.preview_join_by_link"]
    assert (row.direction, row.capability, row.timeout_seconds, row.progress) == ("core_to_plugin", "group.join_by_link.preview", 60, False)
    methods = ("chats.get", "group.join_by_link", "group.preview_join_by_link")
    caps = {k: True for k in ("chat.get", "group.join_by_link", "group.join_by_link.preview")}
    assert declarations_supported("1.10.0", "1.10.0", caps, methods)
    for old in ["1.9.0", "2.10.0", "1.010.0", None, "unknown"]:
        assert not declarations_supported(old, "1.10.0", caps, methods)
        assert not declarations_supported("1.10.0", old, caps, methods)
    for key in caps:
        for bad in [None, False, 1, "true", [], {}, {"on": True}]:
            assert not declarations_supported("1.10.0", "1.10.0", {**caps, key: bad}, methods)
    assert not declarations_supported("1.10.0", "1.10.0", caps, methods[:-1])
    for bad in [None, False, 1, "true", [], {}, {"on": True}]:
        assert not Plugin._enabled({"group.join_by_link.preview": bad}, "group.join_by_link.preview")
    assert Plugin._enabled({"group.join_by_link.preview": True}, "group.join_by_link.preview")
    assert Plugin._enabled({"group.join_by_link": {}}, "group.join_by_link")


def test_named_sdk_preview_raw_admission_and_result_validation():
    async def run():
        calls, replies = [], []
        async def handler(ctx):
            calls.append(ctx.method)
            return UNAVAILABLE
        conn = Connection(None, None, handler)
        async def respond(rid, **kw): replies.append((rid, kw))
        conn._respond = respond
        request = json.dumps({"jsonrpc": "2.0", "id": 1, "method": "group.preview_join_by_link", "params": PARAMS})
        for broken in [request.replace('"id": 1', '"id": 1.0'), request.replace('"link":', '"link":"x","link":')]:
            await conn._dispatch(broken.encode())
        assert not calls and len(replies) == 2
        for rid, response in replies:
            assert response["error"].code == "INVALID_PARAMS"
            assert "group_join" not in response["error"].data
    asyncio.run(run())


def test_frozen_sources_remain_unchanged():
    root = Path(__file__).resolve().parents[3]
    fixture = json.loads((Path(__file__).parent / "fixtures/group_join_frozen.json").read_text())
    digest = lambda value: hashlib.sha256(json.dumps(value, sort_keys=True, separators=(",", ":")).encode()).hexdigest()
    from max_desktop_frozen import registry_view
    registry = json.loads((root / "schemas/methods/registry.json").read_text())
    assert digest([r for r in registry_view(registry["methods"]) if r["name"] not in {"group.preview_join_by_link", "chats.preview_pinned_order", "folders.preview_rules", "account.preview_sign_out"}]) == fixture["registry"]
    schemas = {}
    for file in sorted((root / "schemas/methods").glob("*.json")):
        if file.name == "registry.json": continue
        schemas[file.name] = {key: value for key, value in method_defs(json.loads(file.read_text())["$defs"]).items() if not key.startswith("group.preview_join_by_link.")}
    assert digest(schemas) == fixture["method_defs"]
    for name in ("types", "capabilities"):
        tree = ast.parse((root / f"sdk/python/src/contact_hub_sdk/{name}.py").read_text())
        classes = [class_view(node) for node in tree.body if isinstance(node, ast.ClassDef) and class_view(node) is not None and node.name not in {"GroupPreviewJoinByLinkParams", "GroupPreviewJoinByLinkResult"}]
        assert digest(classes) == fixture[name + "_classes"]
    for name in ("methods", "dto", "common", "capabilities_gen"):
        text = rust_view((root / f"crates/ch-protocol/src/{name}.rs").read_text(), name)
        if name == "methods": text = text.split("\n// API1.10 additive closed preview;")[0]
        if name == "capabilities_gen": text = text.replace('        GroupJoinByLinkPreview = "group.join_by_link.preview",\n', '')
        text = text.replace("API v1.10.0", "API v1.9.0")
        assert hashlib.sha256(text.encode()).hexdigest() == fixture["rust_" + name]


def test_actual_named_method_results_validate_and_keep_explicit_nulls():
    async def run():
        replies = []
        result = UNAVAILABLE
        async def write(frame): replies.append(json.loads(frame))
        async def handler(ctx): return result
        conn = Connection(asyncio.StreamReader(), write, handler)
        for rid, value, valid in [(1, UNAVAILABLE, True), (2, {**PREVIEW, "can_join": False}, False), (3, {k: v for k, v in UNAVAILABLE.items() if k != "about"}, False), (4, {**UNAVAILABLE, "extra": None}, False)]:
            result = value
            await conn._dispatch(json.dumps({"jsonrpc": "2.0", "id": rid, "method": "group.preview_join_by_link", "params": PARAMS}).encode())
            await conn.finish_inflight(1)
            if valid: assert replies[-1]["result"] == UNAVAILABLE
            else:
                assert "error" in replies[-1]
                assert "group_join" not in replies[-1]["error"]["data"]
    asyncio.run(run())
