"""Synthetic reviewed syntax regressions; no native authority or remote effects."""
import asyncio
import ast
import copy
import dataclasses
import hashlib
import json
from datetime import UTC, datetime
from pathlib import Path

import pytest
from contact_hub_sdk import API_VERSION, Connection, DecodeError, METHODS, Plugin, from_wire, method, to_wire, types as T
from contact_hub_sdk.chat_leave import (
    decode_json, decode_profile_request, decode_profile_result, decode_read_request,
    decode_profile_response, decode_matching_profile_response, decode_read_response_metadata,
    declarations_supported, profile_request_admission, normalize_result,
)
from conftest import validate
from pinned_order_frozen import method_defs as pinned_defs, class_node as pinned_class, rust_view as pinned_rust

REVIEW = {"proof_id": "a" * 64, "read_id": 41}
PARAMS = {"account_id": "synthetic", "chat_id": "-7", "delete": False, "review": REVIEW}
ACK = {"chat_leave": {"version": 1, **REVIEW}}
META = {"version": 1, "can_leave": True, "kind": "basicGroup", "peer_label": "Group <literal> & 😀", **REVIEW}
OFF = {"version": 1, "can_leave": False, "kind": None, "peer_label": None, "proof_id": None, "read_id": None}
CONVERSATION = {"id": "-7", "kind": "group", "title": META["peer_label"], "about": None}
CLEAR_OFF = {"version":1,"can_clear":False,"kind":None,"boundary_id":None,"peer_label":None,"proof_id":None,"read_id":None}
CAP = {"review_profile": 1, "delete": False, "kinds": ["basicGroup", "supergroup", "broadcast"]}


class LeavePlugin(Plugin):
    @method("messages.fetch_recent")
    async def fetch(self, account, params: T.MessagesFetchRecentParams):
        return T.PagedMessagesResult(messages=[])

    @method("messages.send")
    async def send(self, account, params: T.MessagesSendParams):
        return T.MessageResult(message=T.Message(id="synthetic", chat_id=params.chat_id, direction="out",
                                               sent_at=datetime(2026, 12, 5, tzinfo=UTC)))


def test_shared_original_raw_table():
    for case in json.loads((Path(__file__).parent / "fixtures/chat_leave_raw.json").read_text()):
        cls = getattr(T, case["type"])
        if case["valid"]:
            encoded = to_wire(decode_json(cls, case["raw"]))
            assert encoded == json.loads(case["raw"]), case["name"]
            validate(encoded, f'chat_leave.json#/$defs/{case["type"]}')
        else:
            with pytest.raises((DecodeError, ValueError), match="."):
                decode_json(cls, case["raw"])


def test_frozen_delete_empty_and_required_null_wrapper_policy():
    for delete in [{}, {"delete": None}, {"delete": False}, {"delete": True}]:
        broad = from_wire(T.ChatsLeaveParams, {"account_id": "a", "chat_id": "-7", **delete, "future": True})
        assert to_wire(broad) == {"account_id": "a", "chat_id": "-7", **{k:v for k,v in delete.items() if v is not None}}
    assert to_wire(from_wire(T.ChatsLeaveResult, {"future": True})) == {}
    @dataclasses.dataclass
    class Wrapper:
        reads: list[T.ChatLeaveMetadata]
        final: T.ChatLeaveProfileParams
    expected = {"reads": [OFF], "final": PARAMS}
    assert to_wire(Wrapper(reads=[OFF], final=PARAMS)) == expected
    assert to_wire(to_wire(Wrapper(reads=[OFF], final=PARAMS))) == expected
    with pytest.raises(DecodeError): to_wire(Wrapper(reads=[OFF], final={**PARAMS, "delete": None}))
    ordinary = from_wire(T.Conversation, CONVERSATION)
    assert "about" not in to_wire(ordinary)


