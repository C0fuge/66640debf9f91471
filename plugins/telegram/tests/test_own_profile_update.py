"""ADR0073 synthetic original-owner regression sources; execute only in Actions."""
import asyncio
import copy
import json
import struct
from dataclasses import replace
import pytest
from contact_hub_sdk.transport import encode_frame
from contact_hub_sdk.wire import to_wire
from telethon import types as tl
from native_case import run
from own_profile_update_native import Harness,SELF,FULL,UPDATE
from telegram_plugin import own_profile_update as own, own_profile_update_wire as wire
from telegram_plugin import raw_transport,group_member_invite,profile_photos

async def turns():
    for _ in range(8):await asyncio.sleep(0)

def refused(result,phase='before_remote'):
    assert 'result' not in result
    error=result['error'];assert error['code']==-32602 and error['data']['code']=='INVALID_PARAMS'
    assert error['data']['profile_update']['phase']==phase
    assert error['data']['profile_update']['retry_safe'] is False

def unknown(result):
    assert 'result' not in result
    assert 'profile_update' not in result['error']['data']
    assert result['error']['data']['outcome']=='unknown' and result['error']['data']['retry_safe'] is False

@pytest.mark.parametrize('bits',range(1,8))
def test_original_complete_read_and_all_seven_single_raw_change_subsets(bits):
    async def case():
        h=await Harness.create();read=await h.call();meta=read['result']['profile']['ext']['telegram']['profile_update']
        assert set(meta)=={'version','can_edit','proof_id','read_id','fields'} and meta['can_edit']
        assert meta['fields']=={'first_name':'Original','last_name':'Family','bio':'Original bio'}
        assert meta['read_id']==read['id'] and len(meta['proof_id'])==64
        p={'account_id':h.account.id,'review':h.review_tuple}
        values={'first_name':'Changed','last_name':'New family','bio':'Updated bio'}
        p.update({k:v for i,(k,v) in enumerate(values.items()) if bits&(1<<i)})
        result=await h.call(own.METHOD,p)
        assert set(result['result'])=={'profile','profile_update'}
        assert result['result']['profile_update']=={'version':1,**h.review_tuple}
        assert 'ext' not in result['result']['profile'] or 'profile_update' not in result['result']['profile']['ext'].get('telegram',{})
        assert len(h.native.updates)==1
        request=h.native.updates[0]
        for k in values:assert getattr(request,'about' if k=='bio' else k)==p.get(k)
        assert sum(type(r) is SELF for r in h.native.calls)==3
        assert sum(type(r) is FULL for r in h.native.calls)==3
        assert not h.plugin._chat_settings_pool['accounts'] and not h.account.data['sync_lock'].locked()
        h.client.get_me.assert_not_awaited();h.client.get_input_entity.assert_not_awaited()
        assert h.sender._updates_queue.empty()
        await h.close()
    run(case())

@pytest.mark.parametrize('absent',[False,True])
def test_known_empty_fields_are_separate_from_ordinary_profile_null_and_explicit_clear(absent):
    async def case():
        h=await Harness.create()
        if absent:h.native.own.last_name=h.native.about=None
        read=await h.call();p=read['result']['profile'];m=p['ext']['telegram']['profile_update']
        if absent:
            assert m['fields']['last_name']==m['fields']['bio']==''
            assert p.get('last_name') is None and p.get('bio') is None
            params={'account_id':h.account.id,'review':h.review_tuple,'first_name':'Changed'}
        else:params={'account_id':h.account.id,'review':h.review_tuple,'last_name':'','bio':''}
        result=await h.call(own.METHOD,params);assert 'result' in result
        req=h.native.updates[0]
        assert (req.last_name,req.about)==((None,None) if absent else ('',''))
        await h.close()
    run(case())

@pytest.mark.parametrize('patch',[{'first_name':None},{'last_name':None},{'bio':None},{'first_name':''},{'first_name':' '},{'first_name':'x'*65},{'last_name':'x'*65},{'bio':'x'*71},{'bio':'nul\0'},{'username':None},{'photo_path':None},{'remove_photo':False},{'force':True}])
def test_null_unsupported_and_local_bounds_refuse_before_native_dispatch(patch):
    async def case():
        h=await Harness.create();await h.call();before=len(h.native.calls)
        result=await h.call(own.METHOD,{'account_id':h.account.id,'review':h.review_tuple,**patch})
        assert 'error' in result and len(h.native.calls)==before and not h.native.updates
        await h.close()
    run(case())

