"""Synthetic registered SDK source regressions; no native authority/server effects."""
import asyncio
import ast
import dataclasses
import hashlib
import json
from datetime import UTC, datetime
from pathlib import Path
from types import SimpleNamespace

import pytest
from contact_hub_sdk import API_VERSION, Connection, DecodeError, METHODS, Plugin, from_wire, method, to_wire, types as T
from contact_hub_sdk.folder_rules import (
    MAX_BYTES, MAX_FRAME_BYTES, FIELDS, KINDS, decode_json, decode_profile_request,
    decode_read_request, decode_read_response, decode_matching_profile_response,
    declarations_supported, request_admission, supported_expression,
)
from conftest import validate

REVIEW = {"proof_id":"a"*64,"read_id":41}
PARAMS = {"account_id":"synthetic","folder_id":"2","rules":{"exclude_read":False},"review":REVIEW}
ACK = {"folder_rules":{"version":1,**REVIEW}}
COUNTS = {"included":0,"pinned":1,"excluded":4096}
RULES = {"include_kinds":["contacts","channels"],"exclude_muted":False,"exclude_read":True,"exclude_archived":False}
FOLDER = {"folder_id":"2","title":"Synthetic <folder> & 😀","rules":RULES,"reference_counts":COUNTS}
ON = {"version":1,"can_edit":True,"folder":FOLDER,**REVIEW}
OFF = {"version":1,"can_edit":False,"folder":None,"proof_id":None,"read_id":None}
CAP = {"review_profile":1,"fields":FIELDS}

class RulesPlugin(Plugin):
    capabilities = {"folders":True,"folders.matching":True,"folders.rules":CAP,"folders.rules.preview":True}
    output = ACK

    @method("messages.fetch_recent")
    async def fetch(self, account, params): return T.PagedMessagesResult(messages=[])

    @method("messages.send")
    async def send(self, account, params):
        return T.MessageResult(message=T.Message(id="synthetic",chat_id=params.chat_id,direction="out",sent_at=datetime(2026,12,6,tzinfo=UTC)))

    @method("folders.list")
    async def folders(self, account, params): return T.FoldersListResult(folders=[])

    @method("folders.preview_rules")
    async def preview(self, account, params):
        self.calls.append(("preview",params))
        assert isinstance(params,T.FoldersPreviewRulesParams)
        return self.output

    @method("folders.set_rules")
    async def final(self, account, params):
        self.calls.append(("final",params))
        assert isinstance(params,T.FoldersSetRulesParams)
        if getattr(self,"mutate",False):
            from contact_hub_sdk import current_request
            current_request().raw_params["review"]["read_id"] = 42
        return self.output


def test_shared_original_raw_contracts_and_required_null_wrappers():
    for case in json.loads((Path(__file__).parent / "fixtures/folder_rules_raw.json").read_text()):
        if case["valid"]:
            encoded = to_wire(decode_json(getattr(T,case["type"]),case["raw"]))
            assert encoded == json.loads(case["raw"]), case["name"]
            validate(encoded,f'folder_rules.json#/$defs/{case["type"]}')
        else:
            with pytest.raises((DecodeError,ValueError),match="."):
                decode_json(getattr(T,case["type"]),case["raw"])
    @dataclasses.dataclass
    class Wrapper:
        reads: list[T.FoldersPreviewRulesResult]
        final: T.FolderRulesProfileParams
    expected = {"reads":[ON,OFF],"final":PARAMS}
    value = Wrapper(reads=[ON,OFF],final=PARAMS)
    for _ in range(3):
        value = to_wire(value)
        assert json.loads(json.dumps(value)) == expected
    assert to_wire(T.RuleChanges(exclude_read=False)) == {"exclude_read":False}
    # Broad frozen DTO still has its original default/null/optional-peer-array policy.
    broad = from_wire(T.FoldersSetRulesParams,{"account_id":"synthetic","folder_id":"local:old","rules":{"include_kinds":None,"exclude_muted":None,"exclude_chat_ids":None,"pinned_chat_ids":None,"future":True},"future":True})
    assert broad.rules.exclude_muted is False and broad.rules.include_kinds is None and broad.review is None
    assert to_wire(T.FoldersSetRulesResult()) == {}


