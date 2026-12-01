"""Literal pack search with original real work, whole validation and p-only output."""
import asyncio
import copy
import os
import sys
from dataclasses import replace
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import AsyncMock

import pytest
from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.registry import METHODS
from contact_hub_sdk.testing import FakeCore,schema_check
from contact_hub_sdk.wire import to_wire
from telethon import TelegramClient,functions,types as tl
from telethon.sessions import MemorySession

from sticker_search_native import Native,found
from sticker_manage_native import codec
from sticker_stub import pack_info
from telegram_plugin import sticker_packs,stickers,sticker_writes
from telegram_plugin.plugin import TelegramPlugin


def fixture(*,plugin=None,name="a"):
    plugin=plugin or TelegramPlugin();native=Native();client=AsyncMock(side_effect=native.__call__)
    client.get_me.side_effect=native.get_me;client.session=SimpleNamespace(close=lambda:None)
    owner=SimpleNamespace(id=name,running=True,state="connected",data={"client":client})
    plugin.accounts[name]=owner;catalog=stickers.catalog(owner);catalog.me=100
    batch=stickers.Batch(catalog);token=stickers.pack_info(pack_info(),batch).id;batch.commit({})
    return plugin,owner,client,native,token


async def search(fix,query="  Literal <pack> 😀 \x00  ",limit=None):
    return await fix[0].sticker_search(fix[1],dto.StickersSearchParams(account_id=fix[1].id,query=query,limit=limit))


@pytest.mark.parametrize("limit,expected",[(None,4),(1,1),(2,2),(200,4)])
def test_actual_tl_literal_pack_query_all_four_variants_and_only_p_receipts(limit,expected):
    async def run():
        fix=fixture();query="  Кот <script> 😀 \x00  "
        state=stickers.catalog(fix[1]);assert all(kind=="p" for kind,_ in state.entries.values())
        async with state.lock:value=to_wire(await search(fix,query,limit))
        assert len(value["packs"])==expected and fix[3].self_reads==2 and len(fix[3].searches)==1
        request=fix[3].searches[0];assert request.CONSTRUCTOR_ID==0x35705b8a
        assert request.q==query and request.hash==0 and request.exclude_featured is False
        assert [row["title"] for row in value["packs"]]==[f"Synthetic pack {n}" for n in (70,71,72,73)][:expected]
        assert value["packs"][0]["installed"] is False
        assert all(kind=="p" for kind,_ in state.entries.values()),"cover Documents never issue account d"
        assert "access_hash" not in str(value) and "file_reference" not in str(value)
        before=len(fix[3].calls)
        with pytest.raises(rpc.NotFound):await fix[0].sticker_thumb(fix[1],dto.StickerParams(account_id="a",sticker_id=value["packs"][0]["id"]))
        assert len(fix[3].calls)==before
        fix[2].download_file.assert_not_awaited();fix[2].upload_file.assert_not_awaited()
    asyncio.run(asyncio.wait_for(run(),5))


def test_search_only_capability_is_actual_method_gate_without_invented_base_requirement():
    async def run():
        fix=fixture();fix[0].capabilities.pop("stickers")
        empty=stickers.Catalog();empty.me=100;fix[1].data["sticker_catalog"]=empty
        assert len((await search(fix)).packs)==4 and len(fix[3].searches)==1
        assert len(empty.entries)==4 and all(kind=="p" for kind,_ in empty.entries.values())
        with pytest.raises(rpc.Unavailable):await fix[0].sticker_packs(fix[1],dto.AccountParams(account_id="a"))
        assert len(fix[3].searches)==1
    asyncio.run(asyncio.wait_for(run(),5))


@pytest.mark.parametrize("query,limit",[("",None),("x"*8193,None),("я"*4097,None),("\ud800",None),(1,None),("q",False),("q",0),("q",201),("q",1.0)])
def test_invalid_literal_or_limit_refuses_before_any_self_or_native_lookup(query,limit):
    async def run():
        fix=fixture()
        with pytest.raises(rpc.InvalidParams):await search(fix,query,limit)
        assert fix[3].calls==[] and fix[3].self_reads==0
    asyncio.run(asyncio.wait_for(run(),5))