@pytest.mark.parametrize('change',['first','last','bio','presence','self','hash','bot','min','support','deleted'])
def test_original_full_preflight_and_identity_loss_never_dispatch_mutation(change):
    async def case():
        h=await Harness.create();await h.call()
        if change=='first':h.native.own.first_name='Other'
        elif change=='last':h.native.own.last_name='Other'
        elif change=='bio':h.native.about='Other'
        elif change=='presence':h.native.own.last_name=None
        else:
            if change=='self':h.native.own.id=101
            elif change=='hash':h.native.own.access_hash=201
            else:setattr(h.native.own,change,True)
        result=await h.call(own.METHOD);refused(result);assert not h.native.updates
        await h.close()
    run(case())

def test_noop_consumes_original_review_and_new_read_cannot_replay_old_tuple():
    async def case():
        h=await Harness.create();await h.call();old=copy.deepcopy(h.review_tuple)
        result=await h.call(own.METHOD,{'account_id':h.account.id,'review':old,'bio':'Original bio'});refused(result)
        await h.call();result=await h.call(own.METHOD,{'account_id':h.account.id,'review':old,'bio':'Changed'})
        assert 'error' in result and not h.native.updates
        await h.close()
    run(case())

@pytest.mark.parametrize('reject',[(400,'FIRSTNAME_INVALID'),(400,'ABOUT_TOO_LONG'),(420,'FLOOD_WAIT_3'),(400,'FIRSTNAME_INVALID_suffix')])
def test_only_pinned_request_local_exact_400_denials_emit_settled_refusal(reject):
    async def case():
        h=await Harness.create();await h.call();h.native.reject=reject
        result=await h.call(own.METHOD)
        if reject in ((400,'FIRSTNAME_INVALID'),(400,'ABOUT_TOO_LONG')):refused(result,'server_refused')
        else:unknown(result)
        assert len(h.native.updates)==1
        await h.close()
    run(case())

@pytest.mark.parametrize('kind',['wrong_user','empty','bool','missing_first','contradiction','trailing','unknown_flags','post_bio','post_preserved','post_presence'])
def test_ack_and_complete_postread_are_not_request_echo_or_bio_ack(kind):
    async def case():
        h=await Harness.create();await h.call()
        def ack(value):
            if kind=='wrong_user':value.id=101
            elif kind=='empty':return tl.UserEmpty(100)
            elif kind=='bool':return struct.pack('<I',0x997275b5)
            elif kind=='missing_first':value.first_name=None
            elif kind=='contradiction':value.first_name='Contradiction'
            elif kind=='trailing':return bytes(value)+b'tail'
            elif kind=='unknown_flags':
                b=bytearray(bytes(value));struct.pack_into('<I',b,4,struct.unpack_from('<I',b,4)[0]|(1<<31));return bytes(b)
            return value
        h.native.ack_hook=ack
        if kind.startswith('post_'):
            def after(n):
                if kind=='post_bio':n.about='Foreign bio'
                elif kind=='post_preserved':n.own.last_name='Foreign surname'
                else:n.own.last_name=None
            h.native.after_update=after
        params={'account_id':h.account.id,'review':h.review_tuple,'first_name':'Changed','bio':'Updated bio'}
        unknown(await h.call(own.METHOD,params));assert len(h.native.updates)==1
        await h.close()
    run(case())

@pytest.mark.parametrize('method',[SELF,FULL,UPDATE])
def test_cancelled_original_raw_phase_retains_actual_lane_and_lock_until_receive(method):
    async def case():
        h=await Harness.create();await h.call();entered=asyncio.Event();release=asyncio.Event()
        async def hold(request):
            if type(request) is method and not entered.is_set():entered.set();await release.wait()
        h.native.before=hold;rid=await h.begin(own.METHOD);await entered.wait()
        _,ctx=h.conn._inflight[rid];ctx._cancel.set()
        await turns();assert h.account.id in h.plugin._chat_settings_pool['accounts'] and h.account.data['sync_lock'].locked()
        release.set();result=await h.wait(rid)
        if method is UPDATE:unknown(result)
        else:refused(result)
        assert not h.plugin._chat_settings_pool['accounts'] and not h.account.data['sync_lock'].locked()
        await h.close()
    run(case())

