"""Synthetic original SDK wire paths; no sign-out, files, secrets or native effects."""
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
from contact_hub_sdk.sign_out import (
    MAX_BYTES, MAX_FRAME_BYTES, CAPABILITY, CLEANUP_KEYS, decode_json,
    decode_read_request, decode_profile_request, decode_cleanup_request,
    decode_read_response, decode_matching_profile_response,
    request_admission, declarations_supported,
)
from contact_hub_sdk.errors import NotSupported
from conftest import validate

REVIEW={"proof_id":"a"*64,"read_id":41}
PARAMS={"account_id":"synthetic","review":REVIEW}
ACK={"sign_out":{"version":1,**REVIEW}}
OFF={"version":1,"can_sign_out":False,"self":None,"proof_id":None,"read_id":None}
ON={"version":1,"can_sign_out":True,"self":{"user_id":"7","display_name":"Synthetic <human> & 😀"},**REVIEW}
CLEANUP={"account_id":"synthetic","key":"api_hash","sign_out":{**REVIEW,"final_id":42}}


class SignOutPlugin(Plugin):
    capabilities={"sign_out":CAPABILITY,"sign_out.preview":True}
    output=ACK

    @method("messages.fetch_recent")
    async def fetch(self, account, params):return T.PagedMessagesResult(messages=[])

    @method("messages.send")
    async def send(self, account, params):
        return T.MessageResult(message=T.Message(id="synthetic",chat_id=params.chat_id,direction="out",sent_at=datetime(2026,12,6,tzinfo=UTC)))

    @method("account.preview_sign_out")
    async def preview(self, account, params):
        self.calls.append(("preview",params))
        assert isinstance(params,T.AccountPreviewSignOutParams)
        return self.output

    @method("account.sign_out")
    async def final(self, account, params):
        self.calls.append(("final",params))
        assert isinstance(params,T.AccountSignOutParams)
        if getattr(self,"mutate",False):
            from contact_hub_sdk import current_request
            current_request().raw_params["review"]["read_id"]=43
            current_request().id=43
        return self.output


def test_shared_original_raw_contracts_and_required_null_wrappers():
    cases=json.loads((Path(__file__).parent/"fixtures/sign_out_raw.json").read_text())
    for case in cases:
        if case["valid"]:
            encoded=to_wire(decode_json(getattr(T,case["type"]),case["raw"]))
            assert encoded==json.loads(case["raw"]),case["name"]
            validate(encoded,f'sign_out.json#/$defs/{case["type"]}')
        else:
            with pytest.raises((DecodeError,ValueError),match="."):
                decode_json(getattr(T,case["type"]),case["raw"])
    @dataclasses.dataclass
    class Wrapper:
        reads:list[T.AccountPreviewSignOutResult]
        final:T.SignOutProfileParams
        cleanup:T.SignOutSecretsDeleteParams
    value=Wrapper(reads=[ON,OFF],final=PARAMS,cleanup=CLEANUP)
    expected={"reads":[ON,OFF],"final":PARAMS,"cleanup":CLEANUP}
    for _ in range(3):
        value=to_wire(value)
        assert json.loads(json.dumps(value))==expected
    broad=from_wire(T.AccountSignOutParams,{"account_id":"synthetic","review":None,"future":True})
    assert broad.review is None and to_wire(broad)=={"account_id":"synthetic"}
    assert to_wire(T.AccountSignOutResult())=={}
    callback=from_wire(T.SecretsDeleteParams,{"account_id":"synthetic","key":"old-arbitrary","future":True})
    assert to_wire(callback)=={"account_id":"synthetic","key":"old-arbitrary"}


