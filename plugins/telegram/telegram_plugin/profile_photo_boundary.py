"""Duplicate-free raw profile.photos admission and final serialization fence."""
import json
from time import monotonic

from contact_hub_sdk import errors as rpc
from contact_hub_sdk.transport import Connection, encode_frame
from . import profile_photos as photo, raw_transport
from .group_create_wire import closed_json
from .clear_history_boundary import candidates


class Boundary:
    def __init__(self, conn, plugin):
        self.conn, self.plugin, self.original = conn, plugin, conn._dispatch
        self.dispatch = self.receive
        self.writer, self.write_dispatch = conn._write, self.publish_frame
        self.parents = {}
        conn._dispatch, conn._write = self.dispatch, self.write_dispatch

    def live(self):
        # Installed inside the original clear writer so its exact outer-writer
        # pin remains unchanged. This purpose accepts only that exact bridge.
        clear = getattr(self.plugin, "_clear_boundary", None)
        writer_live = (self.conn._write is self.write_dispatch or clear is not None
            and self.conn._write is clear.write_dispatch and clear.writer is self.write_dispatch)
        return (type(self.conn) is Connection and raw_transport.contains_dispatch(self.conn, self.dispatch)
            and writer_live and not self.conn.closed and not self.conn._done_reading)

    def collide(self, fields):
        collided = False
        for rid in candidates(fields, "id"):
            if type(rid) in (int, float, bool) and rid in self.parents:
                state = self.parents[rid]
                state["cancelled"] = True
                state["parent"]._cancel.set()
                collided = True
        return collided

    def release(self, state):
        task = state.get("task")
        if task is not None and not task.done():
            return
        account, rid = state["account"], state["id"]
        if self.parents.get(rid) is state:
            self.parents.pop(rid, None)
        jobs = account.data.get("profile_photo_jobs", {})
        if jobs.get(rid) is state:
            jobs.pop(rid, None)
        self.plugin._profile_photo_pool["accounts"].discard(state["account_id"])

    async def publish_frame(self, frame):
        msg = json.loads(frame)
        rid = msg.get("id")
        state = self.parents.get(rid) if type(rid) is int else None
        if state is not None:
            # Every response, including SDK cancellation/timeouts, joins the
            # actual native job before bytes can reach the Host.
            task = state.get("task")
            if task is not None and not task.done():
                state["cancelled"] = True
                try:
                    await raw_transport.settle(task, state)
                except BaseException:
                    if not task.done():
                        raise
            if "result" in msg:
                try:
                    guard = state.get("guard")
                    if guard is None or state.get("settled") is not True:
                        raise rpc.Unavailable()
                    guard.check()
                    result = msg["result"]
                    paths = result.get("paths") if type(result) is dict else None
                    if (type(result) is not dict or set(result) != {"paths"} or type(paths) is not list
                            or len(paths) > 1 or any(type(path) is not str or not path.strip()
                                or len(path.encode("utf-8")) > 8192 for path in paths)
                            or len(frame) > 20 * 1024):
                        raise rpc.Internal("Invalid profile photo result.")
                except rpc.PluginError as error:
                    msg = {"jsonrpc": "2.0", "id": rid, "error": error.to_wire()}
                    frame = encode_frame(msg)
        try:
            await self.writer(frame)
        finally:
            if state is not None:
                self.release(state)

    async def receive(self, line):
        started = monotonic()
        spans = line.decode("utf-8", errors="surrogateescape").rstrip("\r\n")
        fields = raw_transport.request_fields(spans)
        if raw_transport.scan_collisions(self.conn, fields):
            return
        methods = candidates(fields, "method")
        if photo.METHOD not in methods:
            return await self.original(line)
        ids = candidates(fields, "id")
        rid = ids[-1] if ids and type(ids[-1]) is int and 0 < ids[-1] < 2**63 else None
        try:
            if len(line) > 20 * 1024:
                raise rpc.InvalidParams()
            msg = closed_json(line.decode("utf-8"))
            if (type(msg) is not dict or set(msg) != {"jsonrpc", "id", "method", "params"}
                    or msg["jsonrpc"] != "2.0" or type(msg["id"]) is not int or not 0 < msg["id"] < 2**63
                    or msg["method"] != photo.METHOD):
                raise rpc.InvalidParams()
            photo.params(msg["params"])
            account = self.plugin.accounts.get(msg["params"]["account_id"])
            if account is None or not photo.supported(self.plugin):
                raise rpc.Unavailable("The original photo account is unavailable.")
            pool = getattr(self.plugin, "_profile_photo_pool", None)
            if pool is None:
                pool = self.plugin._profile_photo_pool = {"accounts": set(), "tasks": set()}
            if account.id in pool["accounts"] or len(pool["accounts"]) >= 4:
                raise rpc.Unavailable("Too many profile photo operations are active.")
        except (ValueError, UnicodeError, RecursionError, TypeError, KeyError, rpc.PluginError) as error:
            error = error if isinstance(error, rpc.PluginError) else rpc.InvalidParams("Invalid original photo request.")
            await self.conn._respond(rid, error=error)
            return
        # Nonwaiting global/account reservation precedes the first SDK await.
        state = {"id": rid, "account_id": account.id, "account": account, "started": started,
            "deadline": started + 60, "cancelled": False, "settled": False, "raw_params": msg["params"]}
        pool["accounts"].add(account.id)
        account.data.setdefault("profile_photo_jobs", {})[rid] = state
        try:
            await self.original(line)
            entry = self.conn._inflight.get(rid)
            if entry is None:
                return
            ctx = entry[1]
            if ctx.conn is not self.conn or ctx.method != photo.METHOD or ctx.raw_params != state["raw_params"]:
                return
            state["parent"] = ctx
            self.parents[rid] = state
            ctx._native_profile_photo = state
            async def finished():
                self.release(state)
            ctx.after_response(finished)
        finally:
            if "parent" not in state:
                self.release(state)