def test_original_envelopes_and_response_tuple_are_lossless():
    raw = json.dumps({"jsonrpc": "2.0", "id": 42, "method": "chats.leave", "params": PARAMS})
    assert profile_request_admission(raw) == (42, True)
    for bad in [raw.replace('"params":', '"params":{},"params":'), raw[:-1]+',"params":{}}',
                raw.replace('"review":', '"review":null,"review":'), raw.replace('"read_id": 41', '"read_id":4.1e1'),
                raw.replace('"id": 42', '"id":42,"\\u0069d":42')]:
        assert bad != raw and profile_request_admission(bad)[1] is False
        with pytest.raises(DecodeError): decode_profile_request(bad)
    read = {"jsonrpc": "2.0", "id": 41, "method": "chats.get", "params": {"account_id": "synthetic", "chat_id": "-7"}}
    assert decode_read_request(json.dumps(read)) == read
    response = json.dumps({"jsonrpc": "2.0", "id": 42, "result": ACK})
    assert decode_matching_profile_response(response, 42, REVIEW)["result"] == ACK
    for rid in [41, True]:
        with pytest.raises(DecodeError): decode_matching_profile_response(response, rid, REVIEW)
    with pytest.raises(DecodeError): decode_matching_profile_response(response, 42, {**REVIEW, "read_id": 42})
    with pytest.raises(DecodeError): decode_profile_result("{}")
    with pytest.raises(DecodeError): decode_profile_response(response.replace('"chat_leave":', '"chat_leave":null,"chat_leave":'))
    with pytest.raises(DecodeError): decode_profile_request(' ' * 135169 + raw)


def test_original_metadata_agrees_with_title_kind_and_request_id():
    for metadata in [META, OFF]:
        result = {"conversation": {**CONVERSATION, "ext": {"telegram": {"chat_leave": metadata, "clear_history": CLEAR_OFF}}}}
        encoded = to_wire(normalize_result(result, profile=False, read_id=41))
        assert encoded["conversation"]["ext"]["telegram"]["chat_leave"] == metadata
        assert encoded["conversation"]["ext"]["telegram"]["clear_history"] == CLEAR_OFF
        raw = json.dumps({"jsonrpc": "2.0", "id": 41, "result": result})
        assert decode_read_response_metadata(raw, 41).can_leave is metadata["can_leave"]
        with pytest.raises(DecodeError): decode_read_response_metadata(raw, 42)
        with pytest.raises(DecodeError): decode_read_response_metadata(raw.replace('"chat_leave":', '"chat_leave":null,"chat_leave":'), 41)
    for kind,ordinary in [("basicGroup","group"),("supergroup","group"),("broadcast","channel")]:
        result = {"conversation":{**CONVERSATION,"kind":ordinary,"ext":{"telegram":{"chat_leave":{**META,"kind":kind}}}}}
        assert to_wire(normalize_result(result, profile=False, read_id=41))["conversation"]["ext"]["telegram"]["chat_leave"]["kind"] == kind
    for field,value in [("title", "Other"), ("kind", "channel"), ("id", "7")]:
        result = {"conversation": {**CONVERSATION, field:value, "ext": {"telegram": {"chat_leave": META}}}}
        with pytest.raises(DecodeError): normalize_result(result, profile=False, read_id=41)
    assert decode_read_response_metadata(json.dumps({"jsonrpc":"2.0","id":41,"result":{"conversation":CONVERSATION}}), 41) is None


def test_exact_declaration_and_unchanged_method_inventory():
    assert API_VERSION == "1.15.0" and len(METHODS) == 132
    caps = {"chat.get": True, "chat.leave": CAP}
    methods = ["chats.get", "chats.leave"]
    assert declarations_supported("1.13.0", "1.13.0", caps, methods)
    for bad in ["1.12.0", "2.13.0", "bad"]: assert not declarations_supported(bad, "1.13.0", caps, methods)
    for bad in [True, False, None, {**CAP,"review_profile":True}, {**CAP,"kinds":list(reversed(CAP["kinds"]))}]:
        assert not declarations_supported("1.13.0", "1.13.0", {**caps,"chat.leave":bad}, methods)
    assert not declarations_supported("1.13.0", "1.13.0", {"chat.get":1,"chat.leave":CAP}, methods)
    assert not declarations_supported("1.13.0", "1.13.0", caps, ["chats.get"])