def test_original_request_ids_and_scalar_correlation():
    raw=json.dumps({"jsonrpc":"2.0","id":42,"result":ACK})
    assert decode_matching_profile_response(raw,42,REVIEW)["result"]==ACK
    for bad in [41,True,42.0,"42",9223372036854775808]:
        with pytest.raises(DecodeError):decode_matching_profile_response(raw,bad,REVIEW)
    for value in [ON,OFF]:
        raw=json.dumps({"jsonrpc":"2.0","id":41,"result":value})
        assert to_wire(decode_read_response(raw,41))==value
        with pytest.raises(DecodeError):decode_read_response(raw,42)
    for rid in ["p-1",0,-1,42]:
        frame=json.dumps({"jsonrpc":"2.0","id":rid,"method":"secrets.delete","params":CLEANUP})
        assert decode_cleanup_request(frame)["id"]==rid
    for rid in [None,True,42.0,""]:
        with pytest.raises(DecodeError):decode_cleanup_request(json.dumps({"jsonrpc":"2.0","id":rid,"method":"secrets.delete","params":CLEANUP}))


def test_exact_declarations_registry_and_typed_profile():
    assert API_VERSION=="1.18.0" and len(METHODS)==134
    assert sum(m.direction=="core_to_plugin" for m in METHODS.values())==131
    info=METHODS["account.preview_sign_out"]
    assert info.params is T.SignOutReadParams and info.result is T.SignOutPreviewResult
    assert info.capability=="sign_out.preview" and info.timeout_seconds==60
    methods=["account.preview_sign_out","account.sign_out"]
    assert declarations_supported("1.16.0","1.16.0",SignOutPlugin.capabilities,methods)
    typed=T.SignOutCapabilityParams(**CAPABILITY)
    assert declarations_supported("1.16.0","1.16.0",{"sign_out":typed,"sign_out.preview":True},methods)
    assert Plugin._enabled({"sign_out":typed},"sign_out")
    for version in ["1.15.0","2.16.0","01.16.0","1.016.0","bad",True]:
        assert not declarations_supported(version,"1.16.0",SignOutPlugin.capabilities,methods)
        assert not declarations_supported("1.16.0",version,SignOutPlugin.capabilities,methods)
    for cap in [True,{}, {**CAPABILITY,"review_profile":True},{**CAPABILITY,"local_suspend":"disable_preserve"},{**CAPABILITY,"future_auth_token":"save"}]:
        assert not declarations_supported("1.16.0","1.16.0",{"sign_out":cap,"sign_out.preview":True},methods)
    for bad in [{},False,1]:assert not Plugin._enabled({"sign_out.preview":bad},"sign_out.preview")
    assert not declarations_supported("1.16.0","1.16.0",SignOutPlugin.capabilities,methods[:1])