def test_original_signed64_correlation_and_original_expression_facts():
    raw = json.dumps({"jsonrpc":"2.0","id":42,"result":ACK})
    assert decode_matching_profile_response(raw,42,REVIEW)["result"] == ACK
    for rid in [41,True,42.0,9223372036854775808]:
        with pytest.raises(DecodeError): decode_matching_profile_response(raw,rid,REVIEW)
    for result in [ON,OFF]:
        raw = json.dumps({"jsonrpc":"2.0","id":41,"result":result})
        assert to_wire(decode_read_response(raw,41)) == result
        with pytest.raises(DecodeError): decode_read_response(raw,42)
    empty = {**RULES,"include_kinds":[]}
    assert supported_expression(empty,{"included":1,"pinned":0,"excluded":0})
    assert supported_expression(empty,{"included":0,"pinned":1,"excluded":0})
    assert not supported_expression(empty,{"included":0,"pinned":0,"excluded":1})
    default = {**RULES,"include_kinds":KINDS,"exclude_read":False,"exclude_archived":True}
    assert not supported_expression(default,dict.fromkeys(COUNTS,0))
    assert supported_expression(default,{"included":0,"pinned":0,"excluded":1})


def test_exact_declarations_and_registry_candidate_only():
    assert API_VERSION == "1.18.0" and len(METHODS) == 134
    assert sum(m.direction == "core_to_plugin" for m in METHODS.values()) == 131
    info = METHODS["folders.preview_rules"]
    assert info.params is T.FolderRulesReadParams and info.result is T.FolderRulesPreviewResult
    assert info.capability == "folders.rules.preview" and info.timeout_seconds == 60
    methods = ["folders.preview_rules","folders.set_rules"]
    caps = RulesPlugin.capabilities
    assert declarations_supported("1.15.0","1.15.0",caps,methods)
    typed_cap = T.FolderRulesCapabilityParams(review_profile=1,fields=FIELDS)
    assert declarations_supported("1.15.0","1.15.0",{**caps,"folders.rules":typed_cap},methods)
    assert Plugin._enabled({"folders.rules":typed_cap},"folders.rules")
    for old in ["1.14.0","2.15.0","01.15.0","1.015.0","bad",True]:
        assert not declarations_supported(old,"1.15.0",caps,methods)
        assert not declarations_supported("1.15.0",old,caps,methods)
    for bad in [True,{}, {**CAP,"review_profile":True},{**CAP,"fields":list(reversed(FIELDS))}]:
        assert not declarations_supported("1.15.0","1.15.0",{**caps,"folders.rules":bad},methods)
    for key in ["folders","folders.matching","folders.rules.preview"]:
        assert not declarations_supported("1.15.0","1.15.0",{k:v for k,v in caps.items() if k != key},methods)
    for bad in [1,{},False]: assert not Plugin._enabled({"folders.rules.preview":bad},"folders.rules.preview")
    assert not declarations_supported("1.15.0","1.15.0",caps,methods[:1])


