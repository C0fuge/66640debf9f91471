"""Original pack desired state, public epoch and actual shared write settlement."""
import asyncio
import copy
import os
import stat
import sys
import threading
from dataclasses import replace
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import AsyncMock

import pytest
from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.registry import METHODS
from contact_hub_sdk.testing import FakeCore, schema_check
from telethon import TelegramClient, functions, types as tl, errors as tg
from telethon.sessions import MemorySession

from sticker_manage_native import Native, WRITES, codec
from sticker_stub import pack_info, sticker, JPEG
from telegram_plugin import stickers, sticker_manage as manage, sticker_writes, sticker_favorites, cache as cache_files
from telegram_plugin.plugin import TelegramPlugin


def fixture(*, plugin=None, name="a", cache_dir=None):
    plugin = plugin or TelegramPlugin(); native = Native()
    client = AsyncMock(side_effect=native.__call__); client.get_me.side_effect = native.get_me
    client.get_input_entity.side_effect = native.sender.entity
    client.session = SimpleNamespace(close=lambda: None)
    owner = SimpleNamespace(id=name, running=True, state="connected", data={"client": client},cache_dir=cache_dir,progress=AsyncMock())
    plugin.accounts[name] = owner; catalog = stickers.catalog(owner); catalog.me = 100
    batch = stickers.Batch(catalog); p = stickers.pack_info(pack_info(), batch).id
    d = stickers.sticker_info(sticker(cached=False), batch).id; batch.commit({})
    return plugin, owner, client, native, p, d


async def write(fix, desired=True):
    return await fix[0].sticker_install(fix[1], dto.StickersInstallParams(account_id=fix[1].id, pack_id=fix[4], installed=desired))


async def operation(fix, kind):
    if kind == "manage": return await write(fix)
    if kind == "favorite": return await fix[0].sticker_set_favorite(fix[1], dto.StickersSetFavoriteParams(account_id=fix[1].id,sticker_id=fix[5],favorite=True))
    return await fix[0].sticker_send(fix[1], dto.StickersSendParams(account_id=fix[1].id,chat_id="17",sticker_id=fix[5]))


def mutations(native): return [q for q in native.calls if type(q) in WRITES]


@pytest.mark.parametrize("desired,initial,archived", [(True,False,False),(False,True,False),(True,True,False),(False,False,False),(True,True,True),(False,True,True)])
def test_exact_original_p_true_false_fresh_noops_and_archived_is_not_uninstalled(desired, initial, archived):
    async def run():
        fix=fixture(); native=fix[3]; native.installed,native.archived=initial,archived
        state=stickers.catalog(fix[1]); old_epoch,old_sequence=state.epoch,state.sequence
        async with state.lock: assert await write(fix,desired) is None
        writes=mutations(native); expected=initial is not desired or desired and archived
        assert len(writes)==int(expected) and native.reads==1+int(expected)
        assert native.installed is desired and (not desired or not native.archived)
        if writes:
            assert type(writes[0]) is (functions.messages.InstallStickerSetRequest if desired else functions.messages.UninstallStickerSetRequest)
            assert (writes[0].stickerset.id,writes[0].stickerset.access_hash)==(70,71)
        assert state.live and state.me==100 and state.epoch is not old_epoch and state.entries=={} and state.sequence==old_sequence
        assert sticker_writes.writers(fix[0])=={} and state.waiters==0
        with pytest.raises(rpc.NotFound): state.resolve(fix[4],"p")
        fresh=await fix[0].sticker_recent(fix[1],dto.StickersRecentParams(account_id=fix[1].id,limit=1))
        assert fresh.stickers[0].pack_id!=fix[4] and fresh.stickers[0].id!=fix[5]
        fix[2].download_file.assert_not_awaited();fix[2].upload_file.assert_not_awaited()
    asyncio.run(asyncio.wait_for(run(),5))


@pytest.mark.parametrize("covered", ["single","multi","full","none"])
def test_install_archive_is_real_target_success_without_affected_list_or_public_refs(covered):
    async def run():
        fix=fixture(); pack=pack_info(90)
        doc=sticker(98,pack=90)
        value=tl.StickerSetCovered(pack,doc) if covered=="single" else tl.StickerSetMultiCovered(pack,[doc]) if covered=="multi" else tl.StickerSetFullCovered(pack,[tl.StickerPack("🙂",[98])],[tl.StickerKeyword(98,["literal"])],[doc]) if covered=="full" else tl.StickerSetNoCovered(pack)
        fix[3].install_ack=tl.messages.StickerSetInstallResultArchive([value])
        assert await write(fix) is None
        assert len(mutations(fix[3]))==1 and fix[3].reads==2 and stickers.catalog(fix[1]).entries=={}
    asyncio.run(asyncio.wait_for(run(),5))


