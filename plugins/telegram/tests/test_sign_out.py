"""ADR0077 genuine offline Native completion regressions; Actions execution only."""
import asyncio
import copy
import json
import struct
from dataclasses import replace
from pathlib import Path
from types import SimpleNamespace

import pytest
from contact_hub_sdk import errors as rpc
from telethon import types as tl
from native_case import run
from sign_out_native import Harness, SELF, LOGOUT
from telegram_plugin import sign_out as own, sign_out_wire as wire, session
from telegram_plugin import group_member_invite as proofs

async def read(h):
    value=await h.call()
    assert 'result' in value,h.preview_diagnostic(value)
    assert value['result']['can_sign_out'] is True,value
    assert set(value['result'])=={'version','can_sign_out','self','proof_id','read_id'}
    return value

@pytest.mark.parametrize('token',[None,b'',b'temporary-login-token',b'x'*4096])
def test_original_start_self_logout_close_exact_cleanup_and_auth_required_before_final_ack(token):
    async def case():
        h=await Harness.create();h.native.logout_body=bytes(tl.auth.LoggedOut(future_auth_token=token))
        before=copy.deepcopy(h.settings);view=await read(h)
        assert view['result']['self']=={'user_id':'100','display_name':'Creator'}
        metadata=h.account.data['sign_out_authority']['owner']
        assert metadata['runtime']==('api_hash',)
        assert all(type(metadata[key]) is bytes and len(metadata[key])==32
            for key in ('settings','runtime_values','secrets'))
        assert [type(r) for r in h.native.calls]==[SELF]
        main=h.state/'telegram.session';assert main.is_file()
        original=h.account.data['sign_out_session_owner'];observed=original.snapshot()
        result=await h.call(own.METHOD)
        assert result=={'jsonrpc':'2.0','id':h.final_id,'result':{'sign_out':{'version':1,**h.review_tuple}}}
        assert [type(r) for r in h.native.calls]==[SELF,SELF,LOGOUT]
        assert len(h.native.logouts)==1 and bytes(h.native.logouts[0])==bytes.fromhex('19ba723e')
        assert not main.exists() and not h.secrets and h.settings==before
        assert h.client.session._conn is None and h.sender._user_connected is False
        assert h.sender._disconnected is h.original_disconnected
        assert h.original_disconnected.done() and not h.original_disconnected.cancelled()
        assert h.original_disconnected.result() is None
        assert all(task.done() for task in h.transport_tasks)
        assert [p['key'] for p in h.callbacks]==['api_hash']
        status=[i for i,f in enumerate(h.frames) if f.get('method')=='status' and f.get('params',{}).get('state')=='auth_required']
        final=[i for i,f in enumerate(h.frames) if f.get('id')==h.final_id and 'result' in f]
        assert len(status)==len(final)==1 and status[0]<final[0]
        assert h.account.state=='auth_required' and not h.plugin._chat_settings_pool['accounts']
        assert h.account.data['sign_out_retiring']['released'] is True
        assert all(not (h.state/name).exists() for name in ('telegram.session-journal','telegram.session-wal','telegram.session-shm'))
        # Initialize declares the discard policy. Only that declared capability
        # may name the field; no optional token enters any application frame.
        frames=[frame for frame in h.frames if frame.get('id')!=6]
        assert 'future_auth_token' not in json.dumps(frames)
        if token:
            assert token.decode('ascii') not in json.dumps(h.frames)
        assert original is h.account.data['sign_out_session_owner'] and observed.main[1]>0
        await h.close()
    run(case())