def test_actual_registered_plugin_and_connection_boundaries_before_empty_projection():
    async def run():
        replies = []
        plugin = RulesPlugin()
        plugin.calls = []
        async def write(frame): replies.append(json.loads(frame))
        conn = Connection(asyncio.StreamReader(),write,plugin._on_request)
        plugin._conn = conn
        async def dispatch(method,params,rid=42):
            await conn._dispatch(json.dumps({"jsonrpc":"2.0","id":rid,"method":method,"params":params}).encode())
            await conn.finish_inflight(1)
            return replies[-1]
        try:
            init = await dispatch("initialize",{"api_version":"1.15.0","core_version":"synthetic","plugin_dir":"/synthetic/missing","locale":"en-US","log_level":"error"})
            assert "result" in init
            plugin.accounts["synthetic"] = SimpleNamespace(running=True)
            raw = json.dumps({"jsonrpc":"2.0","id":42,"method":"folders.set_rules","params":PARAMS})
            for bad in [raw.replace('"params":','"params":{},"params":'),raw.replace('"method":','"method":"ping","method":'),raw.replace('"review":','"review":null,"review":'),raw.replace('"read_id": 41','"read_id":4.1e1'),raw.replace('"folder_id": "2"','"folder_id":2'),raw.replace('"read_id": 41','"read_id":41,"read_\\u0069d":41')]:
                assert bad != raw and request_admission(bad)[1] is False
                await conn._dispatch(bad.encode())
                assert not plugin.calls and "error" in replies[-1]
            for output,valid in [(ACK,True),({},False),({"folder_rules":None},False),(None,False),(T.FoldersSetRulesResult(),False),({"folder_rules":{**ACK["folder_rules"],"read_id":42}},False),({**ACK,"extra":None},False)]:
                plugin.output = output
                assert ("result" in await dispatch("folders.set_rules",PARAMS)) is valid
            plugin.mutate = True
            plugin.output = {"folder_rules":{**ACK["folder_rules"],"read_id":42}}
            assert "error" in await dispatch("folders.set_rules",PARAMS)
            plugin.mutate = False
            for output,expected in [(T.FoldersSetRulesResult(),{}),({},{}),({"folder_rules":None},{}),(None,{}),(ACK,ACK),({"folder_rules":{}},None)]:
                plugin.output = output
                reply = await dispatch("folders.set_rules",{"account_id":"synthetic","folder_id":"local:old","rules":{"exclude_chat_ids":None,"pinned_chat_ids":[]},"future":True})
                if expected is None: assert "error" in reply
                else: assert reply["result"] == expected
            for output,valid in [(ON,True),(OFF,True),(from_wire(T.FolderRulesPreviewResult,OFF),True),({**ON,"read_id":42},False),({k:v for k,v in OFF.items() if k != "folder"},False),({**ON,"folder":{k:v for k,v in FOLDER.items() if k != "reference_counts"}},False),({**ON,"folder":{**FOLDER,"folder_id":"3"}},False),({**OFF,"folder":FOLDER},False)]:
                plugin.output = output
                reply = await dispatch("folders.preview_rules",{"account_id":"synthetic","folder_id":"2"},41)
                assert ("result" in reply) is valid
                if valid:
                    expected = to_wire(output) if dataclasses.is_dataclass(output) else output
                    assert reply["result"] == expected
            calls = len(plugin.calls)
            for params in [{"account_id":"synthetic"},{"account_id":"synthetic","folder_id":None},{"account_id":"synthetic","folder_id":"2","extra":None}]:
                assert "error" in await dispatch("folders.preview_rules",params,41)
            assert len(plugin.calls) == calls
            class Duplicate(dict):
                def items(self): return [("folder_rules",None),("folder_rules",ACK["folder_rules"])]
            plugin.output = Duplicate()
            assert "error" in await dispatch("folders.set_rules",PARAMS)
            assert "error" in await dispatch("folders.set_rules",{"account_id":"synthetic","folder_id":"2","rules":{}})
            # Original malformed core declaration cannot become supported through tuple normalization.
            for api in ["01.15.0","1.14.0","bad"]:
                plugin._folder_rules_core_api = api
                before = len(plugin.calls)
                assert "error" in await dispatch("folders.set_rules",PARAMS)
                assert "error" in await dispatch("folders.preview_rules",{"account_id":"synthetic","folder_id":"2"},41)
                assert len(plugin.calls) == before
            plugin._folder_rules_core_api = "1.15.0"
            for caps in [{**RulesPlugin.capabilities,"folders.rules":True},{**RulesPlugin.capabilities,"folders.rules.preview":{}},{k:v for k,v in RulesPlugin.capabilities.items() if k != "folders.matching"}]:
                plugin.capabilities = caps
                before = len(plugin.calls)
                assert "error" in await dispatch("folders.set_rules",PARAMS)
                assert len(plugin.calls) == before
        finally:
            await conn.finish_inflight(1)
            conn.closed = True
            assert not conn._inflight
    asyncio.run(run())


def test_original_body_and_frame_budgets():
    raw = json.dumps({"jsonrpc":"2.0","id":41,"method":"folders.preview_rules","params":{"account_id":"synthetic","folder_id":"2"}})
    assert decode_read_request(raw)
    with pytest.raises(DecodeError): decode_read_request(" "*(MAX_FRAME_BYTES+1)+raw)
    with pytest.raises(DecodeError): decode_read_request(raw.replace('"params":','"params":'+' '*MAX_BYTES))
    with pytest.raises(DecodeError): decode_profile_request(json.dumps({"jsonrpc":"2.0","id":42,"method":"folders.set_rules","params":{**PARAMS,"reference_counts":COUNTS}}))


def test_frozen_sources_are_additive_without_changing_original_baseline():
    from folder_rules_frozen import method_defs, class_node, rust_view
    root = Path(__file__).resolve().parents[3]
    frozen = json.loads((Path(__file__).parent / "fixtures/folder_rules_frozen.json").read_text())
    digest = lambda value: hashlib.sha256(json.dumps(value,sort_keys=True,separators=(",",":")).encode()).hexdigest()
    from max_desktop_frozen import registry_view
    registry = json.loads((root / "schemas/methods/registry.json").read_text())["methods"]
    assert digest([r for r in registry_view(registry) if r["name"] not in {"folders.preview_rules", "account.preview_sign_out"}]) == frozen["registry"]
    assert digest({p.name:method_defs(json.loads(p.read_text())["$defs"]) for p in (root / "schemas/methods").glob("*.json")}) == frozen["method_defs"]
    classes = {}
    for node in ast.parse((root / "sdk/python/src/contact_hub_sdk/types.py").read_text()).body:
        if isinstance(node,ast.ClassDef):
            node = class_node(node)
            if node is not None: classes[node.name] = ast.dump(node,include_attributes=False)
    assert digest(classes) == frozen["sdk_classes"]
    for name in ["methods","capabilities_gen","dto","common"]:
        source = rust_view((root / f"crates/ch-protocol/src/{name}.rs").read_text(), name)
        assert hashlib.sha256(source.encode()).hexdigest() == frozen["rust_"+name]