def test_literal_whitespace_and_exact_utf8_boundary_are_not_trimmed_or_rejected():
    async def run():
        fix=fixture()
        for query in ("   ","я"*4096):
            assert len((await search(fix,query,1)).packs)==1
            assert fix[3].searches[-1].q==query
    asyncio.run(asyncio.wait_for(run(),5))


@pytest.mark.parametrize("wrong",["owner","unknown-self"])
def test_wrong_owner_or_unknown_original_self_refuses_without_lookup_healing(wrong):
    async def run():
        fix=fixture()
        if wrong=="unknown-self":stickers.catalog(fix[1]).me=None
        params=dto.StickersSearchParams(account_id="foreign" if wrong=="owner" else "a",query="literal")
        with pytest.raises(rpc.PluginError):await fix[0].sticker_search(fix[1],params)
        assert fix[3].calls==[] and fix[3].self_reads==0
    asyncio.run(asyncio.wait_for(run(),5))


@pytest.mark.parametrize("defect",["not-modified","unknown","duplicate-pack","duplicate-document","foreign-document","association","keyword","incomplete","empty-document","mask-suffix","native-large","vector-large","association-work"])
def test_hidden_bad_suffix_and_whole_native_work_fail_before_limit_one_or_public_commit(defect):
    async def run():
        fix=fixture();value=fix[3].result;state=stickers.catalog(fix[1]);before=copy.deepcopy(state.entries);sequence=state.sequence
        if defect=="not-modified":fix[3].result=tl.messages.FoundStickerSetsNotModified()
        elif defect=="unknown":value.sets[-1]=tl.User(99)
        elif defect=="duplicate-pack":value.sets[-1]=copy.deepcopy(value.sets[0])
        elif defect=="duplicate-document":value.sets[1].set.count=2;value.sets[1].covers*=2
        elif defect=="foreign-document":value.sets[2].documents[0].attributes[0].stickerset.id=99
        elif defect=="association":value.sets[2].packs[0].documents=[999]
        elif defect=="keyword":value.sets[2].keywords[0].document_id=999
        elif defect=="incomplete":value.sets[2].set.count=2
        elif defect=="empty-document":value.sets[0].cover=tl.DocumentEmpty(80)
        elif defect=="mask-suffix":value.sets[-1].set.masks=True
        elif defect=="native-large":
            value.sets=[tl.StickerSetNoCovered(pack_info(i)) for i in range(70,170)]
            for item in value.sets:item.set.title="x"*4096
        elif defect=="vector-large":value.sets=[tl.StickerSetNoCovered(pack_info(i)) for i in range(4097)]
        else:value.sets[2].packs=[tl.StickerPack("🙂",[82]) for _ in range(4096)]
        with pytest.raises(rpc.PluginError) as caught:await search(fix,limit=1)
        assert not caught.value.data.get("outcome") and len(fix[3].searches)==1
        assert state.entries==before and state.sequence==sequence
    asyncio.run(asyncio.wait_for(run(),5))


def test_real_empty_is_empty_and_requested_prefix_does_not_skip_whole_wire_budget(monkeypatch):
    async def run():
        fix=fixture();fix[3].result=tl.messages.FoundStickerSets(0,[])
        assert to_wire(await search(fix))=={"packs":[]}
        fix[3].result=found();monkeypatch.setattr(stickers,"MAX_RESULT_BYTES",100)
        before=stickers.catalog(fix[1]).entries.copy()
        with pytest.raises(rpc.NotSupported):await search(fix,limit=1)
        assert stickers.catalog(fix[1]).entries==before
    asyncio.run(asyncio.wait_for(run(),5))


