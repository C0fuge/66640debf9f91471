"""Synthetic actual SDK paths; no account, native authority or server effects."""
import asyncio
import dataclasses
import json
from datetime import UTC, datetime
from pathlib import Path
from types import SimpleNamespace

import pytest
from contact_hub_sdk import API_VERSION, Connection, DecodeError, METHODS, Plugin, from_wire, method, to_wire, types as T
from contact_hub_sdk.pinned_order import (
    MAX_BYTES, MAX_FRAME_BYTES, decode_json, decode_profile_request, decode_read_request,
    decode_matching_profile_response, decode_read_response, declarations_supported, request_admission,
)
from conftest import validate

REVIEW = {"proof_id":"a" * 64,"read_id":41}
PARAMS = {"account_id":"synthetic","chat_ids":["8","-7"],"folder_id":None,"review":REVIEW}
ACK = {"pinned_order":{"version":1,**REVIEW}}
OFF = {"version":1,"can_reorder":False,"items":[],"proof_id":None,"read_id":None}
ON = {"version":1,"can_reorder":True,"items":[{"chat_id":"-7","label":"Group <literal> & 😀","kind":"basicGroup"},{"chat_id":"8","label":"Human","kind":"user"}],**REVIEW}
CAP = {"review_profile":1,"folder":"inbox","force":False}

class OrderPlugin(Plugin):
    capabilities = {"chat.reorder_pinned":CAP,"chat.reorder_pinned.preview":True}
    output = ACK
    calls = None

    @method("messages.fetch_recent")
    async def fetch(self, account, params): return T.PagedMessagesResult(messages=[])

    @method("messages.send")
    async def send(self, account, params):
        return T.MessageResult(message=T.Message(id="synthetic",chat_id=params.chat_id,direction="out",sent_at=datetime(2026,12,6,tzinfo=UTC)))

    @method("chats.reorder_pinned")
    async def reorder(self, account, params):
        self.calls.append(("final",params))
        assert isinstance(params,T.ChatsReorderPinnedParams)
        return self.output

    @method("chats.preview_pinned_order")
    async def preview(self, account, params):
        self.calls.append(("preview",params))
        assert isinstance(params,T.ChatsPreviewPinnedOrderParams) and params.folder_id is None
        return self.output


def test_shared_original_raw_contracts():
    for case in json.loads((Path(__file__).parent / "fixtures/pinned_order_raw.json").read_text()):
        if case["valid"]:
            encoded = to_wire(decode_json(getattr(T,case["type"]),case["raw"]))
            assert encoded == json.loads(case["raw"]), case["name"]
            validate(encoded,f'pinned_order.json#/$defs/{case["type"]}')
        else:
            with pytest.raises((DecodeError,ValueError),match="."):
                decode_json(getattr(T,case["type"]),case["raw"])


def test_registry_capability_required_null_wrappers_and_original_response_ids():
    assert API_VERSION == "1.18.0" and len(METHODS) == 134
    info = METHODS["chats.preview_pinned_order"]
    assert info.params is T.PinnedOrderReadParams and info.result is T.PinnedOrderPreviewResult
    assert info.capability == "chat.reorder_pinned.preview" and info.timeout_seconds == 60
    methods = ["chats.preview_pinned_order","chats.reorder_pinned"]
    caps = OrderPlugin.capabilities
    assert declarations_supported("1.14.0","1.14.0",caps,methods)
    for old in ["1.13.0","2.14.0","bad",True]: assert not declarations_supported(old,"1.14.0",caps,methods)
    for bad in [True,{}, {**CAP,"force":0},{**CAP,"review_profile":True}]:
        assert not declarations_supported("1.14.0","1.14.0",{**caps,"chat.reorder_pinned":bad},methods)
    for bad in [1,{},False]:
        assert not Plugin._enabled({"chat.reorder_pinned.preview":bad},"chat.reorder_pinned.preview")
    assert not declarations_supported("1.14.0","1.14.0",caps,methods[:1])
    @dataclasses.dataclass
    class Wrapper:
        reads: list[T.PinnedOrderPreviewResult]
        final: T.PinnedOrderProfileParams
    expected = {"reads":[OFF],"final":PARAMS}
    assert to_wire(to_wire(Wrapper(reads=[OFF],final=PARAMS))) == expected
    @dataclasses.dataclass
    class MethodWrapper:
        params: T.ChatsPreviewPinnedOrderParams
        result: T.ChatsPreviewPinnedOrderResult
    read_params = {"account_id":"synthetic","folder_id":None}
    assert to_wire(to_wire(MethodWrapper(params=read_params,result=OFF))) == {"params":read_params,"result":OFF}
    raw = json.dumps({"jsonrpc":"2.0","id":42,"result":ACK})
    assert decode_matching_profile_response(raw,42,REVIEW)["result"] == ACK
    for rid in [41,True]:
        with pytest.raises(DecodeError): decode_matching_profile_response(raw,rid,REVIEW)
    for result in [ON,OFF]:
        read = json.dumps({"jsonrpc":"2.0","id":41,"result":result})
        assert to_wire(decode_read_response(read,41)) == result
        with pytest.raises(DecodeError): decode_read_response(read,42)


