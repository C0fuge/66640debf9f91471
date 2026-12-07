"""Bounded Telegram ordinary reaction TGS download; publish shape-only JSON."""
import asyncio
import zlib
import math
import json
from time import monotonic

from contact_hub_sdk import errors as rpc, types as dto
from telethon import functions, types as tl

from .downloads import DownloadQueue
from .reactions import key_to_tl
from .self_identity import fresh_self_peer
from .sticker_clips import Sink
from .sticker_thumbs import _publish

COMPRESSED_LIMIT = 64 * 1024
JSON_LIMIT = 2 * 1024**2


def shape_json(data):
    try:
        if not 0 < len(data) <= COMPRESSED_LIMIT:
            raise ValueError()
        inflater = zlib.decompressobj(31)
        plain = inflater.decompress(data, JSON_LIMIT + 1)
        if len(plain) > JSON_LIMIT or not inflater.eof or inflater.unused_data or inflater.unconsumed_tail:
            raise ValueError()
        def unique(pairs):
            value = {}
            for key, item in pairs:
                if key in value:
                    raise ValueError()
                value[key] = item
            return value
        value = json.loads(plain, object_pairs_hook=unique,
                           parse_constant=lambda _: (_ for _ in ()).throw(ValueError()))
        if (type(value) is not dict or value.get("assets") or value.get("fonts") or value.get("chars")
                or not all(type(value.get(k)) in (int, float) for k in ("w", "h", "fr", "ip", "op"))
                or not 0 < value["w"] <= 512 or not 0 < value["h"] <= 512
                or not 0 < value["fr"] <= 60 or not 0 < value["op"] - value["ip"] <= 180
                or type(value.get("layers")) is not list or not 1 <= len(value["layers"]) <= 32
                or any(type(layer) is not dict or layer.get("ty") != 4 for layer in value["layers"])):
            raise ValueError()
        nodes = [(value, 0)]
        count = 0
        while nodes:
            node, depth = nodes.pop()
            count += 1
            if depth > 32 or count > 100000:
                raise ValueError()
            if type(node) is dict:
                if any(key in node for key in ("x", "refId", "ef", "p")):
                    # Shape paths legitimately use p; reject external paths only.
                    if any(key in node for key in ("refId", "ef")) or type(node.get("x")) is str or type(node.get("p")) is str:
                        raise ValueError()
                nodes.extend((item, depth + 1) for item in node.values())
            elif type(node) in (float, int):
                if not math.isfinite(node) or abs(node) > 1000000:
                    raise ValueError()
            elif type(node) is list:
                if len(node) > 4096:
                    raise ValueError()
                nodes.extend((item, depth + 1) for item in node)
        return json.dumps(value, ensure_ascii=False, allow_nan=False, separators=(",", ":")).encode()
    except (ValueError, TypeError, RecursionError, OSError, EOFError, zlib.error):
        raise rpc.NotSupported("This reaction effect is outside the shape-only TGS contract.", capability="reactions.effects") from None


class Guard:
    def __init__(self, plugin, account, client):
        self.plugin, self.account, self.client = plugin, account, client
        self.caps = plugin.capabilities
        self.state = {"cancelled": False, "deadline": monotonic() + 60}
        self.task = None

    def check(self):
        if (self.plugin.accounts.get(self.account.id) is not self.account or not self.account.running
                or self.account.state != "connected" or self.account.data.get("client") is not self.client
                or self.plugin.capabilities is not self.caps or self.caps.get("reactions.effects") is not True):
            raise rpc.Unavailable("The original reaction-effect account run is unavailable.")
        if self.state["cancelled"] or self.task is not None and self.task.cancelling():
            raise rpc.Cancelled()
        if monotonic() >= self.state["deadline"]:
            raise rpc.RpcTimeout()


def invalidate(account):
    for guard in account.data.get("reaction_effect_guards", set()):
        guard.state["cancelled"] = True


async def drain(account):
    tasks = account.data.get("reaction_effect_tasks", set())
    if tasks:
        await asyncio.shield(asyncio.gather(*tuple(tasks), return_exceptions=True))


async def effect(plugin, account, client, p):
    if p.account_id != account.id:
        raise rpc.InvalidParams(field="account_id")
    key = key_to_tl(p.key)
    if type(key) is not tl.ReactionEmoji:
        raise rpc.NotSupported("Only ordinary emoji reaction effects are available.", capability="reactions.effects")
    tasks = account.data.setdefault("reaction_effect_tasks", set())
    if tasks:
        raise rpc.Unavailable("A reaction effect download is already active.")
    guard = Guard(plugin, account, client)
    guards = account.data.setdefault("reaction_effect_guards", set())
    guard.check()
    task = asyncio.create_task(perform(guard, key.emoticon))
    guard.task = task
    tasks.add(task)
    guards.add(guard)
    def done(task):
        tasks.discard(task)
        guards.discard(guard)
        if not task.cancelled():
            task.exception()
    task.add_done_callback(done)
    try:
        return await asyncio.shield(task)
    except asyncio.CancelledError:
        guard.state["cancelled"] = True
        raise rpc.Cancelled() from None


async def perform(guard, emoji):
    async with asyncio.timeout(60):
        me = await fresh_self_peer(guard.client)
        guard.check()
        response = await guard.client(functions.messages.GetAvailableReactionsRequest(hash=0))
        guard.check()
        if type(response) is not tl.messages.AvailableReactions:
            raise rpc.Internal("Telegram did not return reaction effect documents.")
        matches = [r for r in response.reactions if type(r) is tl.AvailableReaction and r.reaction == emoji and not r.inactive]
        if len(matches) != 1:
            raise rpc.NotFound(kind="reaction_effect")
        document = matches[0].effect_animation
        if (type(document) is not tl.Document or document.mime_type != "application/x-tgsticker"
                or type(document.size) is not int or not 0 < document.size <= COMPRESSED_LIMIT):
            raise rpc.NotSupported("This reaction effect is outside the bounded TGS contract.", capability="reactions.effects")
        async with guard.account.data.setdefault("download_queue", DownloadQueue()).slot():
            guard.check()
            sink = Sink(COMPRESSED_LIMIT)
            location = tl.InputDocumentFileLocation(document.id, document.access_hash, document.file_reference, "")
            await guard.client.download_file(location, file=sink, file_size=document.size, dc_id=document.dc_id)
            guard.check()
            if sink.tell() != document.size:
                raise rpc.Internal("Telegram returned an incomplete reaction effect.")
            data = shape_json(sink.buffer.getvalue())
            if await fresh_self_peer(guard.client) != me:
                raise rpc.Unavailable("The reaction-effect identity changed.")
            guard.check()
            path = await _publish(guard, data, ".json", limit=JSON_LIMIT)
            guard.check()
            return dto.PathResult(path=path)