@pytest.mark.parametrize("change",["owner","client","catalog","caps","cap-loss","self","run","epoch","stopped"])
def test_actual_query_await_never_adopts_replacement_original_controls(change):
    async def run():
        fix=fixture();plugin,owner,_,native,_=fix;state=stickers.catalog(owner);before=state.entries.copy()
        async def altered(request,value):
            if type(request) is not functions.messages.SearchStickerSetsRequest:return value
            if change=="owner":plugin.accounts[owner.id]=SimpleNamespace(id=owner.id)
            elif change=="client":owner.data["client"]=AsyncMock()
            elif change=="catalog":stickers.revoke(owner);stickers.catalog(owner).me=100
            elif change=="caps":plugin.capabilities={**plugin.capabilities}
            elif change=="cap-loss":plugin.capabilities["stickers.search"]=False
            elif change=="self":native.me=101
            elif change=="run":sticker_packs.invalidate(owner)
            elif change=="epoch":state.invalidate_public(object());state.writer=None
            else:owner.running=False
            return value
        native.hook=altered
        with pytest.raises(rpc.PluginError) as caught:await search(fix)
        assert not caught.value.data.get("outcome") and len(native.searches)==1
        assert state.entries==( {} if change=="epoch" else before)
    asyncio.run(asyncio.wait_for(run(),5))


def test_real_admitted_management_revokes_held_query_and_blocks_new_reads_until_actual_settlement():
    async def run():
        fix=fixture();query_entered,query_release,write_entered,write_release=asyncio.Event(),asyncio.Event(),asyncio.Event(),asyncio.Event()
        async def held(request,value):
            if type(request) is functions.messages.SearchStickerSetsRequest:query_entered.set();await query_release.wait()
            if type(request) is functions.messages.InstallStickerSetRequest:write_entered.set();await write_release.wait()
            return value
        fix[3].hook=held;caller=asyncio.create_task(search(fix));writer=None
        try:
            await query_entered.wait();state=stickers.catalog(fix[1]);old_epoch=state.epoch
            writer=asyncio.create_task(fix[0].sticker_install(fix[1],dto.StickersInstallParams(account_id="a",pack_id=fix[4],installed=True)))
            await write_entered.wait();assert state.epoch is not old_epoch and state.live and state.entries=={}
            before=len(fix[3].searches)
            with pytest.raises(rpc.Unavailable):await search(fix,"new query")
            assert len(fix[3].searches)==before
            write_release.set();assert await writer is None
            query_release.set()
            with pytest.raises(rpc.PluginError):await caller
            assert state.entries=={} and sticker_writes.writers(fix[0])=={}
            fix[3].hook=None
            assert len((await search(fix,"explicit fresh query")).packs)==4
            assert all(kind=="p" for kind,_ in state.entries.values())
        finally:
            query_release.set();write_release.set();await asyncio.gather(caller,return_exceptions=True)
            if writer is not None:await asyncio.gather(writer,return_exceptions=True)
            await sticker_packs.drain(fix[1])
    asyncio.run(asyncio.wait_for(run(),5))


def test_search_and_installed_reads_share_four_actual_jobs_until_lost_caller_stop_drain():
    async def run():
        plugin=TelegramPlugin();fixes=[fixture(plugin=plugin,name=name) for name in "abcde"]
        entered,cancelled,release,disconnected=asyncio.Queue(),asyncio.Queue(),asyncio.Event(),asyncio.Event()
        async def held(request,value):
            if type(request) is functions.messages.SearchStickerSetsRequest:
                await entered.put(None)
                while not release.is_set():
                    try:await release.wait()
                    except asyncio.CancelledError:await cancelled.put(None)
            return value
        for fix in fixes[:4]:fix[3].hook=held
        callers=[asyncio.create_task(search(fix)) for fix in fixes[:4]];stopping=None
        try:
            for _ in range(4):await entered.get()
            for fix,method in ((fixes[0],"search"),(fixes[4],"search"),(fixes[4],"packs")):
                with pytest.raises(rpc.Unavailable):
                    if method=="search":await search(fix)
                    else:await plugin.sticker_packs(fix[1],dto.AccountParams(account_id=fix[1].id))
            assert len(plugin._sticker_pack_pool["accounts"])==4 and fixes[4][3].calls==[]
            for caller in callers:
                caller.cancel()
                with pytest.raises(rpc.Cancelled):await caller
            for record in tuple(plugin._sticker_pack_pool["tasks"]):record.cancel()
            for _ in range(4):await cancelled.get()
            fixes[0][2].disconnect.side_effect=lambda:disconnected.set()
            stopping=asyncio.create_task(plugin.on_account_stop(fixes[0][1]));await disconnected.wait()
            assert not stopping.done();stopping.cancel()
            with pytest.raises(asyncio.CancelledError):await stopping
            assert len(plugin._sticker_pack_pool["accounts"])==4
            release.set()
            for fix in fixes:await sticker_packs.drain(fix[1])
            assert plugin._sticker_pack_pool["accounts"]==set()
            assert len((await search(fixes[4])).packs)==4
        finally:
            release.set();await asyncio.gather(*callers,return_exceptions=True)
            for fix in fixes:await sticker_packs.drain(fix[1])
            if stopping is not None:await asyncio.gather(stopping,return_exceptions=True)
    asyncio.run(asyncio.wait_for(run(),5))