@pytest.mark.parametrize('runtime',[
    {},
    {'api_hash':'a'*32},
    {'api_hash':'a'*32,'proxy_username':'synthetic-user'},
    {'api_hash':'a'*32,'proxy_password':'synthetic-pass'},
    {'api_hash':'a'*32,'proxy_username':'synthetic-user','proxy_password':'synthetic-pass'},
])
def test_original_runtime_key_subset_deleted_while_core_settings_and_unrelated_files_remain(runtime):
    async def case():
        h=await Harness.create(runtime=runtime);sentinel=h.state/'unrelated.cache';sentinel.write_bytes(b'preserve')
        settings=copy.deepcopy(h.account.params.settings)
        assert h.client.api_hash==settings['api_hash'] and h.account.params.secrets==runtime
        await read(h)
        assert 'result' in await h.call(own.METHOD)
        assert {p['key'] for p in h.callbacks}==set(runtime)
        assert not h.secrets and sentinel.read_bytes()==b'preserve'
        assert h.account.params.settings==settings and h.settings['api_hash']=='b'*32
        await h.close()
    run(case())

@pytest.mark.parametrize('body',[
    bytes.fromhex('5f83a2c302000000'),  # unknown flag
    bytes.fromhex('5f83a2c300000000')+b'trailing',
    bytes.fromhex('b5757299'),
    bytes.fromhex('5f83a2c301000000')+b'\xff\0\0\0',
    bytes.fromhex('5f83a2c301000000')+b'\xfe\x01\x10\0'+b'x'*4097+b'\0'*3,
])
def test_malformed_or_foreign_loggedout_never_authorizes_file_key_or_auth_cleanup(body):
    async def case():
        h=await Harness.create();await read(h);h.native.logout_body=body
        result=await h.call(own.METHOD)
        assert result['error']['data']['outcome']=='unknown' and result['error']['data']['retry_safe'] is False
        assert len(h.native.logouts)==1 and (h.state/'telegram.session').exists()
        assert h.secrets==h.runtime and not h.callbacks
        assert not any(m=='status' and p.get('state')=='auth_required' for m,p in h.events)
        assert h.sender._user_connected is False
        await h.close()
    run(case())

@pytest.mark.parametrize('error',[(400,'AUTH_KEY_UNREGISTERED'),(500,'INTERNAL'),(401,'SESSION_REVOKED')])
def test_genuine_received_rpc_errors_drain_but_do_not_infer_logout_or_cleanup(error):
    async def case():
        h=await Harness.create();await read(h);h.native.reject=error
        result=await h.call(own.METHOD)
        assert result['error']['data']['outcome']=='unknown'
        assert len(h.native.logouts)==1 and (h.state/'telegram.session').exists()
        assert not h.callbacks and h.secrets==h.runtime
        assert h.sender._user_connected is False and h.client.session._conn is None
        await h.close()
    run(case())

@pytest.mark.parametrize('defect',['unknown_key','unknown_session','sidecar'])
def test_preview_fails_closed_for_unsupported_cleanup_inventory_without_a_proof(defect):
    async def case():
        h=await Harness.create()
        if defect=='unknown_key':h.account.params.secrets['older_unknown_runtime']='not-a-grant'
        elif defect=='unknown_session':h.account.data['sign_out_session_owner']=None
        else:(h.state/'telegram.session-wal').write_bytes(b'foreign')
        result=await h.call()
        assert 'error' in result or result['result']=={'version':1,'can_sign_out':False,'self':None,'proof_id':None,'read_id':None}
        assert not h.native.logouts and not h.callbacks and (h.state/'telegram.session').exists()
        if defect=='sidecar':(h.state/'telegram.session-wal').unlink()
        await h.close()
    run(case())

@pytest.mark.parametrize('change',['self','session_inode','runtime','settings','generation'])
def test_original_preflight_owner_changes_never_adopt_equal_replacement_or_dispatch_logout(change):
    async def case():
        h=await Harness.create();await read(h)
        if change=='self':h.native.self_hook=lambda row:tl.User(101,access_hash=1,first_name='Other',is_self=True)
        elif change=='session_inode':
            main=h.state/'telegram.session';main.rename(h.state/'original-kept');main.write_bytes(b'foreign')
        elif change=='runtime':h.account.params.secrets['api_hash']='c'*32
        elif change=='settings':h.account.settings['api_id']=12346
        else:h.account.data['sign_out_generation']+=1
        result=await h.call(own.METHOD)
        assert 'error' in result and not h.native.logouts and not h.callbacks
        assert h.secrets==h.runtime
        await h.close()
    run(case())