def test_actual_registered_plugin_and_connection_admit_original_bytes_and_check_before_empty():
    async def run():
        replies = []
        plugin = OrderPlugin()
        plugin.calls = []
        plugin._initialized = True
        plugin.accounts["synthetic"] = SimpleNamespace(running=True)
        async def write(frame): replies.append(json.loads(frame))
        conn = Connection(asyncio.StreamReader(),write,plugin._on_request)
        async def dispatch(method,params,rid=42):
            await conn._dispatch(json.dumps({"jsonrpc":"2.0","id":rid,"method":method,"params":params}).encode())
            await conn.finish_inflight(1)
            return replies[-1]
        try:
            raw = json.dumps({"jsonrpc":"2.0","id":42,"method":"chats.reorder_pinned","params":PARAMS})
            for bad in [raw.replace('"params":','"params":{},"params":'), raw.replace('"review":','"review":null,"review":'),raw.replace('"read_id": 41','"read_id":4.1e1')]:
                assert bad != raw and request_admission(bad)[1] is False
                await conn._dispatch(bad.encode())
                assert not plugin.calls and "error" in replies[-1]
            for output,valid in [(ACK,True),({},False),({"pinned_order":None},False),(None,False),(T.ChatsReorderPinnedResult(),False),({"pinned_order":{**ACK["pinned_order"],"read_id":42}},False),({**ACK,"extra":None},False)]:
                plugin.output = output
                reply = await dispatch("chats.reorder_pinned",PARAMS)
                assert ("result" in reply) is valid
            for folder in [{},{"folder_id":None},{"folder_id":"custom"}]:
                for output,expected in [(T.ChatsReorderPinnedResult(),{}),({},{}),({"pinned_order":None},{}),(None,{}),(ACK,ACK),({"pinned_order":{}},None)]:
                    plugin.output = output
                    reply = await dispatch("chats.reorder_pinned",{"account_id":"synthetic","chat_ids":[],"future":True,**folder})
                    if expected is None: assert "error" in reply
                    else: assert reply["result"] == expected
            for output,valid in [(ON,True),(OFF,True),({**ON,"read_id":42},False),({k:v for k,v in OFF.items() if k != "proof_id"},False),({**ON,"items":ON["items"][:1]},False)]:
                plugin.output = output
                reply = await dispatch("chats.preview_pinned_order",{"account_id":"synthetic","folder_id":None},41)
                assert ("result" in reply) is valid
                if valid: assert reply["result"] == output
            calls = len(plugin.calls)
            for params in [{"account_id":"synthetic"},{"account_id":"synthetic","folder_id":0},{"account_id":"synthetic","folder_id":None,"extra":None}]:
                assert "error" in await dispatch("chats.preview_pinned_order",params,41)
            assert len(plugin.calls) == calls
            class Duplicate(dict):
                def items(self): return [("pinned_order",None),("pinned_order",ACK["pinned_order"])]
            plugin.output = Duplicate()
            assert "error" in await dispatch("chats.reorder_pinned",PARAMS)
            assert "error" in await dispatch("chats.reorder_pinned",{"account_id":"synthetic","chat_ids":[]})
        finally:
            await conn.finish_inflight(1)
            conn.closed = True
            assert not conn._inflight
    asyncio.run(run())


def test_original_body_and_frame_budgets_are_counted_before_projection():
    raw = json.dumps({"jsonrpc":"2.0","id":41,"method":"chats.preview_pinned_order","params":{"account_id":"synthetic","folder_id":None}})
    assert decode_read_request(raw)
    with pytest.raises(DecodeError): decode_read_request(" "*(MAX_FRAME_BYTES+1)+raw)
    with pytest.raises(DecodeError): decode_read_request(raw.replace('"params":','"params":'+' '*MAX_BYTES))
    oversized = {**ON,"items":[{**ON["items"][0],"chat_id":str(i+1),"label":"x"*32768} for i in range(5)]}
    with pytest.raises(DecodeError): from_wire(T.PinnedOrderPreviewResult,oversized)


def test_exact_previous_schemas_registry_and_generated_sources_are_additive_only():
    import ast
    import hashlib
    from pinned_order_frozen import method_defs, class_node, rust_view
    root = Path(__file__).resolve().parents[3]
    frozen = json.loads((Path(__file__).parent / "fixtures/pinned_order_frozen.json").read_text())
    digest = lambda value: hashlib.sha256(json.dumps(value,sort_keys=True,separators=(",",":")).encode()).hexdigest()
    from max_desktop_frozen import registry_view
    registry = json.loads((root / "schemas/methods/registry.json").read_text())["methods"]
    assert digest([r for r in registry_view(registry) if r["name"] not in {"chats.preview_pinned_order", "folders.preview_rules", "account.preview_sign_out"}]) == frozen["registry"]
    schemas = {p.name:method_defs(json.loads(p.read_text())["$defs"]) for p in (root / "schemas/methods").glob("*.json")}
    assert digest(schemas) == frozen["method_defs"]
    classes = {}
    for node in ast.parse((root / "sdk/python/src/contact_hub_sdk/types.py").read_text()).body:
        if isinstance(node,ast.ClassDef):
            node = class_node(node)
            if node is not None: classes[node.name] = ast.dump(node,include_attributes=False)
    assert digest(classes) == frozen["sdk_classes"]
    for name in ["methods","capabilities_gen"]:
        source = rust_view((root / f"crates/ch-protocol/src/{name}.rs").read_text(), name)
        assert hashlib.sha256(source.encode()).hexdigest() == frozen["rust_"+name]