def test_actual_registry_deadline_retains_cancellation_resistant_query_until_native_settlement(monkeypatch):
    async def run():
        fix=fixture();entered,cancelled,release=asyncio.Event(),asyncio.Event(),asyncio.Event()
        monkeypatch.setitem(METHODS,"stickers.search",replace(METHODS["stickers.search"],timeout_seconds=0.02))
        # Admission and the synchronous self/TL fixture codecs must not spend
        # the tiny test budget before the native await whose lifetime we test.
        # Keep the actual registry-driven asyncio timer; advance the Guard's
        # elapsed-time clock only when that timer really cancels native I/O.
        clock=[0.0]
        monkeypatch.setattr(sticker_packs,"monotonic",lambda:clock[0])
        async def held(request,value):
            if type(request) is functions.messages.SearchStickerSetsRequest:
                entered.set()
                try:await release.wait()
                except asyncio.CancelledError:
                    clock[0]=METHODS["stickers.search"].timeout_seconds
                    cancelled.set();await release.wait()
            return value
        fix[3].hook=held;caller=asyncio.create_task(search(fix))
        try:
            await entered.wait();await cancelled.wait();assert not caller.done() and fix[0]._sticker_pack_pool["accounts"]=={"a"}
            release.set()
            with pytest.raises(rpc.RpcTimeout) as caught:await caller
            assert not caught.value.data.get("outcome") and len(fix[3].searches)==1
        finally:release.set();await asyncio.gather(caller,return_exceptions=True);await sticker_packs.drain(fix[1])
    asyncio.run(asyncio.wait_for(run(),5))


class CachedClient(TelegramClient):
    def __init__(self,native):
        super().__init__(MemorySession(),1,"0"*32,request_retries=0,flood_sleep_threshold=0)
        self._mb_entity_cache.set_self_user(100,False,123);self.native,self.queries=native,[]
    async def __call__(self,request,**kwargs):
        request=codec(request);self.queries.append(request)
        if type(request) is functions.users.GetUsersRequest:
            assert len(request.id)==1 and type(request.id[0]) is tl.InputUserSelf
            return [await self.native.get_me()]
        return await self.native(request)


@pytest.mark.parametrize("when",["before","after"])
def test_actual_cached_client_cannot_substitute_its_old_self_for_full_search_identity(when):
    async def run():
        fix=fixture();plugin,owner,_,native,token=fix;client=CachedClient(native);owner.data["client"]=client
        fix=(plugin,owner,client,native,token)
        if when=="before":native.me=101
        else:
            async def changed(request,value):
                if type(request) is functions.messages.SearchStickerSetsRequest:native.me=101
                return value
            native.hook=changed
        try:
            assert (await client.get_me(input_peer=True)).user_id==100 and client.queries==[]
            with pytest.raises(rpc.Unavailable):await search(fix)
            assert native.self_reads==(1 if when=="before" else 2) and len(native.searches)==int(when=="after")
            assert client._mb_entity_cache.self_id==100
        finally:client.session.close()
    asyncio.run(asyncio.wait_for(run(),5))