def test_actual_final_writer_keeps_original_namespace_and_shared_slot_until_publication():
    async def case():
        h=await Harness.create();await read(h);h.final_gate=asyncio.Event()
        rid=await h.begin(own.METHOD);await h.final_entered.wait()
        assert rid not in h.responses and h.account.id in h.plugin._chat_settings_pool['accounts']
        assert h.account.data['sign_out_retiring']['cleanup_lease'].completed is True
        assert not (h.state/'telegram.session').exists()
        with pytest.raises(rpc.Unavailable):session.session_path(h.state)
        h.final_gate.set();assert 'result' in await h.wait(rid)
        assert not h.plugin._chat_settings_pool['accounts']
        await h.close()
    run(case())

def test_received_remote_ack_with_failed_runtime_callback_is_combined_unknown_without_remote_retry():
    async def case():
        h=await Harness.create();await read(h);h.callback_error=True
        result=await h.call(own.METHOD)
        assert result['error']['data']['outcome']=='unknown'
        assert len(h.native.logouts)==1 and not (h.state/'telegram.session').exists()
        assert h.secrets==h.runtime and len(h.callbacks)==1
        assert not any(m=='status' and p.get('state')=='auth_required' for m,p in h.events)
        assert 'error' in await h.call(own.METHOD)
        assert len(h.native.logouts)==1
        await h.close()
    run(case())

@pytest.mark.parametrize('method',['folders.list','folders.rename','profile.get','contacts.info'])
def test_direct_legacy_admission_before_failed_readiness_permanently_revokes_original_signout(method):
    async def case():
        h=await Harness.create();await read(h);tuple_=copy.deepcopy(h.review_tuple);saved=h.account.data['sign_out_authority']
        h.account.state='auth_required'
        with pytest.raises(rpc.PluginError):await getattr(h.plugin,h.plugin._handlers[method])(h.account,SimpleNamespace(account_id=h.account.id))
        h.account.state='connected'
        assert not saved['valid']
        assert 'error' in await h.call(own.METHOD,{'account_id':h.account.id,'review':tuple_})
        assert not h.native.logouts and not h.callbacks
        await h.close()
    run(case())

@pytest.mark.parametrize('replacement',['missing_data','foreign_data','removed'])
@pytest.mark.parametrize('held',[False,True])
def test_direct_foreign_account_refusal_fences_original_issued_and_working_read_after_restoration(replacement,held):
    async def case():
        h=await Harness.create();account=h.account;boundary=h.plugin._sign_out_boundary
        entered,release=asyncio.Event(),asyncio.Event()
        if held:
            async def hold(request):
                if type(request) is SELF:entered.set();await release.wait()
            h.native.before=hold
            rid=await h.begin();await entered.wait();saved=boundary.reads[rid]
            job=saved['job'];task=job['task'];generation=account.data['sign_out_generation']
            assert saved['valid'] and saved['working'] and not task.done()
        else:
            await read(h);tuple_=copy.deepcopy(h.review_tuple)
            saved=account.data['sign_out_authority'];rid=saved['read_id']
            generation=account.data['sign_out_generation']
            assert saved['valid'] and saved['published'] and boundary.reads[rid] is saved
        if replacement=='removed':h.plugin.accounts.pop(account.id)
        elif replacement=='missing_data':h.plugin.accounts[account.id]=SimpleNamespace(id=account.id)
        else:h.plugin.accounts[account.id]=SimpleNamespace(id=account.id,data={})
        try:
            with pytest.raises(rpc.PluginError):
                await h.plugin.terminate_session(account,SimpleNamespace(account_id=account.id,session_id='123'))
            assert not saved['valid'] and account.data['sign_out_generation']>generation
            assert account.data.get('sign_out_authority') is not saved
            assert [type(r) for r in h.native.calls]==[SELF]
            assert not h.native.logouts and not h.callbacks
            if held:
                # Revocation does not release or replace the actual original job.
                assert boundary.reads[rid] is saved and saved['job'] is job and job['task'] is task
                assert not task.done() and account.id in h.plugin._chat_settings_pool['accounts']
        finally:
            h.plugin.accounts[account.id]=account
            release.set()
        if held:
            assert 'error' in await h.wait(rid)
            assert saved.get('published') is not True
        else:
            assert 'error' in await h.call(own.METHOD,{'account_id':account.id,'review':tuple_})
        assert not saved['valid'] and account.data.get('sign_out_authority') is not saved
        assert [type(r) for r in h.native.calls]==[SELF]
        assert not h.native.logouts and not h.callbacks
        await h.close()
    run(case())