@pytest.mark.parametrize("defect", ["false","none","integer","install-bool","install-null","lost","definite","marked","post-count","post-hash","post-empty","mismatch","archive-duplicate","archive-large"])
def test_actual_postdispatch_failures_marker_priority_and_exact_uninstall_true(defect):
    async def run():
        fix=fixture(); native=fix[3]; desired=defect not in ("false","none","integer")
        native.installed=not desired
        if defect in ("false","none","integer"):native.uninstall_ack={"false":False,"none":None,"integer":1}[defect]
        elif defect in ("lost","definite","marked"):
            native.error=ConnectionError("private-management-error") if defect=="lost" else tg.StickersetInvalidError(None)
            if defect=="marked":native.error.data={"outcome":"unknown"}
        elif defect=="mismatch":native.keep=True
        elif defect=="archive-duplicate":native.install_ack=tl.messages.StickerSetInstallResultArchive([tl.StickerSetNoCovered(pack_info(90))]*2)
        elif defect=="archive-large":native.install_ack=tl.messages.StickerSetInstallResultArchive([tl.StickerSetNoCovered(pack_info(i)) for i in range(4097)])
        elif defect in ("install-bool","install-null"):
            async def malformed(request,value):return (True if defect=="install-bool" else None) if type(request) in WRITES else value
            native.hook=malformed
        else:native.defect=defect
        with pytest.raises(rpc.PluginError) as caught:await write(fix,desired)
        assert (caught.value.data.get("outcome")=="unknown") is (defect!="definite") and len(mutations(native))==1
        assert "private-management-error" not in str(caught.value)
        assert sticker_writes.writers(fix[0])=={}
    asyncio.run(asyncio.wait_for(run(),5))


class CachedClient(TelegramClient):
    def __init__(self,native):
        super().__init__(MemorySession(),1,"0"*32,request_retries=0,flood_sleep_threshold=0)
        self._mb_entity_cache.set_self_user(100,False,123)
        self.native,self.queries=native,[]

    async def __call__(self,request,**kwargs):
        request=codec(request);self.queries.append(request)
        if type(request) is functions.users.GetUsersRequest:
            assert len(request.id)==1 and type(request.id[0]) is tl.InputUserSelf
            return [await self.native.get_me()]
        return await self.native(request)


@pytest.mark.parametrize("when", ["before","after"])
def test_actual_cached_client_self_does_not_replace_fresh_full_pre_or_post_attestation(when):
    async def run():
        fix=fixture();plugin,owner,_,native,p,d=fix;client=CachedClient(native);owner.data["client"]=client
        fix=(plugin,owner,client,native,p,d)
        if when=="before":native.me=101
        else:
            async def change(request,value):
                if type(request) in WRITES:native.me=101
                return value
            native.hook=change
        try:
            assert (await client.get_me(input_peer=True)).user_id==100 and client.queries==[]
            with pytest.raises(rpc.PluginError) as caught:await write(fix)
            assert (caught.value.data.get("outcome")=="unknown") is (when=="after")
            assert len(mutations(native))==int(when=="after")
            assert native.self_reads==(1 if when=="before" else 3) and client._mb_entity_cache.self_id==100
        finally:client.session.close()
    asyncio.run(asyncio.wait_for(run(),5))


@pytest.mark.parametrize("change", ["owner","client","catalog","caps","self","run","stopped"])
@pytest.mark.parametrize("after", [False,True])
def test_original_controls_before_and_after_possible_write_never_heal(change,after):
    async def run():
        fix=fixture(); plugin,owner,_,native,_,_=fix
        async def altered(request,value):
            if (type(request) in WRITES) is not after:return value
            if change=="owner":plugin.accounts[owner.id]=SimpleNamespace(id=owner.id)
            elif change=="client":owner.data["client"]=AsyncMock()
            elif change=="catalog":stickers.revoke(owner);stickers.catalog(owner).me=100
            elif change=="caps":plugin.capabilities={**plugin.capabilities}
            elif change=="self":native.me=101
            elif change=="run":manage.invalidate(owner)
            else:owner.running=False
            return value
        native.hook=altered
        with pytest.raises(rpc.PluginError) as caught:await write(fix)
        assert (caught.value.data.get("outcome")=="unknown") is after and len(mutations(native))==int(after)
    asyncio.run(asyncio.wait_for(run(),5))


