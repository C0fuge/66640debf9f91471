"""Synthetic SDK wire requests through MAX's actual owner and raw native adapters."""
import asyncio
import json
from pathlib import Path
from types import SimpleNamespace

import pytest
from contact_hub_sdk import types as T
from pymax.protocol import Opcode

from max_plugin.plugin import MaxPlugin, Runtime
from max_plugin.settings import Settings
from test_profiles import adapter, row


@pytest.mark.parametrize("variant", ["ok", "changed", "wrong_ack", "incomplete", "replaced"])
def test_reviewed_profile_consumes_only_original_snapshot_and_confirms_one_native_write(variant):
    async def run():
        native, _ = adapter(None)
        calls = []
        current = row()

        async def invoke(opcode, payload):
            calls.append((opcode, payload))
            if opcode == Opcode.CONTACT_INFO:
                assert payload == {"contactIds": [1]}
                return SimpleNamespace(payload={"contacts": [current]})
            assert opcode == Opcode.PROFILE
            assert payload == {"firstName": "Original", "lastName": "<name> 😀", "description": "Changed"}
            reply = row(2 if variant == "wrong_ack" else 1, description="Changed")
            return SimpleNamespace(payload={"profile": {"contact": reply}})

        native.client._app.invoke = invoke

        class WiredMax(MaxPlugin):
            async def on_account_start(self, account):
                account.data["max"] = Runtime(SimpleNamespace(release=lambda: None), Settings(5, None),
                                              adapter=native, ready=True, generation=1)
                await account.status("connected", me=T.Contact(id="1", display_name="Synthetic self"))

        plugin = WiredMax()
        reader = asyncio.StreamReader()
        output = asyncio.Queue()

        async def write(frame):
            output.put_nowait(json.loads(frame))

        served = asyncio.create_task(plugin.serve(reader, write))
        request_id = 0

        async def rpc(method, params):
            nonlocal request_id
            request_id += 1
            frame = {"jsonrpc": "2.0", "id": request_id, "method": method, "params": params}
            reader.feed_data(json.dumps(frame).encode() + b"\n")
            async with asyncio.timeout(5):
                while True:
                    result = await output.get()
                    if result.get("id") == request_id:
                        return result

        account = {"account_id": "fixture"}
        try:
            initialized = await rpc("initialize", {"api_version": "1.17.0", "core_version": "test",
                "plugin_dir": str(Path(__file__).resolve().parents[1]), "locale": "en-US", "log_level": "error"})
            assert initialized["result"]["capabilities"]["profile.edit"] == {
                "review_profile": 1, "fields": ["first_name", "last_name", "bio"]}
            started = await rpc("account.start", {**account, "settings": {}, "secrets": {}, "state_dir": "/synthetic/state",
                "cache_dir": "/synthetic/cache", "ghost": False,
                "auto_download": {"photos": False, "files_max_bytes": 0, "videos_max_bytes": 0, "voice": False}})
            assert started.get("result") == {}, started
            if variant == "incomplete":
                del current["description"]
            initial = await rpc("profile.get", account)
            if variant == "incomplete":
                assert "ext" not in initial["result"]["profile"]
                assert [op for op, _ in calls] == [Opcode.CONTACT_INFO]
                return
            metadata = initial["result"]["profile"]["ext"]["max"]["profile_update"]
            assert metadata["can_edit"] is True and metadata["read_id"] == initial["id"]
            assert metadata["fields"] == {"first_name": "Original", "last_name": "<name> 😀", "bio": "Literal <bio>"}
            if variant == "changed":
                current = row(updateTime=current["updateTime"] + 1)
            if variant == "replaced":
                await rpc("profile.get", account)
            review = {k: metadata[k] for k in ("proof_id", "read_id")}
            params = {**account, "review": review, "bio": "Changed"}
            final = await rpc("profile.update", params)
            replay = await rpc("profile.update", params)
            assert replay["error"]["data"]["code"] == "UNAVAILABLE"
            assert [op for op, _ in calls] == [Opcode.CONTACT_INFO, Opcode.CONTACT_INFO] + (
                [Opcode.PROFILE] if variant in {"ok", "wrong_ack"} else [])
            if variant == "ok":
                assert final["result"]["profile_update"] == {"version": 1, **review}
                assert final["result"]["profile"]["bio"] == "Changed"
            elif variant == "changed":
                assert final["error"]["data"]["profile_update"] == {
                    "version": 1, **review, "phase": "before_remote", "retry_safe": False}
            elif variant == "wrong_ack":
                assert final["error"]["data"] == {"code": "NETWORK", "outcome": "unknown", "retry_safe": False}
            else:
                assert final["error"]["data"]["code"] == "UNAVAILABLE"
        finally:
            reader.feed_eof()
            await asyncio.wait_for(served, 5)

    asyncio.run(run())
