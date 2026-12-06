"""Outermost original-frame clear/getter admission before SDK projection."""
import json
from time import monotonic

from contact_hub_sdk import errors as rpc
from contact_hub_sdk.clear_history import decode_profile_request, decode_read_request
from contact_hub_sdk.transport import Connection, encode_frame
from . import raw_transport, clear_history as clear
from .group_create_wire import closed_json


def candidates(fields, key):
    values = []
    for name, raw in fields:
        if name == key:
            try:
                values.append(json.loads(raw))
            except (ValueError, RecursionError):
                values.append(None)
    return values


def account_scope(plugin, fields, text):
    """Inspect every original params/account candidate, including duplicates."""
    bodies = [raw for key, raw in fields if key == "params"]
    if len(bodies) != 1:
        return None
    rows = raw_transport.request_fields(bodies[0])
    accounts = candidates(rows, "account_id")
    if len(accounts) != 1 or type(accounts[0]) is not str or plugin.accounts.get(accounts[0]) is None:
        return None
    # A malformed/duplicate-containing surrounding envelope has unresolved scope.
    try:
        outer = closed_json(text)
        if (type(outer) is not dict or set(outer) != {"jsonrpc", "id", "method", "params"}
                or outer["jsonrpc"] != "2.0" or type(outer["id"]) is not int or not 0 < outer["id"] < 2**63
                or type(outer["method"]) is not str):
            return None
        p = closed_json(bodies[0])
        if type(p) is not dict or p.get("account_id") != accounts[0]:
            return None
    except (ValueError, RecursionError, TypeError):
        return None
    return accounts[0]