def test_actual_connection_and_plugin_result_seams_reject_foreign_ack_and_lossy_metadata():
    async def run():
        replies, calls = [], []
        result = ACK
        plugin = LeavePlugin()
        async def write(frame): replies.append(json.loads(frame))
        async def callback(account, params): return result
        async def handler(ctx):
            calls.append(ctx.method)
            return await plugin._call(callback, None, None, T.ChatsLeaveResult if ctx.method == "chats.leave" else T.ChatsGetResult)
        conn = Connection(asyncio.StreamReader(), write, handler)
        try:
            raw = json.dumps({"jsonrpc":"2.0","id":42,"method":"chats.leave","params":PARAMS})
            await conn._dispatch((raw[:-1]+',"params":{}}').encode())
            assert not calls and "error" in replies[-1]
            for value,valid in [(ACK,True), ({},False), ({"chat_leave":None},False), (T.ChatsLeaveResult(),False), ({"chat_leave":{**ACK["chat_leave"],"read_id":42}},False), ({**ACK,"extra":None},False)]:
                result = value
                await conn._dispatch(raw.encode()); await conn.finish_inflight(1)
                assert ("result" in replies[-1]) is valid
            for metadata,valid in [(META,True),(OFF,True),({**META,"read_id":42},False),({k:v for k,v in OFF.items() if k != "kind"},False)]:
                result = {"conversation":{**CONVERSATION,"ext":{"telegram":{"chat_leave":metadata,"clear_history":CLEAR_OFF}}}}
                await conn._dispatch(json.dumps({"jsonrpc":"2.0","id":41,"method":"chats.get","params":{"account_id":"synthetic","chat_id":"-7"}}).encode())
                await conn.finish_inflight(1)
                assert ("result" in replies[-1]) is valid
                if valid:
                    assert replies[-1]["result"]["conversation"]["ext"]["telegram"]["chat_leave"] == metadata
                    assert replies[-1]["result"]["conversation"]["ext"]["telegram"]["clear_history"] == CLEAR_OFF
            # Exercise the actual Plugin._call -> Connection path. The typed
            # default, absent and raw nullable optional ACK are all broad Empty
            # without a review, for every frozen delete form. Non-null remains
            # strict, while the reviewed null/default cases above still fail.
            for delete in [{}, {"delete":None}, {"delete":False}, {"delete":True}]:
                for value,expected in [(T.ChatsLeaveResult(),{}), ({},{}), ({"chat_leave":None},{}), (ACK,ACK), ({"chat_leave":{}},None)]:
                    result = value
                    await conn._dispatch(json.dumps({"jsonrpc":"2.0","id":43,"method":"chats.leave","params":{"account_id":"a","chat_id":"-7",**delete}}).encode())
                    await conn.finish_inflight(1)
                    if expected is None:
                        assert "error" in replies[-1] and "result" not in replies[-1]
                    else:
                        assert replies[-1]["result"] == expected
        finally:
            await conn.finish_inflight(1)
            conn.closed = True
            assert not conn._inflight
    asyncio.run(run())


def test_older_verified_method_types_and_schema_snapshots_are_unchanged():
    root = Path(__file__).resolve().parents[3]
    frozen = json.loads((Path(__file__).parent / "fixtures/chat_leave_frozen.json").read_text())
    def digest(value): return hashlib.sha256(json.dumps(value,sort_keys=True,separators=(",",":")).encode()).hexdigest()
    schemas = {}
    for path in sorted((root / "schemas/methods").glob("*.json")):
        defs = pinned_defs(json.loads(path.read_text())["$defs"])
        if path.name == "chats.json":
            defs["chats.leave.params"]["properties"].pop("review")
            defs["chats.leave.result"] = {"$ref":"../common.json#/$defs/Empty"}
        schemas[path.name] = defs
    assert digest(schemas) == frozen["method_defs"]
    classes = {}
    for node in ast.parse((root / "sdk/python/src/contact_hub_sdk/types.py").read_text()).body:
        if not isinstance(node,ast.ClassDef): continue
        node = pinned_class(node)
        if node is None or node.name.startswith("ChatLeave") or node.name == "ChatsLeaveResult": continue
        if node.name == "ChatsLeaveParams":
            node.body = [n for n in node.body if not (isinstance(n,ast.AnnAssign) and isinstance(n.target,ast.Name) and n.target.id == "review")]
        classes[node.name] = ast.dump(node,include_attributes=False)
    assert digest(classes) == frozen["sdk_classes"]
    for name in ["methods","capabilities_gen"]:
        text = pinned_rust((root / f"crates/ch-protocol/src/{name}.rs").read_text(), name).replace("API v1.13.0","API v1.12.0")
        if name == "methods":
            text = text.replace('    #[serde(default, skip_serializing_if = "Option::is_none")]\n    pub review: Option<crate::chat_leave::ChatLeaveReview>,\n','')
            text = text.replace('#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]\npub struct ChatsLeaveResult {\n    #[serde(default, skip_serializing_if = "Option::is_none")]\n    pub chat_leave: Option<crate::chat_leave::ChatLeaveAck>,\n}','pub type ChatsLeaveResult = Empty;')
        else: text = text.replace('    ("chat.leave", "ChatLeaveCapabilityParams"),\n','')
        assert hashlib.sha256(text.encode()).hexdigest() == frozen["rust_"+name]