@pytest.mark.parametrize('kind',['read_id','proof','duplicate','alias','extra'])
def test_exact_raw_tuple_duplicate_and_alias_frames_cannot_select_new_proof(kind):
    async def case():
        h=await Harness.create();await h.call();p=h.intent(own.METHOD)
        if kind=='read_id':p['review']['read_id']+=1
        elif kind=='proof':p['review']['proof_id']='b'*64
        elif kind=='extra':p['repair']=True
        frame=encode_frame({'jsonrpc':'2.0','id':h.next_id,'method':own.METHOD,'params':p})
        if kind=='duplicate':frame=frame.replace(b'"review":',b'"review":null,"review":')
        elif kind=='alias':frame=frame.replace(('"read_id":'+str(p['review']['read_id'])).encode(),('"read_id":'+str(p['review']['read_id'])+'.0').encode())
        rid=await h.begin(own.METHOD,p,raw=frame);assert 'error' in await h.wait(rid) and not h.native.updates
        await h.close()
    run(case())

def test_shared_four_settings_jobs_and_combined64_proof_capacity_are_not_second_pools():
    async def case():
        h=await Harness.create();h.plugin._chat_settings_pool={'accounts':{'foreign-1','foreign-2','foreign-3','foreign-4'},'tasks':set()}
        result=await h.call();assert 'error' in result and not h.native.calls
        h.plugin._chat_settings_pool['accounts'].clear();await h.call()
        assert h.account.data['chat_settings_work'][own.FAMILY] is h.account.data['own_profile_authority']
        h.plugin._own_profile_receipts={str(i):{'status':'unknown','expires':None} for i in range(64)}
        result=await h.call();metadata=result['result']['profile']['ext']['telegram']['profile_update']
        assert metadata==own.unavailable_metadata() and group_member_invite.proof_count(h.plugin)==64
        await h.close()
    run(case())

@pytest.mark.parametrize('change',['capability','api','handler','wirepin','self_key','client','lock','account','params','supportABA'])
def test_original_account_sdk_and_support_identity_replacement_cannot_be_recaptured(change):
    async def case():
        h=await Harness.create();await h.call()
        original_client=h.account.data['client'];original_params=h.account.params;original_lock=h.account.data['sync_lock']
        if change=='capability':h.plugin.capabilities['profile.edit']=True
        elif change=='api':h.plugin.core_api_version=(1,11,0)
        elif change=='handler':h.plugin._handlers[own.METHOD]='own_profile'
        elif change=='wirepin':
            old=wire._SOURCES_VALID;wire._SOURCES_VALID=False
        elif change=='self_key':h.account.data['chat_settings_self_key']=(101,200)
        elif change=='client':h.account.data['client']=object()
        elif change=='lock':h.account.data['sync_lock']=asyncio.Lock()
        elif change=='account':h.plugin.accounts[h.account.id]=copy.copy(h.account)
        elif change=='params':h.account.params=replace(h.account.params)
        else:
            own.revoke(h.plugin,h.account.id)
        try:assert 'error' in await h.call(own.METHOD) and not h.native.updates
        finally:
            if change=='wirepin':wire._SOURCES_VALID=old
            if change=='account':h.plugin.accounts[h.account.id]=h.account
            h.account.data['client']=original_client;h.account.params=original_params;h.account.data['sync_lock']=original_lock
            await h.close()
    run(case())