@pytest.fixture
def search_core(tmp_path,request):
    root=Path(__file__).resolve().parents[1]
    bootstrap="""
import os,sys
os.umask(0o077)
sys.path.insert(0,'tests')
from sticker_search_native import SearchStub
from telegram_plugin.plugin import TelegramPlugin
plugin=TelegramPlugin(factory=SearchStub)
if sys.argv[1]=='without-search':plugin.capabilities.pop('stickers.search')
if sys.argv[1]=='without-base':plugin.capabilities.pop('stickers')
plugin.run()
"""
    with FakeCore([sys.executable,"-c",bootstrap,getattr(request,"param","normal")],plugin_dir=root,
        tmp=tmp_path,env={**os.environ,"HOME":str(tmp_path/"home")},check=schema_check(root.parents[1]/"schemas")) as core:yield core


@pytest.mark.parametrize("mode",[150,151,152,153,154,155,156,157])
def test_actual_sdk_ndjson_search_packs_wire_full_refusal_empty_and_privacy(search_core,mode):
    core=search_core;assert core.initialize()["capabilities"]["stickers.search"] is True
    core.start("a",{"api_id":mode},{"api_hash":"0"*32});core.event("status",account_id="a",state="connected")
    before=len(core.all_events)
    params={"account_id":"a","query":"  literal Кот <pack> 😀  ","limit":None}
    if mode in (150,154):
        value=core.call("stickers.search",params)
        assert len(value["packs"])==(4 if mode==150 else 0)
        assert "access_hash" not in str(value) and "file_reference" not in str(value)
        if mode==150:
            assert value["packs"][0]["installed"] is False
            assert core.call("stickers.search",{**params,"limit":1})["packs"][0]==value["packs"][0]
            token=value["packs"][0]["id"]
            assert core.error("stickers.thumb",{"account_id":"a","sticker_id":token})["data"]["code"]=="NOT_FOUND"
    else:
        error=core.error("stickers.search",params)
        assert not error["data"].get("outcome") and "private-search-error" not in str(error)
    assert len(core.all_events)==before and core.shutdown()==0


@pytest.mark.parametrize("search_core",["without-base"],indirect=True)
def test_actual_sdk_search_capability_alone_works_and_defaults_null_or_omitted_limit(search_core):
    core=search_core;caps=core.initialize()["capabilities"];assert caps["stickers.search"] is True and "stickers" not in caps
    core.start("a",{"api_id":150},{"api_hash":"0"*32});core.event("status",account_id="a",state="connected")
    p={"account_id":"a","query":"literal"}
    assert len(core.call("stickers.search",p)["packs"])==4
    assert len(core.call("stickers.search",{**p,"limit":None})["packs"])==4
    assert core.shutdown()==0


@pytest.mark.parametrize("search_core",["without-search"],indirect=True)
def test_actual_sdk_missing_search_capability_refuses_before_owner_or_native_lookup(search_core):
    core=search_core;assert "stickers.search" not in core.initialize()["capabilities"]
    assert core.error("stickers.search",{"account_id":"unstarted","query":"literal"})["data"]=={"code":"NOT_SUPPORTED","capability":"stickers.search"}
    assert core.shutdown()==0


def test_actual_sdk_noninstalled_search_p_requires_real_full_detail_before_preview_send_and_management(search_core):
    core=search_core;core.initialize();core.start("a",{"api_id":150},{"api_hash":"0"*32});core.event("status",account_id="a",state="connected")
    searched=core.call("stickers.search",{"account_id":"a","query":"literal","limit":1})["packs"][0]
    assert searched["installed"] is False
    detail=core.call("stickers.pack",{"account_id":"a","pack_id":searched["id"]})
    assert detail["pack"]["id"]==searched["id"] and len(detail["stickers"])==2
    doc=detail["stickers"][0]["id"]
    preview=core.call("stickers.thumb",{"account_id":"a","sticker_id":doc})
    assert Path(preview["path"]).is_file(),"explicit detail-issued d is needed for native preview IO"
    sent=core.call("stickers.send",{"account_id":"a","chat_id":"17","sticker_id":doc})
    assert sent["message"]["id"]=="50"
    assert core.call("stickers.install",{"account_id":"a","pack_id":searched["id"],"installed":True})=={}
    assert core.shutdown()==0