class Boundary:
    def __init__(self, conn, plugin):
        self.conn, self.plugin, self.original = conn, plugin, conn._dispatch
        self.dispatch = self.receive
        self.reads, self.parents = {}, {}
        conn._dispatch = self.dispatch
        self.writer, self.write_dispatch = conn._write, self.publish_frame
        conn._write = self.write_dispatch

    def live(self):
        return (type(self.conn) is Connection and raw_transport.contains_dispatch(self.conn, self.dispatch)
            and self.conn._write is self.write_dispatch and not self.conn.closed and not self.conn._done_reading)

    def collide(self, fields):
        collided = False
        for rid in candidates(fields, "id"):
            if type(rid) not in (int, float, bool):
                continue
            saved = self.reads.get(rid)
            state = self.parents.get(rid)
            if saved is not None:
                collided = True
                clear.expire(saved)
                ctx = saved.get("read_ctx")
                if ctx is not None:
                    ctx._cancel.set()
                final = saved.get("parent")
                if final is not None:
                    final._cancel.set()
            if state is not None:
                collided = True
                state["cancelled"] = True
                state["clear_owner"]["parent"]._cancel.set()
                clear.expire(state["clear_admission"])
        return collided

    async def publish_frame(self, frame):
        sign_out = getattr(self.plugin, '_sign_out_boundary', None)
        pinned = getattr(self.plugin, '_pinned_order_boundary', None)
        folder = getattr(self.plugin, '_folder_rules_boundary', None)
        rid = json.loads(frame).get('id')
        if sign_out is not None and type(rid) is int and rid in sign_out.parents:
            return await sign_out.publish_frame(frame,self.publish_unpinned)
        if folder is not None and type(rid) is int and rid in folder.parents:
            return await folder.publish_frame(frame, self.publish_unpinned)
        if pinned is not None and type(rid) is int and rid in pinned.parents:
            return await pinned.publish_frame(frame, self.publish_unpinned)
        return await self.publish_unpinned(frame)

    async def publish_unpinned(self, frame):
        # Connection.send has already serialized and acquired its actual writer
        # lock. Recheck at publication, after any held result/lock wait.
        msg = json.loads(frame)
        rid = msg.get("id")
        if type(rid) is int and "result" in msg:
            saved = self.reads.get(rid)
            entry = self.conn._inflight.get(rid)
            if saved is None and entry is not None:
                candidate = getattr(entry[1], "_native_clear_admission", None)
                if type(candidate) is dict and candidate.get("read_ctx") is entry[1] and candidate.get("boundary") is self:
                    saved = candidate
            if saved is not None and saved.get("read_id") == rid:
                conv = msg["result"].get("conversation", {})
                ns = conv.get("ext", {}).get("telegram", {}) if type(conv.get("ext")) is dict else {}
                metadata = ns.get("clear_history")
                if type(metadata) is dict and metadata.get("can_clear") is True:
                    try:
                        saved["read_guard"].check()
                        if (not saved["valid"] or saved["expires"] <= monotonic()
                                or saved["generation"] != saved["account"].data.get("clear_history_generation")
                                or saved["read_ctx"].cancelled or saved["proof_id"] != metadata.get("proof_id")
                                or saved["read_id"] != metadata.get("read_id")
                                or str(saved["snapshot"].boundary) != metadata.get("boundary_id")):
                            raise ValueError()
                    except (rpc.PluginError, ValueError, KeyError):
                        clear.expire(saved)
                        ns["clear_history"] = clear.unavailable_metadata()
                        frame = encode_frame(msg)
                    else:
                        saved["published"] = True
            for original in tuple(self.reads.values()):
                parent = original.get("parent")
                if original.get("consumed") and parent is not None and parent.id == rid:
                    guard = original.get("final_guard")
                    try:
                        if guard is None:
                            raise ValueError()
                        guard.check()
                        from contact_hub_sdk.clear_history import validate_wire
                        validate_wire("ClearHistoryProfileResult", msg["result"])
                        ack = msg["result"]["clear_history"]
                        if any(ack[k] != original["final_params"]["review"][k] for k in ("proof_id", "read_id", "boundary_id")):
                            raise ValueError()
                    except (rpc.PluginError, ValueError, KeyError):
                        if guard is not None:
                            clear.finish(guard)
                        clear.expire(original)
                        frame = encode_frame({"jsonrpc": "2.0", "id": rid, "error": clear.unknown().to_wire()})
                    break
        try:
            await self.writer(frame)
        finally:
            for saved in tuple(self.reads.values()):
                parent = saved.get("parent")
                if saved.get("consumed") and parent is not None and parent.id == rid:
                    clear.retire(saved)

    async def receive(self, line):
        started = monotonic()
        spans = line.decode("utf-8", errors="surrogateescape").rstrip("\r\n")
        fields = raw_transport.request_fields(spans)
        methods = candidates(fields, "method")
        from .chat_flags import AUTHORITY_METHODS
        getter = clear.READ in methods
        final = clear.METHOD in methods
        sibling = any(type(method) is str and method in AUTHORITY_METHODS and method != clear.METHOD for method in methods)
        aid = account_scope(self.plugin, fields, spans)
        account = self.plugin.accounts.get(aid) if aid is not None else None
        saved = None
        admission = None
        # Scan retained IDs before revocation can remove expired metadata. This
        # does not decode/admit the incoming SDK request or await any operation.
        collided = raw_transport.scan_collisions(self.conn, fields)
        # All getter/sibling admissions revoke synchronously before validation,
        # capability replies, SDK projection, locks or any await.
        if getter or sibling:
            clear.revoke(self.plugin, aid)
            if getter and account is not None:
                admission = clear.admit(self.plugin, account, started)
        if collided:
            if admission is not None:
                clear.expire(admission)
            return
        if not getter and not final:
            return await self.original(line)
        ids = candidates(fields, "id")
        rid = ids[-1] if ids and type(ids[-1]) is int and 0 < ids[-1] < 2**63 else None
        try:
            text = line.decode("utf-8").rstrip("\r\n")
            msg = decode_profile_request(text) if final else decode_read_request(text)
            if account is None or msg["params"]["account_id"] != aid:
                raise ValueError()
            if final:
                saved = clear.consume(self.plugin, account, msg["params"])
                # Consume the exact old tuple BEFORE revoking all siblings.
                clear.revoke(self.plugin, aid, preserve=saved)
                from .group_join_boundary import revoke
                revoke(self.plugin, aid, siblings=True)
                saved.update(final_params=msg["params"], final_started=started)
            elif admission is not None:
                from .group_member_invite import proof_count
                if proof_count(self.plugin) > 64:
                    clear.expire(admission)
                    admission = None
                else:
                    admission.update(raw_params=msg["params"], read_id=msg["id"])
        except (ValueError, UnicodeError, RecursionError, TypeError, KeyError, rpc.PluginError):
            if admission is not None:
                clear.expire(admission)
            if final:
                # Preserve broad frozen SDK objects; Native only implements this
                # opt-in profile and never narrows the global method contract.
                clear.revoke(self.plugin, aid)
                from .group_join_boundary import revoke
                revoke(self.plugin, aid, siblings=True)
                await self.conn._respond(rid, error=rpc.InvalidParams("Invalid original clear review."))
                return
            # Other valid chats.get shapes retain ordinary getter behavior.
            return await self.original(line)
        await self.original(line)
        entry = self.conn._inflight.get(msg["id"])
        token = saved if final else admission
        if entry is not None and token is not None:
            ctx = entry[1]
            if ctx.conn is self.conn and ctx.method == msg["method"] and ctx.raw_params == msg["params"]:
                token["parent"] = ctx
                if not final:
                    # Inner admission wrappers scan the SAME original frame for
                    # retained-ID collisions. Register only after it reaches the
                    # SDK, beside its exact Context and before its task can run.
                    # N0/timer/combined64 were already reserved at raw ingress.
                    self.reads[msg["id"]] = token
                    token["read_ctx"] = ctx
                ctx._native_clear_admission = token
                if not final:
                    async def read_done():
                        if not token.get("proof_id") or token.get("published") is not True:
                            clear.expire(token)
                    ctx.after_response(read_done)
                if final:
                    async def redact():
                        ctx._native_clear_admission = None
                        ctx.raw_params = {"account_id": aid, "chat_id": msg["params"]["chat_id"], "revoke": False, "topic_id": None}
                    ctx.after_response(redact)
                return
        if token is not None:
            clear.expire(token)