@pytest.mark.parametrize("first", ["manage","favorite","send"])
@pytest.mark.parametrize("second", ["manage","favorite","send"])
def test_all_three_actual_cross_write_orderings_are_busy_without_consuming_or_rotating_again(first,second):
    async def run():
        fix=fixture(); entered,release=asyncio.Event(),asyncio.Event()
        async def held(request,value):
            if type(request) in WRITES:entered.set();await release.wait()
            return value
        fix[3].hook=held; caller=asyncio.create_task(operation(fix,first))
        try:
            await entered.wait();catalog=stickers.catalog(fix[1]);epoch,sequence=catalog.epoch,catalog.sequence;calls=len(fix[3].calls)
            with pytest.raises(rpc.Unavailable):await operation(fix,second)
            assert catalog.epoch is epoch and catalog.sequence==sequence and len(fix[3].calls)==calls
            if first!="send":
                for read in (
                    lambda:fix[0].sticker_recent(fix[1],dto.StickersRecentParams(account_id="a")),
                    lambda:fix[0].sticker_favorites(fix[1],dto.AccountParams(account_id="a")),
                    lambda:fix[0].sticker_packs(fix[1],dto.AccountParams(account_id="a")),
                    lambda:fix[0].sticker_thumb(fix[1],dto.StickerParams(account_id="a",sticker_id=fix[5]))):
                    with pytest.raises(rpc.Unavailable):await read()
                assert len(fix[3].calls)==calls
            assert len(sticker_writes.writers(fix[0]))==1
            release.set();await caller;assert sticker_writes.writers(fix[0])=={}
        finally:release.set();await asyncio.gather(caller,return_exceptions=True);await manage.drain(fix[1]);await sticker_favorites.drain(fix[1])
    asyncio.run(asyncio.wait_for(run(),5))


def test_old_staged_batch_checks_epoch_before_accessing_revoked_used_entries():
    async def run():
        fix=fixture();catalog=stickers.catalog(fix[1]);batch=stickers.Batch(catalog)
        assert batch.reference("p",tl.InputStickerSetID(70,71))==fix[4]
        assert await write(fix) is None and catalog.entries=={}
        with pytest.raises(rpc.Unavailable):batch.commit({})
        with pytest.raises(rpc.Unavailable):batch.reference("p",tl.InputStickerSetID(70,71))
    asyncio.run(asyncio.wait_for(run(),5))


@pytest.mark.parametrize("source", ["recent","favorites","packs","pack"])
def test_actual_old_read_cannot_late_batch_commit_after_a_completed_mutation(source):
    async def run():
        fix=fixture();native=fix[3];entered,release=asyncio.Event(),asyncio.Event()
        method={"recent":functions.messages.GetRecentStickersRequest,"favorites":functions.messages.GetFavedStickersRequest,
                "packs":functions.messages.GetAllStickersRequest,"pack":functions.messages.GetStickerSetRequest}[source]
        original_task=None
        async def held(request,value):
            if type(request) is method and asyncio.current_task() is original_task:
                entered.set();await release.wait()
            return value
        native.hook=held
        async def reading():
            nonlocal original_task
            # Owned pack/favorite wrappers use their actual inner task; capture
            # it in the first native callback rather than borrow a caller task.
            if source=="recent":return await fix[0].sticker_recent(fix[1],dto.StickersRecentParams(account_id="a"))
            if source=="favorites":return await fix[0].sticker_favorites(fix[1],dto.AccountParams(account_id="a"))
            if source=="packs":return await fix[0].sticker_packs(fix[1],dto.AccountParams(account_id="a"))
            return await fix[0].sticker_pack(fix[1],dto.PackParams(account_id="a",pack_id=fix[4]))
        async def first(request,value):
            nonlocal original_task
            if type(request) is method and original_task is None:original_task=asyncio.current_task()
            return await held(request,value)
        native.hook=first;caller=asyncio.create_task(reading())
        try:
            await entered.wait();old=stickers.catalog(fix[1]);assert await write(fix) is None
            assert old.entries=={} and old.live and old.writer is None
            release.set()
            with pytest.raises(rpc.PluginError) as caught:await caller
            assert not caught.value.data.get("outcome") and old.entries=={}
            # Neither old d nor p can produce another native frame after revoke.
            before=len(native.calls)
            with pytest.raises(rpc.NotFound):await fix[0].sticker_send(fix[1],dto.StickersSendParams(account_id="a",chat_id="17",sticker_id=fix[5]))
            assert len(native.calls)==before
        finally:release.set();await asyncio.gather(caller,return_exceptions=True);await manage.drain(fix[1]);await sticker_favorites.drain(fix[1])
    asyncio.run(asyncio.wait_for(run(),5))