@pytest.mark.parametrize('phase',['pre_self','pre_full','write','post_full','post_self'])
@pytest.mark.parametrize('loss',['caller','notification','deadline','eof'])
def test_each_original_phase_drains_before_every_sdk_final_result_or_error(phase,loss):
    async def case():
        h=await Harness.create();await h.call();entered=asyncio.Event();release=asyncio.Event();counts={SELF:0,FULL:0}
        async def hold(request):
            typ=type(request)
            if typ in counts:counts[typ]+=1
            selected=(phase=='pre_self' and typ is SELF and counts[typ]==1 or phase=='pre_full' and typ is FULL and counts[typ]==1 or phase=='write' and typ is UPDATE or phase=='post_full' and typ is FULL and counts[typ]==2 or phase=='post_self' and typ is SELF and counts[typ]==2)
            if selected:entered.set();await release.wait()
        h.native.before=hold;rid=await h.begin(own.METHOD);await entered.wait()
        caller,ctx=h.conn._inflight[rid];state=ctx._native_own_profile['job'];actual=state['task'];raw=h.sent_states[-1].future
        if loss=='caller':caller.cancel()
        elif loss=='notification':await h.conn._dispatch(encode_frame({'jsonrpc':'2.0','method':'$/cancelRequest','params':{'id':rid}}))
        elif loss=='deadline':state['deadline']=0;actual.cancel()
        else:h.conn._done_reading=True;caller.cancel()
        for _ in range(3):caller.cancel();await turns()
        assert not actual.done() and not raw.done() and not raw.cancelled() and rid not in h.responses
        assert h.account.data['sync_lock'].locked() and h.account.id in h.plugin._chat_settings_pool['accounts']
        assert h.account.data['own_profile_tasks']=={actual} and actual in h.plugin._chat_settings_pool['tasks']
        release.set();await asyncio.gather(caller,return_exceptions=True)
        if rid in h.responses:
            if phase in ('pre_self','pre_full'):refused(h.responses[rid])
            else:unknown(h.responses[rid])
        assert not h.plugin._chat_settings_pool['accounts'] and not h.account.data['sync_lock'].locked()
        await h.close()
    run(case())

@pytest.mark.parametrize('completion',['cancelled','local_result','local_exception'])
def test_lost_original_raw_completion_needs_real_process_or_original_transport_drain(completion):
    async def case():
        h=await Harness.create();await h.call();entered=asyncio.Event();release=asyncio.Event()
        async def hold(request):
            if type(request) is UPDATE:entered.set();await release.wait()
        h.native.before=hold;rid=await h.begin(own.METHOD);await entered.wait()
        original=h.conn._inflight[rid];saved=original[1]._native_own_profile;state=saved['job'];raw=h.sent_states[-1].future
        if completion=='cancelled':raw.cancel()
        elif completion=='local_result':raw.set_result(raw_transport.Received(object()))
        else:raw.set_exception(OSError('Synthetic local receive loss'))
        h.conn._done_reading=True;state['deadline']=0;original[0].cancel();await turns();release.set();await turns()
        assert h.conn._inflight[rid] is original and rid not in h.responses
        assert h.account.id in h.plugin._chat_settings_pool['accounts'] and h.account.data['sync_lock'].locked()
        if completion!='cancelled':
            for worker in h.transport_tasks:worker.cancel()
            await asyncio.gather(*h.transport_tasks,return_exceptions=True)
            await asyncio.gather(original[0],return_exceptions=True)
            assert not h.plugin._chat_settings_pool['accounts'] and not h.account.data['sync_lock'].locked()
        # A canceled original result channel ends only at this owned child exit.
    run(case())


def test_four_actual_original_jobs_use_shared_pool_and_do_not_release_on_caller_loss():
    async def case():
        from contact_hub_sdk import Account
        h=await Harness.create();entered=asyncio.Event();release=asyncio.Event();rids=[];accounts=[]
        for i in range(5):
            account=Account(h.plugin,replace(h.account.params,account_id='synthetic-own-'+str(i)))
            account.data={**h.account.data,'sync_lock':asyncio.Lock()};account.state='connected'
            account._accepted=True;account._accepted_ev.set();h.plugin.accounts[account.id]=account;accounts.append(account)
        async def hold(request):
            if type(request) is SELF:entered.set();await release.wait()
        h.native.before=hold
        for account in accounts[:4]:rids.append(await h.begin(own.READ,{'account_id':account.id}))
        await entered.wait();await turns()
        assert len(h.plugin._chat_settings_pool['accounts'])==4 and len(h.plugin._chat_settings_pool['tasks'])==4
        fifth=await h.call(own.READ,{'account_id':accounts[4].id});assert 'error' in fifth
        originals=[h.conn._inflight[rid] for rid in rids]
        for caller,ctx in originals:caller.cancel()
        await turns();assert len(h.plugin._chat_settings_pool['accounts'])==4
        release.set();await asyncio.gather(*(caller for caller,ctx in originals),return_exceptions=True)
        assert not h.plugin._chat_settings_pool['accounts'] and not h.plugin._chat_settings_pool['tasks']
        await h.close()
    run(case())


