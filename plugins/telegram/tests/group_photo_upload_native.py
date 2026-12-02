"""Synthetic original bytes through REAL SDK + pinned sender/receive constructors.

This fixture models the Core source wire response, not Core filesystem authority.
Real private Source/permit/decoder ownership is exercised by the Core fixtures.
No Telegram connection, image decoder, path open or real account is used here.
"""
import asyncio
import base64
import copy
import hashlib
import json
import struct
from dataclasses import replace
from types import SimpleNamespace

from contact_hub_sdk import Account, types as dto
from contact_hub_sdk.transport import Connection, encode_frame
from telethon import functions, types as tl
from telethon._updates.entitycache import EntityCache
from telethon.extensions import BinaryReader
from telethon.network.mtprotosender import MTProtoSender

from group_photo_native import PhotoNative, sizes, EDIT
from group_metadata_native import codec
from stub import NOW
from test_group_photo import fixture as removal_fixture
from telegram_plugin import group_photo_upload as upload, group_photo_upload_wire as wire

SAVE = functions.upload.SaveFilePartRequest


class UploadNative(PhotoNative):
    def __init__(self, kind="supergroup"):
        super().__init__(kind)
        self.parts, self.edits, self.raw_parts, self.raw_edits = [], [], [], []
        self.part_ack = True
        self.evidence = "both"
        self.hook, self.ack_hook = None, None
        self.raw_requests = []

    async def body(self, original):
        request = codec(original)
        self.raw_requests.append(bytes(original))
        if self.hook:
            await self.hook(request)
        if type(request) is functions.users.GetUsersRequest:
            user = await self.me()
            return struct.pack("<Ii", 0x1cb5c415, 1) + bytes(user)
        if type(request) is SAVE:
            self.parts.append(request)
            self.raw_parts.append(bytes(original))
            value = self.part_ack(request) if callable(self.part_ack) else self.part_ack
            if type(value) is bytes:
                return value
            return struct.pack("<I", 0x997275b5 if value is True else 0xbc799737)
        if type(request) is EDIT:
            self.edits.append(request)
            self.raw_edits.append(bytes(original))
            self.entity.photo = tl.ChatPhoto(92, 4, stripped_thumb=b"new")
            self.full.chat_photo = tl.Photo(92, -901, b"new-reference", NOW, sizes(), 4, has_stickers=True)
            updates = []
            if self.evidence in ("both", "service"):
                # Telethon's patched MessageService has ordinary `message` as
                # its fourth positional argument; pass the service action by name.
                updates = [tl.UpdateNewChannelMessage(tl.MessageService(id=33, peer_id=tl.PeerChannel(8), date=NOW,
                    action=tl.MessageActionChatEditPhoto(copy.deepcopy(self.full.chat_photo)), from_id=tl.PeerUser(100), out=True), 1, 1)]
            chats = [copy.deepcopy(self.entity)] if self.evidence in ("both", "channel") else []
            reply = (tl.UpdatesCombined(updates, [], chats, NOW, 1, 1) if self.combined
                else tl.Updates(updates, [], chats, NOW, 1))
            if self.ack_hook:
                reply = self.ack_hook(reply)
            body = bytes(reply)
            if self.after_write:
                self.after_write(self)
            return body
        return bytes(await super().__call__(request))


class Queue:
    def __init__(self, harness):
        self.harness = harness

    def append(self, state):
        # Real MTProtoSender.send has already allocated the original RequestState
        # and serialized original request. The synthetic server supplies only body.
        self.harness.sent_states.append(state)
        self.harness.spawn(self.harness.receive(state))