@pytest.mark.parametrize("phase", ["queue","download","fsync"])
def test_actual_old_thumbnail_queue_download_and_fsync_cannot_adopt_path_after_mutation(tmp_path,monkeypatch,phase):
    async def run():
        fix=fixture(cache_dir=tmp_path/"cache");entered,release=asyncio.Event(),asyncio.Event()
        thread_release=threading.Event();loop=asyncio.get_running_loop();original_sync=cache_files.os.fsync
        async def download(location,*,file,file_size,dc_id,progress_callback):
            assert type(codec(location)) is tl.InputDocumentFileLocation and location.id==80
            assert file_size==len(JPEG) and dc_id==2
            if phase=="download":entered.set();await release.wait()
            file.write(JPEG);await progress_callback(len(JPEG),len(JPEG))
        fix[2].download_file.side_effect=download
        queue=None;queue_hold=None
        if phase=="queue":
            from telegram_plugin.downloads import DownloadQueue
            queue=DownloadQueue();fix[1].data["download_queue"]=queue
            queue_hold=queue.slot();await queue_hold.__aenter__()
            wake=queue.wake
            def observed_queue():
                wake()
                if queue.waiting:entered.set()
            queue.wake=observed_queue
        if phase=="fsync":
            def sync(fd):
                if stat.S_ISREG(os.fstat(fd).st_mode):loop.call_soon_threadsafe(entered.set);thread_release.wait()
                return original_sync(fd)
            monkeypatch.setattr(cache_files.os,"fsync",sync)
        caller=asyncio.create_task(fix[0].sticker_thumb(fix[1],dto.StickerParams(account_id="a",sticker_id=fix[5])))
        try:
            await entered.wait();assert await write(fix) is None
            release.set();thread_release.set()
            if queue_hold is not None:await queue_hold.__aexit__(None,None,None);queue_hold=None
            with pytest.raises(rpc.PluginError):await caller
            assert not list((tmp_path/"cache").rglob("*.part"))
            assert not list((tmp_path/"cache").rglob("*.jpg")),"epoch refused before actual rename"
        finally:
            release.set();thread_release.set()
            if queue_hold is not None:await queue_hold.__aexit__(None,None,None)
            await asyncio.gather(caller,return_exceptions=True)
    asyncio.run(asyncio.wait_for(run(),5))


def test_four_actual_writer_records_lost_callers_repeated_native_cancel_and_lost_stop_drain():
    async def run():
        plugin=TelegramPlugin();fixes=[fixture(plugin=plugin,name=name) for name in "abcde"]
        entered,cancelled,release,disconnected=asyncio.Queue(),asyncio.Queue(),asyncio.Event(),asyncio.Event()
        async def held(request,value):
            if type(request) in WRITES:
                await entered.put(None)
                while not release.is_set():
                    try:await release.wait()
                    except asyncio.CancelledError:await cancelled.put(None)
            return value
        for fix in fixes[:4]:fix[3].hook=held
        callers=[asyncio.create_task(write(fix)) for fix in fixes[:4]];stopping=None
        try:
            for _ in range(4):await entered.get()
            assert len(sticker_writes.writers(plugin))==4
            with pytest.raises(rpc.Unavailable):await operation(fixes[4],"send")
            assert mutations(fixes[4][3])==[]
            for caller in callers:
                caller.cancel()
                with pytest.raises(rpc.PluginError) as caught:await caller
                assert caught.value.data["outcome"]=="unknown"
            for _ in range(2):
                for record in tuple(sticker_writes.writers(plugin).values()):record.task.cancel()
                for _ in range(4):await cancelled.get()
                assert len(sticker_writes.writers(plugin))==4
            fixes[0][2].disconnect.side_effect=lambda:disconnected.set()
            stopping=asyncio.create_task(plugin.on_account_stop(fixes[0][1]));await disconnected.wait()
            assert not stopping.done();stopping.cancel()
            with pytest.raises(asyncio.CancelledError):await stopping
            assert len(sticker_writes.writers(plugin))==4
            release.set()
            for fix in fixes:await manage.drain(fix[1])
            assert sticker_writes.writers(plugin)=={}
            assert await write(fixes[4]) is None
        finally:
            release.set();await asyncio.gather(*callers,return_exceptions=True)
            for fix in fixes:await manage.drain(fix[1])
            if stopping is not None:await asyncio.gather(stopping,return_exceptions=True)
    asyncio.run(asyncio.wait_for(run(),5))