def test_actual_registered_plugin_connection_original_frame_and_result_seams():
    async def run():
        replies=[];plugin=SignOutPlugin();plugin.calls=[]
        async def write(frame):replies.append(json.loads(frame))
        conn=Connection(asyncio.StreamReader(),write,plugin._on_request);plugin._conn=conn
        async def dispatch(method,params,rid=42):
            await conn._dispatch(json.dumps({"jsonrpc":"2.0","id":rid,"method":method,"params":params}).encode())
            await conn.finish_inflight(1);return replies[-1]
        try:
            init=await dispatch("initialize",{"api_version":"1.16.0","core_version":"synthetic","plugin_dir":"/synthetic/missing","locale":"en-US","log_level":"error"})
            assert "result" in init
            plugin.accounts["synthetic"]=SimpleNamespace(running=True)
            raw=json.dumps({"jsonrpc":"2.0","id":42,"method":"account.sign_out","params":PARAMS})
            bad_frames=[raw.replace('"params":','"params":{},"params":'),raw.replace('"method":','"method":"ping","method":'),raw.replace('"review":','"review":null,"review":'),raw.replace('"read_id": 41','"read_id":4.1e1'),raw.replace('"read_id": 41','"read_id":41,"read_\\u0069d":41')]
            for bad in bad_frames:
                assert bad!=raw and request_admission(bad)[1] is False
                await conn._dispatch(bad.encode())
                assert not plugin.calls and "error" in replies[-1]
            for output,valid in [(ACK,True),({},False),({"sign_out":None},False),(None,False),(T.AccountSignOutResult(),False),({"sign_out":{**ACK["sign_out"],"read_id":42}},False),({**ACK,"extra":None},False)]:
                plugin.output=output
                assert ("result" in await dispatch("account.sign_out",PARAMS)) is valid
            plugin.mutate=True;plugin.output={"sign_out":{**ACK["sign_out"],"read_id":43}}
            reply=await dispatch("account.sign_out",PARAMS)
            assert "error" in reply and reply["id"]==42 and not conn._inflight
            plugin.mutate=False
            for output,expected in [(T.AccountSignOutResult(),{}),(T.Empty(),{}),({},{}),({"sign_out":None},{}),(None,{}),(ACK,ACK),({"sign_out":{}},None)]:
                plugin.output=output;reply=await dispatch("account.sign_out",{"account_id":"synthetic","future":True})
                if expected is None:assert "error" in reply
                else:assert reply["result"]==expected
            for output,valid in [(ON,True),(OFF,True),(from_wire(T.SignOutPreviewResult,OFF),True),({**ON,"read_id":42},False),({k:v for k,v in OFF.items() if k!="self"},False),({**OFF,"self":ON["self"]},False)]:
                plugin.output=output;reply=await dispatch("account.preview_sign_out",{"account_id":"synthetic"},41)
                assert ("result" in reply) is valid
                if valid:assert reply["result"]==(to_wire(output) if dataclasses.is_dataclass(output) else output)
            class Duplicate(dict):
                def items(self):return [("sign_out",None),("sign_out",ACK["sign_out"])]
            plugin.output=Duplicate()
            assert "error" in await dispatch("account.sign_out",PARAMS)
            assert "error" in await dispatch("account.sign_out",{"account_id":"synthetic"})
            before=len(plugin.calls)
            for params in [{},{"account_id":None},{"account_id":"synthetic","extra":None}]:
                assert "error" in await dispatch("account.preview_sign_out",params,41)
            assert len(plugin.calls)==before
            for api in ["01.16.0","1.15.0","bad"]:
                plugin._sign_out_core_api=api;before=len(plugin.calls)
                assert "error" in await dispatch("account.sign_out",PARAMS)
                assert "error" in await dispatch("account.preview_sign_out",{"account_id":"synthetic"},41)
                assert len(plugin.calls)==before
            plugin._sign_out_core_api="1.16.0"
            for caps in [{"sign_out":True,"sign_out.preview":True},{"sign_out":CAPABILITY,"sign_out.preview":{}},{"sign_out":{**CAPABILITY,"local_suspend":"disable_preserve"},"sign_out.preview":True}]:
                plugin.capabilities=caps;before=len(plugin.calls)
                assert "error" in await dispatch("account.sign_out",PARAMS)
                assert len(plugin.calls)==before
        finally:
            await conn.finish_inflight(1);conn.closed=True;assert not conn._inflight
    asyncio.run(run())