class Harness:
    @classmethod
    async def create(cls, kind="supergroup", data=None):
        h = cls()
        plugin, old, client, _ = removal_fixture(kind)
        h.plugin, h.client, h.native = plugin, client, UploadNative(kind)
        h.tasks, h.frames, h.responses, h.waiters = set(), [], {}, {}
        h.sent_states = []
        h.source_frames, h.source_hook, h.source_gate = [], None, None
        h.next_id = 10
        h.path = "/synthetic/account/uploads/original/bytes"
        # Native validates Core-attested descriptor + immutable bytes, not PNG
        # signatures. Full PNG reconstruction is a separate Core foundation test.
        h.data = data if data is not None else bytes(range(256)) * 1024 + b"tail"
        h.descriptor = {"size": len(h.data), "sha256": hashlib.sha256(h.data).hexdigest(),
            "format": "png_rgb8_square_v1", "width": 320, "height": 320}
        h.preview_context = None
        h.remaining = 600000
        h.sender = MTProtoSender.__new__(MTProtoSender)
        h.sender._user_connected = True
        h.sender._send_queue = Queue(h)
        h.sender._pending_state = {}
        h.sender._updates_queue = asyncio.Queue()
        h.sender._log = SimpleNamespace(debug=lambda *args: None)
        client._sender = h.sender
        client._request_retries = client._connection_retries = 0
        client._auto_reconnect = False
        client.flood_sleep_threshold = 0
        client.get_input_entity.side_effect = h.native.resolve  # old removal only
        client._mb_entity_cache = EntityCache()
        client._mb_entity_cache.extend([], [h.native.entity])
        params = dto.AccountStartParams(account_id=old.id, settings={}, secrets={},
            state_dir="/synthetic/state", cache_dir="/synthetic/cache", ghost=False, auto_download=dto.AutoDownload(photos=False, videos_max_bytes=0, files_max_bytes=0, voice=False))
        h.account = Account(plugin, params)
        h.account.state, h.account.data = "connected", old.data
        h.account._accepted = True
        h.account.data["chat_settings_self_key"] = (h.native.owner, h.native.owner_hash)
        plugin.accounts[h.account.id] = h.account
        plugin._initialized = True
        plugin.core_api_version = (1, 8, 0)
        plugin.init_params = replace(plugin.init_params, api_version="1.8.0")
        h.conn = Connection(asyncio.StreamReader(), h.write, plugin._on_request,
            timeout_for=lambda method: 60 if method == upload.PREVIEW else 600)
        plugin._conn = h.conn
        plugin._photo_boundary = wire.Boundary(h.conn)
        plugin.capabilities[upload.CAP] = copy.deepcopy(wire.CAPABILITY)
        assert upload.supported(plugin) and wire.pinned()
        return h

    def spawn(self, coro):
        task = asyncio.create_task(coro)
        self.tasks.add(task)
        def done(task):
            self.tasks.discard(task)
            if not task.cancelled():
                task.exception()
        task.add_done_callback(done)
        return task

    async def receive(self, state):
        try:
            body = await self.native.body(state.request)
            mid = len(self.native.raw_requests) + 100
            self.sender._pending_state[mid] = state
            outer = BinaryReader(struct.pack("<Iq", 0xf35c6d01, mid) + body).tgread_object()
            await MTProtoSender._handle_rpc_result(self.sender, SimpleNamespace(obj=outer))
        except BaseException as exc:
            if not state.future.done():
                state.future.set_exception(exc)

    async def write(self, data):
        msg = json.loads(data)
        self.frames.append(msg)
        if msg.get("method") == upload.SOURCE:
            assert set(msg["params"]) == {"account_id", "parent_request_id"}
            assert msg["params"]["account_id"] == self.account.id
            parent = self.conn._inflight[msg["params"]["parent_request_id"]][1]
            assert parent.conn is self.conn and parent.account is self.account
            self.source_frames.append(msg)
            self.spawn(self.respond_source(msg, parent.method))
        elif "method" not in msg and type(msg.get("id")) is int:
            self.responses[msg["id"]] = msg
            if msg["id"] in self.waiters:
                self.waiters[msg["id"]].set()

    async def respond_source(self, request, method):
        if self.source_gate is not None:
            await self.source_gate.wait()
        result = {"path": self.path, "source": copy.deepcopy(self.descriptor),
            "review_context": self.preview_context if method == "group.edit_photo" else None,
            "bytes_base64": base64.b64encode(self.data).decode() if method == "group.edit_photo" else None,
            "remaining_ms": self.remaining}
        msg = {"jsonrpc": "2.0", "id": request["id"], "result": result}
        if self.source_hook:
            msg = self.source_hook(msg, method)
        if type(msg) is bytes:
            await self.conn._dispatch(msg)
        elif msg is not None:
            await self.conn._dispatch(encode_frame(msg))

    async def begin(self, method=upload.PREVIEW, params=None, *, raw=None):
        rid = self.next_id
        self.next_id += 1
        self.waiters[rid] = asyncio.Event()
        payload = {"account_id": self.account.id, "chat_id": self.native.chat_id, "path": self.path}
        await self.conn._dispatch(raw if raw is not None else encode_frame({"jsonrpc": "2.0",
            "id": rid, "method": method, "params": payload if params is None else params}))
        return rid

    async def wait(self, rid):
        if rid not in self.responses:
            await self.waiters[rid].wait()
        return self.responses[rid]

    async def call(self, method=upload.PREVIEW, params=None):
        msg = await self.wait(await self.begin(method, params))
        if method == upload.PREVIEW and "result" in msg:
            self.preview_context = msg["result"]["context"]
        return msg

    async def close(self):
        # Test ownership check, not a fictional settled flag: every actual fixture
        # coroutine and real SDK inbound task must already have completed.
        if self.tasks:
            await asyncio.gather(*tuple(self.tasks), return_exceptions=True)
        inbound = [task for task, _ in self.conn._inflight.values()]
        if inbound:
            await asyncio.gather(*inbound, return_exceptions=True)
        assert not self.plugin._chat_settings_pool["accounts"] if hasattr(self.plugin, "_chat_settings_pool") else True
        assert not self.account.data["sync_lock"].locked()
        assert self.sender._updates_queue.empty()
