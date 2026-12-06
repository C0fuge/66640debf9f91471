"""Original folder-rules admission and actual-work publication fence."""
import json
from dataclasses import asdict
from time import monotonic
from contact_hub_sdk import errors as rpc
from contact_hub_sdk import folder_rules as contract
from contact_hub_sdk.transport import Connection, encode_frame
from . import folder_rules as own, raw_transport
from .clear_history_boundary import candidates, account_scope
from .group_create_wire import closed_json


class Boundary:
    def __init__(self, conn, plugin):
        self.conn, self.plugin, self.original = conn, plugin, conn._dispatch
        self.dispatch = self.receive
        self.reads, self.parents = {}, {}
        conn._dispatch = self.dispatch
        self.implementations = tuple((name, getattr(type(self),name), getattr(type(self),name).__code__)
            for name in ('receive','publish_frame','release','collide','live'))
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

    def release(self,state):
        if state.get("released"):return
        task = state.get("task")
        if task is not None and not task.done(): return
        state["released"] = True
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
            state.pop("guard",None); state.pop("task",None); state.pop("folder_rules_owner",None); state.pop("base_state",None)
            if not saved.get("receipt"):own.expire(saved)
        else:
            # Completed read work is not retained while the person reviews.
            # Only original identity/observation metadata remains authoritative.
            saved.pop("job",None); saved.pop("read_guard",None)
            own.freeze_read_owner(saved)
            state.pop("guard",None); state.pop("task",None); state.pop("folder_rules_owner",None); state.pop("base_state",None)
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
                        contract.decode_matching_profile_response(frame.decode(),rid,saved["final_params"]["review"])
                    else:
                        metadata = contract.decode_read_response(frame.decode(),rid)
                        if metadata is not None and metadata.can_edit:
                            if (metadata.proof_id != saved["proof_id"] or metadata.read_id != saved["read_id"]
                                    or not saved["valid"] or saved["expires"]<=monotonic()): raise ValueError()
                            snapshot=saved.get('snapshot')
                            if snapshot is None or asdict(metadata.folder)!={'folder_id':snapshot.folder_id,
                                    'title':snapshot.title,'rules':own.rules_value(snapshot),
                                    'reference_counts':dict(snapshot.counts)}:raise ValueError()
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
        sibling = any(type(m) is str and (m in (own.SIBLINGS | AUTHORITY_METHODS) or m.startswith(("group.","members."))) for m in methods)
        aid = account_scope(self.plugin,fields,spans); account=self.plugin.accounts.get(aid) if aid is not None else None
        collided=raw_transport.scan_collisions(self.conn,fields)
        if getter or sibling and not final: own.revoke(self.plugin,aid)
        if getter:
            if account is not None:
                account.data.pop("folder_read_work",None)
            from . import clear_history, own_profile_update, chat_leave, pinned_order
            from .group_join_boundary import revoke
            clear_history.revoke(self.plugin,aid)
            own_profile_update.revoke(self.plugin,aid)
            chat_leave.revoke(self.plugin,aid)
            pinned_order.revoke(self.plugin,aid)
            revoke(self.plugin,aid,siblings=True)
        if collided: return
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
                from . import clear_history, own_profile_update, chat_leave, pinned_order
                from .group_join_boundary import revoke
                clear_history.revoke(self.plugin,aid)
                own_profile_update.revoke(self.plugin,aid)
                chat_leave.revoke(self.plugin,aid)
                pinned_order.revoke(self.plugin,aid)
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
                from . import clear_history, own_profile_update, chat_leave, pinned_order
                from .group_join_boundary import revoke
                clear_history.revoke(self.plugin,aid)
                own_profile_update.revoke(self.plugin,aid)
                chat_leave.revoke(self.plugin,aid)
                pinned_order.revoke(self.plugin,aid)
                revoke(self.plugin,aid,siblings=True)
            await self.conn._respond(rid,error=error if isinstance(error,rpc.PluginError) else rpc.InvalidParams("Invalid original folder rules review."))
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
            if not final:
                saved["read_ctx"]=ctx;saved["original_read_ctx"]=ctx;saved["read_raw_object"]=ctx.raw_params;self.reads[rid]=saved
            ctx._native_folder_rules=saved;self.parents[rid]=state
            async def finished(): self.release(state)
            ctx.after_response(finished)
        finally:
            if self.parents.get(rid) is not state:
                pool["accounts"].discard(account.id)
                own.expire(saved)