def test_actual_deadline_keeps_write_record_until_cancellation_resistant_native_settles(monkeypatch):
    async def run():
        fix=fixture();entered,cancelled,release=asyncio.Event(),asyncio.Event(),asyncio.Event()
        monkeypatch.setitem(METHODS,"stickers.install",replace(METHODS["stickers.install"],timeout_seconds=0.02))
        async def held(request,value):
            if type(request) in WRITES:
                entered.set()
                try:await release.wait()
                except asyncio.CancelledError:cancelled.set();await release.wait()
            return value
        fix[3].hook=held;caller=asyncio.create_task(write(fix))
        try:
            await entered.wait();await cancelled.wait();assert not caller.done() and len(sticker_writes.writers(fix[0]))==1
            release.set()
            with pytest.raises(rpc.RpcTimeout) as caught:await caller
            assert caught.value.data["outcome"]=="unknown" and len(mutations(fix[3]))==1
        finally:release.set();await asyncio.gather(caller,return_exceptions=True);await manage.drain(fix[1])
    asyncio.run(asyncio.wait_for(run(),5))


@pytest.fixture
def manage_core(tmp_path,request):
    root=Path(__file__).resolve().parents[1]
    bootstrap="""
import os,sys
os.umask(0o077)
sys.path.insert(0,'tests')
from sticker_manage_native import ManageStub
from telegram_plugin.plugin import TelegramPlugin
plugin=TelegramPlugin(factory=ManageStub)
if sys.argv[1]=='without-manage':plugin.capabilities.pop('stickers.manage')
plugin.run()
"""
    with FakeCore([sys.executable,"-c",bootstrap,getattr(request,"param","normal")],plugin_dir=root,
        tmp=tmp_path,env={**os.environ,"HOME":str(tmp_path/"home")},check=schema_check(root.parents[1]/"schemas")) as core:yield core


@pytest.mark.parametrize("source", ["recent","favorites"])
@pytest.mark.parametrize("mode", [130,131,132,133,134,135,136,137,138,139])
def test_actual_sdk_issued_noninstalled_pack_discovery_and_target_only_management_wire(manage_core,source,mode):
    core=manage_core;assert core.initialize()["capabilities"]["stickers.manage"] is True
    core.start("a",{"api_id":mode},{"api_hash":"0"*32});core.event("status",account_id="a",state="connected")
    token=core.call("stickers."+source,{"account_id":"a"})["stickers"][0]["pack_id"]
    before=len(core.all_events);desired=mode not in (132,139)
    params={"account_id":"a","pack_id":token,"installed":desired}
    if mode in (130,131,138,139):assert core.call("stickers.install",params)=={}
    else:
        error=core.error("stickers.install",params)
        assert (error["data"].get("outcome")=="unknown") is (mode!=134)
        assert "private-management-error" not in str(error)
    assert len(core.all_events)==before and core.shutdown()==0


@pytest.mark.parametrize("manage_core", ["without-manage"], indirect=True)
def test_actual_sdk_missing_manage_capability_refuses_before_handler(manage_core):
    core=manage_core;assert "stickers.manage" not in core.initialize()["capabilities"]
    core.start("a",{"api_id":130},{"api_hash":"0"*32});core.event("status",account_id="a",state="connected")
    assert core.error("stickers.install",{"account_id":"a","pack_id":"never-issued","installed":True})["data"]=={"code":"NOT_SUPPORTED","capability":"stickers.manage"}
    assert core.shutdown()==0