def test_successful_read_leaves_no_actual_job_charge_or_task_in_review_metadata():
    async def case():
        h=await Harness.create();await h.call();saved=h.account.data['own_profile_authority']
        assert 'job' not in saved and 'read_guard' not in saved
        assert set(saved['owner'])=={'identities','transport',*own._FACT_KEYS}
        assert not h.account.data['own_profile_tasks'] and not h.plugin._chat_settings_pool['tasks']
        assert not h.account.data['sync_lock'].locked()
        await h.close()
    run(case())


def test_original_self_and_full_names_must_agree_before_proof_or_mutation():
    async def case():
        h=await Harness.create()
        def different(value):value.users[0].first_name='Different original';return value
        h.native.full_hook=different
        assert 'error' in await h.call() and not h.native.updates
        assert h.account.data.get('own_profile_authority') is None
        await h.close()
    run(case())

@pytest.mark.parametrize('field,good,bad',[('first_name','🦊'*32,'🦊'*33),('last_name','🦊'*32,'🦊'*33),('bio','🦊'*35,'🦊'*36)])
def test_edit_bounds_count_utf16_code_units(field,good,bad):
    async def case():
        h=await Harness.create();await h.call()
        assert 'error' in await h.call(own.METHOD,{'account_id':h.account.id,'review':h.review_tuple,field:bad})
        await h.call()
        assert 'result' in await h.call(own.METHOD,{'account_id':h.account.id,'review':h.review_tuple,field:good})
        assert len(h.native.updates)==1
        await h.close()
    run(case())


def test_unmarked_local_error_waits_for_actual_original_cleanup_before_unknown_response():
    async def case():
        from telethon.errors import FirstNameInvalidError
        h=await Harness.create();await h.call();entered=asyncio.Event();release=asyncio.Event()
        async def unmarked(request):
            if type(request) is UPDATE:raise FirstNameInvalidError(request)
        async def cleanup():entered.set();await release.wait()
        h.native.before=unmarked;h.cleanup_hook=cleanup
        rid=await h.begin(own.METHOD);await entered.wait();caller,ctx=h.conn._inflight[rid]
        state=ctx._native_own_profile['job'];assert state['dispatched']
        caller.cancel();await turns()
        assert rid not in h.responses and h.account.data['sync_lock'].locked() and h.account.id in h.plugin._chat_settings_pool['accounts']
        release.set();await asyncio.gather(caller,return_exceptions=True)
        unknown(h.responses[rid]);assert all(worker.done() for worker in h.transport_tasks)
        assert not h.plugin._chat_settings_pool['accounts']
        await h.close()
    run(case())


def test_native_stop_and_repeated_cancellation_cannot_release_an_original_raw_wait():
    async def case():
        h=await Harness.create();await h.call();entered=asyncio.Event();release=asyncio.Event()
        async def hold(request):
            if type(request) is UPDATE:entered.set();await release.wait()
        h.native.before=hold;rid=await h.begin(own.METHOD);await entered.wait()
        caller,ctx=h.conn._inflight[rid];actual=ctx._native_own_profile['job']['task']
        # The real stop hook independently revokes the source and joins its real
        # Native drain even if the SDK stop caller is canceled more than once.
        stopping=asyncio.create_task(h.plugin.on_account_stop(h.account));await turns()
        for _ in range(3):stopping.cancel();caller.cancel();await turns()
        assert not stopping.done() and not actual.done() and rid not in h.responses
        assert h.account.data['sync_lock'].locked() and h.account.id in h.plugin._chat_settings_pool['accounts']
        release.set();await asyncio.gather(stopping,caller,return_exceptions=True)
        unknown(h.responses[rid]);assert not h.plugin._chat_settings_pool['accounts']
        await h.close()
    run(case())
