"""Original sign-out admission, actual cleanup and response publication fence."""
import asyncio
import json
from dataclasses import asdict
from time import monotonic
from contact_hub_sdk import errors as rpc
from contact_hub_sdk import sign_out as contract
from contact_hub_sdk.transport import Connection, encode_frame
from . import sign_out as own, raw_transport
from .clear_history_boundary import candidates, account_scope
from .group_create_wire import closed_json


class Boundary:
    def __init__(self, conn, plugin):
        self.conn, self.plugin, self.original = conn, plugin, conn._dispatch
        self.dispatch = self.receive
        self.reads, self.parents = {}, {}
        conn._dispatch = self.dispatch
        self.implementations = tuple((name, getattr(type(self),name), getattr(type(self),name).__code__)
            for name in ('receive','publish_frame','release','collide','live','retire_stop','stop_current'))
        clear = plugin._clear_boundary
        self.clear = clear
        self.clear_implementations = tuple((name, getattr(type(clear),name), getattr(type(clear),name).__code__)
            for name in ('publish_frame','publish_unpinned','live'))
        self.bridge = (clear.write_dispatch,clear.writer,plugin._profile_photo_boundary.write_dispatch)

    def live(self):
        clear = getattr(self.plugin, '_clear_boundary', None)
        return (type(self.conn) is Connection and raw_transport.contains_dispatch(self.conn,self.dispatch)
            and clear is self.clear and clear is not None and clear.live()
            and self.conn._write is self.bridge[0] and clear.write_dispatch is self.bridge[0]
            and clear.writer is self.bridge[1] and clear.writer is self.bridge[2]
            and self.plugin._profile_photo_boundary.write_dispatch is self.bridge[2]
            and all(getattr(type(self),name) is fn and fn.__code__ is code for name,fn,code in self.implementations)
            and all(getattr(type(clear),name) is fn and fn.__code__ is code for name,fn,code in self.clear_implementations)
            and not self.conn.closed and not self.conn._done_reading)

    def collide(self, fields):
        collided = False
        for rid in candidates(fields,"id"):
            if type(rid) is str and rid.isascii() and rid.isdecimal() and len(rid)<=19:
                rid = int(rid)
            if type(rid) not in (int,float,bool): continue
            saved, state = self.reads.get(rid), self.parents.get(rid)
            if saved is not None:
                collided = True; own.expire(saved)
                for key in ("read_ctx","parent"):
                    ctx = saved.get(key)
                    if ctx is not None: ctx._cancel.set()
            if state is not None:
                collided = True; state["cancelled"] = True
                own.expire(state["admission"])
                ctx = state["admission"].get("parent")
                if ctx is not None: ctx._cancel.set()
        return collided

    def stop_current(self,state,origin):
        account,params,data,generation,task,parent=origin
        return (self.live() and own.supported(self.plugin)
            and self.plugin.accounts.get(state['account_id']) is account
            and account.plugin is self.plugin and account.params is params and account.data is data
            and account.running is True and account.state=='auth_required'
            and data.get('sign_out_retiring') is state
            and data.get('sign_out_generation')==generation
            and state.get('sdk_task') is task and state['admission'].get('parent') is parent
            and parent.conn is self.conn and parent.id==state['id'] and parent.method==own.METHOD
            and state.get('positive_response') is True and state.get('completion') is True
            and state.get('success') is True and state.get('settled') is True)

    async def retire_stop(self,line,state):
        """Join the actual original SDK final writer, never its readable bytes.

        The peer's ordinary stop DTO selects no logout or cleanup authority.
        Only this original completed final's publication continuation permits
        teardown; the exact SDK task and namespace release prove settlement.
        """
        rid=None
        try:
            value=closed_json(line.decode())
            if type(value) is dict and type(value.get('id')) is int and 0<value['id']<2**63:
                rid=value['id']
            if (type(value) is not dict or set(value)!={'jsonrpc','id','method','params'}
                    or value['jsonrpc']!='2.0' or value['method']!='account.stop'
                    or type(value['id']) is not int or not 0<value['id']<2**63
                    or type(value['params']) is not dict
                    or value['params']!={'account_id':state['account_id']}):raise ValueError()
            origin=state.get('stop_origin')
            if (type(origin) is not tuple or not self.stop_current(state,origin)
                    or state.get('stop_claimed') is not None
                    or rid in self.conn._inflight or rid in self.parents or rid in self.reads
                    or origin[4] is asyncio.current_task()):raise ValueError()
            state['stop_claimed']=rid
            # A fully readable response can precede writer drain. Wait the exact
            # serve Task, including its response finally and after-response hooks.
            await raw_transport.settle(asyncio.gather(origin[4],return_exceptions=True),{'cancelled':False})
            if (not self.stop_current(state,origin) or not origin[4].done()
                    or not state.get('released') or state.get('release_failed')
                    or state.get('cleanup_lease') is not None):raise ValueError()
            await self.original(line)
            entry=self.conn._inflight.get(rid)
            if entry is not None:
                entry[1]._native_sign_out_stop=state
        except (ValueError,UnicodeError,TypeError,KeyError,rpc.PluginError):
            await self.conn._respond(rid,error=rpc.Unavailable('Original sign-out teardown unavailable.'))

    def release(self,state):
        if state.get("released"):return
        task = state.get("task")
        if task is not None and not task.done(): return
        lease=state.get("cleanup_lease")
        if lease is not None:
            try:lease.close()
            except BaseException:
                state["release_failed"]=True
                return  # Keep original gate/allocation until owned process drain.
            state.pop("cleanup_lease",None)
        state["released"] = True
        state.pop("transport_owner",None)
        self.parents.pop(state["id"],None)
        self.plugin._chat_settings_pool["accounts"].discard(state["account_id"])
        saved = state["admission"]
        saved["working"]=False
        if state["final"]:
            # Keep safe original tuple lineage for pending/unknown receipt collision
            # detection, but no TL snapshot or lock/task reference for human waiting.
            saved["valid"] = False
            saved.pop("snapshot",None); saved.pop("owner",None); saved.pop("read_guard",None)
            saved.pop("job",None); saved.pop("final_params",None)
            parent = saved.get("parent")
            if parent is not None: parent.raw_params = {"account_id":state["account_id"]}
            state.pop("guard",None); state.pop("task",None); state.pop("sign_out_owner",None); state.pop("base_state",None)
            if not saved.get("receipt"):own.expire(saved)
        else:
            # Completed read work is not retained while the person reviews.
            # Only original identity/observation metadata remains authoritative.
            saved.pop("job",None); saved.pop("read_guard",None)
            own.freeze_read_owner(saved)
            state.pop("guard",None); state.pop("task",None); state.pop("sign_out_owner",None); state.pop("base_state",None)
            if saved.get("published") is not True: own.expire(saved)

    async def publish_frame(self,frame,writer):
        msg = json.loads(frame); rid = msg.get("id")
        state = self.parents.get(rid) if type(rid) is int else None
        if state is not None:
            task = state.get("task")
            if task is not None and not task.done():
                state["cancelled"] = True
                try: await raw_transport.settle(task,state)
                except BaseException:
                    if not task.done(): raise
            saved = state["admission"]; guard = state.get("guard")
            if "result" in msg:
                try:
                    if guard is None or not state["settled"] or not state["success"]: raise ValueError()
                    guard.check()
                    if state["final"]:
                        if state.get("completion") is not True:raise ValueError()
                        contract.decode_matching_profile_response(frame.decode(),rid,saved["final_params"]["review"])
                        state['stop_origin']=(saved['account'],guard.owner['params'],guard.owner['data'],
                            guard.owner['generation'],state['sdk_task'],saved['parent'])
                        state['positive_response']=True
                    else:
                        metadata = contract.decode_read_response(frame.decode(),rid)
                        if metadata is not None and metadata.can_sign_out:
                            if (metadata.proof_id != saved["proof_id"] or metadata.read_id != saved["read_id"]
                                    or not saved["valid"] or saved["expires"]<=monotonic()): raise ValueError()
                            snapshot=saved.get('snapshot')
                            if snapshot is None or asdict(metadata.self)!={"user_id":str(snapshot.self_facts[0]),"display_name":snapshot.label}:raise ValueError()
                            saved["published"] = True
                except (ValueError,KeyError,TypeError,rpc.PluginError):
                    own.expire(saved)
                    msg = {"jsonrpc":"2.0","id":rid,"error":(own.unknown() if state["final"] else rpc.Unavailable()).to_wire()}
                    frame = encode_frame(msg)
            elif state["final"]:
                msg={"jsonrpc":"2.0","id":rid,"error":own.unknown().to_wire()};frame=encode_frame(msg)
        try:
            await writer(frame)
        except BaseException:
            if state is not None and state["final"] and saved.get("receipt") is not None:
                saved["receipt"].update(status="unknown",expires=None)
            raise
        else:
            if state is not None and state["final"] and saved.get("receipt") is not None:
                acknowledged="result" in msg
                saved["receipt"].update(status="acknowledged" if acknowledged else "unknown",
                    expires=monotonic()+60 if acknowledged else None)
        finally:
            if state is not None: self.release(state)

    async def receive(self,line):
        started = monotonic(); spans = line.decode("utf-8",errors="surrogateescape").rstrip("\r\n")
        fields = raw_transport.request_fields(spans); methods=candidates(fields,"method")
        getter, final = own.READ in methods, own.METHOD in methods
        from .chat_flags import AUTHORITY_METHODS
        sibling = any(type(m) is str and m not in (own.READ,own.METHOD,"ping","$/cancelRequest") for m in methods)
        aid = account_scope(self.plugin,fields,spans); account=self.plugin.accounts.get(aid) if aid is not None else None
        retiring=None if account is None else account.data.get('sign_out_retiring')
        if 'account.stop' in methods and retiring is not None and retiring.get('positive_response'):
            return await self.retire_stop(line,retiring)
        collided=raw_transport.scan_collisions(self.conn,fields)
        if getter or sibling and not final: own.revoke(self.plugin,aid)
        if getter:
            if account is not None:
                account.data.pop("folder_read_work",None)
            from . import clear_history, own_profile_update, chat_leave, pinned_order, folder_rules
            from .group_join_boundary import revoke
            clear_history.revoke(self.plugin,aid)
            own_profile_update.revoke(self.plugin,aid)
            chat_leave.revoke(self.plugin,aid)
            pinned_order.revoke(self.plugin,aid)
            folder_rules.revoke(self.plugin,aid)
            revoke(self.plugin,aid,siblings=True)
        if collided:return
        retiring=None if account is None else account.data.get("sign_out_retiring")
        if retiring is not None and not retiring.get("released"):
            ids=candidates(fields,"id");rid=ids[-1] if ids and type(ids[-1]) in (int,str) else None
            if any(type(m) is str for m in methods):
                await self.conn._respond(rid,error=rpc.Unavailable("This account is retiring."));return
        if not getter and not final: return await self.original(line)
        ids=candidates(fields,"id");rid=ids[-1] if ids and type(ids[-1]) is int and 0<ids[-1]<2**63 else None
        saved=None
        # Original monotonic admission is fixed before typed decoding/capability
        # validation. Even a provisional read consumes the shared64 ledger.
        if getter and not final and account is not None:
            saved=own.admit(self.plugin,account,started)
        try:
            msg=contract.decode_profile_request(line.decode()) if final else contract.decode_read_request(line.decode())
            if account is None or msg["params"]["account_id"]!=aid or not own.supported(self.plugin): raise ValueError()
            if final:
                saved=own.consume(self.plugin,account,msg["params"])
                account.data.pop("folder_read_work",None)
                from . import clear_history, own_profile_update, chat_leave, pinned_order, folder_rules
                from .group_join_boundary import revoke
                clear_history.revoke(self.plugin,aid)
                own_profile_update.revoke(self.plugin,aid)
                chat_leave.revoke(self.plugin,aid)
                pinned_order.revoke(self.plugin,aid)
                folder_rules.revoke(self.plugin,aid)
                revoke(self.plugin,aid,siblings=True)
                own.revoke(self.plugin,aid,preserve=saved)
                saved.update(final_params=msg["params"])
                own.proofs.revoke_proofs(account.data.get("chat_settings_work"))
            else:
                # These are metadata-only siblings, never a transport owner.
                from .group_member_invite import revoke_proofs
                revoke_proofs(account.data.get("chat_settings_work"))
                saved.update(raw_params=msg["params"],read_id=rid)
                if own.proofs.proof_count(self.plugin)>64:
                    raise rpc.Unavailable("The original proof ledger is full.")
            pool=getattr(self.plugin,"_chat_settings_pool",None)
            if pool is None: pool=self.plugin._chat_settings_pool={"accounts":set(),"tasks":set()}
            if account.id in pool["accounts"] or len(pool["accounts"])>=4: raise rpc.Unavailable()
        except (ValueError,UnicodeError,RecursionError,TypeError,KeyError,rpc.PluginError) as error:
            if saved is not None: own.expire(saved)
            own.revoke(self.plugin,aid)
            if final:
                from . import clear_history, own_profile_update, chat_leave, pinned_order, folder_rules
                from .group_join_boundary import revoke
                clear_history.revoke(self.plugin,aid)
                own_profile_update.revoke(self.plugin,aid)
                chat_leave.revoke(self.plugin,aid)
                pinned_order.revoke(self.plugin,aid)
                folder_rules.revoke(self.plugin,aid)
                revoke(self.plugin,aid,siblings=True)
            await self.conn._respond(rid,error=error if isinstance(error,rpc.PluginError) else rpc.InvalidParams("Invalid original sign-out review."))
            return
        pool["accounts"].add(account.id)
        state={"id":rid,"account_id":account.id,"admission":saved,"final":final,
            "started":started,"deadline":min(saved["expires"],started+60),"cancelled":False,
            "dispatched":False,"success":False,"settled":False}
        saved["job"]=state
        try:
            await self.original(line)
            entry=self.conn._inflight.get(rid)
            if entry is None:return
            ctx=entry[1]
            if ctx.conn is not self.conn or ctx.method != msg["method"] or ctx.raw_params != msg["params"]:return
            saved["parent"]=ctx
            if final:state['sdk_task']=entry[0]
            if not final:
                saved["read_ctx"]=ctx;saved["original_read_ctx"]=ctx;saved["read_raw_object"]=ctx.raw_params;self.reads[rid]=saved
            ctx._native_sign_out=saved;self.parents[rid]=state
            async def finished(): self.release(state)
            ctx.after_response(finished)
        finally:
            if self.parents.get(rid) is not state:
                pool["accounts"].discard(account.id)
                own.expire(saved)
