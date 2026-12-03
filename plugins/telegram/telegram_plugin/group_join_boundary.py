"""Original raw join admission, before SDK projection and capability refusal."""
import json
from time import monotonic
from dataclasses import dataclass
from contact_hub_sdk import errors as rpc
from contact_hub_sdk.group_create import raw_members
from contact_hub_sdk.group_join import validate_wire, invite_hash
from contact_hub_sdk.transport import Connection
from . import raw_transport
from .group_create_wire import closed_json

PREVIEW = "group.preview_join_by_link"
METHOD = "group.join_by_link"


@dataclass(frozen=True, repr=False)
class Intent:
    account_id: str
    link: str
    hash: str


def params(value):
    try:
        validate_wire("GroupJoinByLinkProfileParams", value)
        return Intent(value["account_id"], value["link"], invite_hash(value["link"]))
    except (ValueError, KeyError, TypeError, UnicodeError):
        raise rpc.InvalidParams("Invalid original join intent.") from None


def revoke(plugin, account_id=None, *, siblings=False):
    from .group_member_invite import FAMILIES
    for account in plugin.accounts.values():
        if account_id is not None and account.id != account_id:
            continue
        work = account.data.get("chat_settings_work")
        if type(work) is not dict:
            continue
        for family in FAMILIES if siblings else ("join_view",):
            work[family] = None
        for key in (("invite_timer", "join_requests_timer", "photo_timer", "create_timer", "group_join_timer")
                    if siblings else ("group_join_timer",)):
            timer = work.pop(key, None)
            if timer is not None:
                timer.cancel()


def sibling_account(plugin, text):
    """Scope only an unambiguous original request; malformed frames fail closed."""
    try:
        msg = closed_json(text)
        if (type(msg) is dict and set(msg) == {"jsonrpc", "id", "method", "params"}
                and msg["jsonrpc"] == "2.0" and type(msg["id"]) is int and 0 < msg["id"] < 2**63
                and type(msg["method"]) is str and type(msg["params"]) is dict):
            aid = msg["params"].get("account_id")
            if type(aid) is str and aid and plugin.accounts.get(aid) is not None:
                return aid
    except (ValueError, KeyError, TypeError, RecursionError):
        pass
    return None


class Boundary:
    def __init__(self, conn, plugin):
        self.conn, self.plugin, self.original = conn, plugin, conn._dispatch
        self.dispatch = self.receive
        conn._dispatch = self.dispatch

    def live(self):
        return (type(self.conn) is Connection and raw_transport.contains_dispatch(self.conn, self.dispatch)
            and not self.conn.closed and not self.conn._done_reading)

    async def receive(self, line):
        try:
            original_spans = line.decode("utf-8", errors="surrogateescape").rstrip("\r\n")
            if raw_transport.scan_collisions(self.conn, raw_transport.request_fields(original_spans)):
                return
            text = line.decode("utf-8").rstrip("\r\n")
            fields = raw_members(text)
            if fields is None:
                return await self.original(line)
            methods = [json.loads(raw) for key, raw in fields if key == "method"]
            from .chat_flags import AUTHORITY_METHODS
            if any(type(value) is str and value in AUTHORITY_METHODS and value not in (PREVIEW, METHOD)
                    for value in methods):
                # Failed raw sibling admission must revoke too, before any inner
                # wrapper or SDK validation error can return. An exact account
                # must not evict another account's live proof at combined64.
                # Our own final admission consumes below, before revocation;
                # these methods also belong to clear's shared authority set.
                revoke(self.plugin, sibling_account(self.plugin, text))
            if not any(value in (PREVIEW, METHOD) for value in methods):
                if "chats.get" in methods:
                    try:
                        msg = closed_json(text)
                        p = msg["params"]
                        account = self.plugin.accounts.get(p["account_id"])
                        saved = account.data.get("group_join_canonical") if account is not None else None
                        if (type(saved) is dict and type(msg["id"]) is int and 0 < msg["id"] < 2**63
                                and p["chat_id"] == str(-1000000000000 - saved["peer"][0])):
                            await self.original(line)
                            entry = self.conn._inflight.get(msg["id"])
                            if entry is not None and entry[1].method == "chats.get":
                                entry[1]._native_join_canonical = True
                            return
                    except (ValueError, KeyError, TypeError, RecursionError):
                        pass
                return await self.original(line)
            ids = [json.loads(raw) for key, raw in fields if key == "id"]
            rid = ids[-1] if ids and type(ids[-1]) is int and 0 < ids[-1] < 2**63 else None
            if len(text.encode("utf-8")) > 135168:
                raise ValueError()
            msg = closed_json(text)
            if (type(msg) is not dict or set(msg) != {"jsonrpc", "id", "method", "params"}
                    or msg["jsonrpc"] != "2.0" or type(msg["id"]) is not int or not 0 < msg["id"] < 2**63
                    or msg["method"] not in (PREVIEW, METHOD)):
                raise ValueError()
            params(msg["params"])
        except (ValueError, UnicodeError, RecursionError, TypeError, KeyError, rpc.PluginError):
            if any(value in (PREVIEW, METHOD) for value in locals().get("methods", ())):
                revoke(self.plugin, siblings=True)
                await self.conn._respond(locals().get("rid"), error=rpc.InvalidParams("Invalid original join intent."))
                return
            return await self.original(line)
        admitted = monotonic()
        # Consume BEFORE SDK capability/account/queued cancellation admission.
        # The raw SDK dispatch creates its genuine Context synchronously; attach
        # the consumed proof only to that same entry, never to a replacement ID.
        aid = msg["params"]["account_id"]
        account = self.plugin.accounts.get(aid)
        work = account.data.get("chat_settings_work") if account is not None else None
        saved = work.get("join_view") if type(work) is dict and msg["method"] == METHOD else None
        revoke(self.plugin, aid, siblings=True)
        await self.original(line)
        entry = self.conn._inflight.get(msg["id"])
        if entry is not None:
            ctx = entry[1]
            if (ctx.conn is self.conn and ctx.method == msg["method"] and ctx.raw_params == msg["params"]):
                ctx._native_join_admission = (work, saved)
                ctx._native_join_started = admitted
                async def clear():
                    ctx._native_join_admission = None
                    ctx.raw_params = {"account_id": aid, "link": "[redacted]"}
                ctx.after_response(clear)