def test_retiring_original_transport_keeps_other_admissions_out_but_finishes_owned_cleanup_after_caller_loss():
    async def case():
        h=await Harness.create();await read(h);entered,release=asyncio.Event(),asyncio.Event()
        async def hold(request):
            if type(request) is LOGOUT:entered.set();await release.wait()
        h.native.before=hold;rid=await h.begin(own.METHOD);await entered.wait()
        assert h.account.state=='unavailable' and h.account.data['sign_out_retiring']['retiring']
        with pytest.raises(rpc.Unavailable):h.plugin.ready(h.account)
        ctx=h.conn._inflight[rid][1];ctx._cancel.set();release.set()
        result=await h.wait(rid)
        assert len(h.native.logouts)==1 and not (h.state/'telegram.session').exists()
        assert not h.secrets and h.client.session._conn is None
        assert 'result' in result or result['error']['data']['outcome']=='unknown'
        await h.close()
    run(case())

def test_new_family_shares_original_ledger_and_generic_unreviewed_native_signout_refuses():
    async def case():
        h=await Harness.create();await read(h)
        assert len(proofs.FAMILIES)==17 and proofs.FAMILIES[-1]==own.FAMILY and proofs.proof_count(h.plugin)==1
        assert 'error' in await h.call(own.METHOD,{'account_id':h.account.id})
        assert not h.native.logouts and not h.callbacks
        await h.close()
    run(case())

@pytest.mark.parametrize('completion',['error','unmarked','cancelled'])
def test_local_completion_or_eof_cannot_authorize_cleanup_or_release_original_workers(completion):
    async def case():
        from telegram_plugin import raw_transport
        h=await Harness.create();await read(h);entered,release=asyncio.Event(),asyncio.Event()
        async def hold(request):
            if type(request) is LOGOUT:entered.set();await release.wait()
        h.native.before=hold;rid=await h.begin(own.METHOD);await entered.wait()
        original=h.conn._inflight[rid];future=h.sent_states[-1].future
        if completion=='error':future.set_exception(OSError('Synthetic local receive loss'))
        elif completion=='unmarked':future.set_result(raw_transport.Received(wire.LOGGED_OUT))
        else:future.cancel()
        h.conn._done_reading=True;original[0].cancel();release.set()
        for _ in range(8):await asyncio.sleep(0)
        assert h.conn._inflight[rid] is original and rid not in h.responses
        assert h.account.id in h.plugin._chat_settings_pool['accounts']
        assert h.account.data['sync_lock'].locked() and (h.state/'telegram.session').exists()
        assert not h.callbacks and h.secrets==h.runtime
        if completion=='cancelled':
            # Lost original completion remains owned until this isolated native
            # case's actual process exit, regardless of substituted values/EOF.
            return
        for worker in h.transport_tasks:worker.cancel()
        await asyncio.gather(*h.transport_tasks,return_exceptions=True)
        await asyncio.gather(original[0],return_exceptions=True)
        assert not h.plugin._chat_settings_pool['accounts'] and not h.account.data['sync_lock'].locked()
        assert (h.state/'telegram.session').exists() and not h.callbacks
        await h.close()
    run(case())