def test_actual_outgoing_cleanup_callback_preserves_legacy_and_never_grants_authority():
    async def run():
        sent=[];written=asyncio.Event()
        async def write(frame):sent.append(json.loads(frame));written.set()
        async def unused(ctx):raise AssertionError("no incoming handler expected")
        conn=Connection(asyncio.StreamReader(),write,unused)
        plugin=SignOutPlugin();plugin._conn=conn;plugin._sign_out_core_api="1.16.0"
        async def call(params,method="secrets.delete"):
            written.clear()
            task=asyncio.create_task(plugin.request(method,params))
            await asyncio.wait_for(written.wait(),1)
            frame=sent[-1]
            assert frame["method"]==method and frame["params"]==params
            assert frame["id"].startswith("p-")
            await conn._dispatch(json.dumps({"jsonrpc":"2.0","id":frame["id"],"result":{}}).encode())
            return await task
        try:
            for key in CLEANUP_KEYS:assert await call({**CLEANUP,"key":key})=={}
            assert await call({"account_id":"synthetic","key":"old-arbitrary","future":True})=={}
            count=len(sent)
            for bad in [{**CLEANUP,"sign_out":None},{**CLEANUP,"key":"api_id"},{**CLEANUP,"value":"forbidden"},{**CLEANUP,"sign_out":{**CLEANUP["sign_out"],"final_id":True}}]:
                with pytest.raises((DecodeError,ValueError)):await plugin.request("secrets.delete",bad)
            class DuplicateParams(dict):
                def items(self):return [("account_id","synthetic"),("key","api_hash"),("sign_out",None),("sign_out",CLEANUP["sign_out"])]
            with pytest.raises(DecodeError):await plugin.request("secrets.delete",DuplicateParams(CLEANUP))
            assert len(sent)==count and not conn._pending
            plugin._sign_out_core_api="1.15.0"
            with pytest.raises(NotSupported):await plugin.request("secrets.delete",CLEANUP)
            assert len(sent)==count
            # The bare transport checks syntax only, never original Host grants.
            for bad in [None,{}, {**CLEANUP["sign_out"],"final_id":0}]:
                with pytest.raises(DecodeError):await conn.send({"jsonrpc":"2.0","id":"p-forged","method":"secrets.delete","params":{**CLEANUP,"sign_out":bad}})
            raw=json.dumps({"jsonrpc":"2.0","id":"p-check","method":"secrets.delete","params":CLEANUP})
            for bad in [raw.replace('"params":','"params":{},"params":'),raw.replace('"sign_out":','"sign_out":null,"sign_\\u006fut":'),raw.replace('"final_id": 42','"final_id":42,"final_\\u0069d":42')]:
                assert request_admission(bad)[1] is False
                before=len(sent)
                await conn._dispatch(bad.encode())
                assert len(sent)==before+1 and sent[-1]["error"]["data"]["code"]=="INVALID_PARAMS"
            assert len(sent)==count+3
        finally:conn.closed=True;assert not conn._pending
    asyncio.run(run())


def test_original_body_frame_budgets_and_cleanup_required_extension():
    raw=json.dumps({"jsonrpc":"2.0","id":41,"method":"account.preview_sign_out","params":{"account_id":"synthetic"}})
    assert decode_read_request(raw)
    with pytest.raises(DecodeError):decode_read_request(" "*(MAX_FRAME_BYTES+1)+raw)
    with pytest.raises(DecodeError):decode_read_request(raw.replace('"params":','"params":'+' '*MAX_BYTES))
    with pytest.raises(DecodeError):decode_profile_request(json.dumps({"jsonrpc":"2.0","id":42,"method":"account.sign_out","params":{**PARAMS,"cleanup":True}}))
    assert request_admission('{"jsonrpc":"2.0","id":"legacy","method":"secrets.delete","params":{"key":"old"}}') is None
    assert request_admission('{"jsonrpc":"2.0","id":"legacy","method":"account.sign_out","params":{"account_id":"synthetic","future":true}}') is None


def test_frozen_sources_add_only_the_reviewed_sign_out_seam():
    from sign_out_frozen import method_defs,class_node,rust_view
    root=Path(__file__).resolve().parents[3]
    frozen=json.loads((Path(__file__).parent/"fixtures/sign_out_frozen.json").read_text())
    digest=lambda v:hashlib.sha256(json.dumps(v,sort_keys=True,separators=(",",":")).encode()).hexdigest()
    from max_desktop_frozen import registry_view
    registry=json.loads((root/"schemas/methods/registry.json").read_text())["methods"]
    assert digest([r for r in registry_view(registry) if r["name"]!="account.preview_sign_out"])==frozen["registry"]
    assert digest({p.name:method_defs(json.loads(p.read_text())["$defs"]) for p in (root/"schemas/methods").glob("*.json") if p.name!="registry.json"})==frozen["method_defs"]
    classes={}
    for node in ast.parse((root/"sdk/python/src/contact_hub_sdk/types.py").read_text()).body:
        if isinstance(node,ast.ClassDef):
            node=class_node(node)
            if node is not None:classes[node.name]=ast.dump(node,include_attributes=False)
    assert digest(classes)==frozen["sdk_classes"]
    for name in ["methods","capabilities_gen","dto","common"]:
        source=rust_view((root/f"crates/ch-protocol/src/{name}.rs").read_text(),name)
        assert hashlib.sha256(source.encode()).hexdigest()==frozen["rust_"+name]