def test_existing_actual_account_job_refuses_retirement_without_canceling_or_queueing_it():
    async def case():
        h=await Harness.create();await read(h);entered,release=asyncio.Event(),asyncio.Event()
        async def ordinary_job():entered.set();await release.wait()
        task=h.account.spawn(ordinary_job());await entered.wait()
        result=await h.call(own.METHOD)
        assert 'error' in result and not h.native.logouts and not h.callbacks
        assert not task.done() and not task.cancelling() and h.account.state=='connected'
        assert 'sign_out_retiring' not in h.account.data
        release.set();await task;await h.close()
    run(case())

def test_sidecar_appearing_after_original_logout_is_preserved_and_prevents_combined_ack():
    async def case():
        h=await Harness.create();await read(h);sidecar=h.state/'telegram.session-shm'
        h.native.after_round=lambda _:sidecar.write_bytes(b'foreign sidecar')
        result=await h.call(own.METHOD)
        assert result['error']['data']['outcome']=='unknown' and len(h.native.logouts)==1
        assert sidecar.read_bytes()==b'foreign sidecar' and (h.state/'telegram.session').exists()
        assert not h.callbacks and h.secrets==h.runtime
        assert not any(m=='status' and p.get('state')=='auth_required' for m,p in h.events)
        sidecar.unlink();await h.close()
    run(case())

def test_original_stop_after_readable_final_bytes_joins_actual_sdk_writer_and_namespace_release():
    async def case():
        h=await Harness.create();await read(h);h.final_gate=asyncio.Event()
        final=await h.begin(own.METHOD);await h.final_entered.wait()
        state=h.account.data['sign_out_retiring'];original=h.conn._inflight[final]
        assert any(frame.get('id')==final and 'result' in frame for frame in h.frames)
        assert final not in h.responses and state['positive_response'] is True
        assert state['sdk_task'] is original[0] and not original[0].done()
        stop_id=h.next_id
        dispatch=asyncio.create_task(h.begin('account.stop',{'account_id':h.account.id}))
        for _ in range(8):await asyncio.sleep(0)
        assert state['stop_claimed']==stop_id and not dispatch.done()
        assert stop_id not in h.responses and h.plugin.accounts[h.account.id] is h.account
        assert not h.account._stopped and state['cleanup_lease'].completed
        assert not state.get('released') and h.account.id in h.plugin._chat_settings_pool['accounts']
        h.final_gate.set();assert 'result' in await h.wait(final)
        assert await dispatch==stop_id
        assert (await h.wait(stop_id))['result']=={}
        assert original[0].done() and final not in h.conn._inflight
        assert state['released'] and state.get('cleanup_lease') is None
        assert not h.plugin._chat_settings_pool['accounts'] and h.account._stopped
        assert h.account.id not in h.plugin.accounts and len(h.native.logouts)==1
        assert not (h.state/'telegram.session').exists() and not h.secrets
        await h.close()
    run(case())

def test_generic_stop_fields_cannot_mint_original_teardown_continuation():
    async def case():
        h=await Harness.create();await read(h)
        assert 'result' in await h.call(own.METHOD)
        state=h.account.data['sign_out_retiring']
        refused=await h.call('account.stop',{'account_id':h.account.id,'review':copy.deepcopy(h.review_tuple)})
        assert 'error' in refused and state.get('stop_claimed') is None
        assert not h.account._stopped and h.plugin.accounts[h.account.id] is h.account
        assert 'result' in await h.call('account.stop',{'account_id':h.account.id})
        assert h.account._stopped and len(h.native.logouts)==1
        await h.close()
    run(case())
