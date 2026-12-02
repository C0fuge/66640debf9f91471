"""Synthetic regression sources for the actual SDK NDJSON path (no activation)."""
import asyncio
import json
from copy import deepcopy

import pytest

from contact_hub_sdk.errors import PluginError
from contact_hub_sdk.transport import Connection, encode_frame

SOURCE = {"size": 1, "sha256": "a" * 64, "format": "png_rgb8_square_v1", "width": 160, "height": 160}
RESULT = {"path": "/synthetic/stage/bytes", "source": SOURCE, "review_context": None,
          "bytes_base64": None, "remaining_ms": 600000}
PARAMS = {"account_id": "a", "chat_id": "group", "path": RESULT["path"]}


def test_raw_preview_params_are_checked_before_generic_frame_decode(monkeypatch):
    async def exercise():
        replies, calls, generic = [], [], []
        original_loads = json.loads

        def loads(raw, *args, **kwargs):
            if isinstance(raw, str) and '"jsonrpc"' in raw:
                generic.append(raw)
            return original_loads(raw, *args, **kwargs)

        monkeypatch.setattr(json, "loads", loads)

        async def write(frame):
            replies.append(original_loads(frame))

        async def handler(ctx):
            calls.append((ctx.id, ctx.raw_params))
            return {}

        conn = Connection(asyncio.StreamReader(), write, handler)
        bodies = [json.dumps({**PARAMS, "extra": None}),
                  json.dumps(PARAMS)[:-1] + ',"path":"/foreign"}',
                  json.dumps({**PARAMS, "path": "\0"}),
                  json.dumps({k: v for k, v in PARAMS.items() if k != "chat_id"})]
        for body in bodies:
            frame = '{"jsonrpc":"2.0","id":17,"method":"group.preview_photo","params":' + body + '}\n'
            await conn._dispatch(frame.encode())
        assert not calls and not generic
        assert all(reply["error"]["data"]["code"] == "INVALID_PARAMS" for reply in replies)
        # The frozen removal path keeps its old open/null/duplicate treatment.
        await conn._dispatch(b'{"jsonrpc":"2.0","id":19,"method":"group.edit_photo","params":{"account_id":"a","chat_id":"group","path":null,"old":1,"old":2}}\n')
        await conn.finish_inflight(1)
        assert calls == [(19, {"account_id": "a", "chat_id": "group", "path": None, "old": 2})]
        assert len(generic) == 1
    asyncio.run(exercise())


BAD_RESULTS = [
    json.dumps(RESULT)[:-1] + ',"remaining_ms":1}',
    json.dumps({**RESULT, "extra": None}),
    json.dumps({k: v for k, v in RESULT.items() if k != "review_context"}),
    json.dumps({**RESULT, "review_context": "b" * 32}),
    json.dumps({**RESULT, "review_context": "b" * 32, "bytes_base64": "YR=="}),
    json.dumps({**RESULT, "source": {**SOURCE, "size": True}}),
    json.dumps(RESULT)[:-1] + " " * 1572864 + "}",
    " " * 1572864 + json.dumps(RESULT),
]


@pytest.mark.parametrize("body", BAD_RESULTS)
def test_only_live_source_callback_result_uses_original_raw_body(body, monkeypatch):
    async def exercise():
        sent, generic = [], []
        original_loads = json.loads

        def loads(raw, *args, **kwargs):
            if isinstance(raw, str) and '"jsonrpc"' in raw:
                generic.append(raw)
            return original_loads(raw, *args, **kwargs)

        monkeypatch.setattr(json, "loads", loads)

        async def write(frame):
            sent.append(original_loads(frame))

        async def handler(ctx):
            raise AssertionError("callback results must not dispatch handlers")

        conn = Connection(asyncio.StreamReader(), write, handler)
        pending = asyncio.create_task(conn.request("sources.group_photo", {"account_id": "a", "parent_request_id": 17}))
        await asyncio.sleep(0)
        rid = sent[0]["id"]
        def frame(id):
            return ('{"jsonrpc":"2.0","id":' + json.dumps(id) + ',"result":' + body + '}\n').encode()
        await conn._dispatch(frame("foreign"))
        assert not pending.done() and len(generic) == 1
        await conn._dispatch(frame(rid))
        with pytest.raises(PluginError):
            await pending
        assert len(generic) == 1, "invalid known photo frame reached generic dict decoding"
        await conn._dispatch(frame(rid))  # stale IDs grant no new callback semantics
        assert len(generic) == 2
        assert not conn._pending and not conn._pending_methods
    asyncio.run(exercise())


@pytest.mark.parametrize("parent", [True, 0, -1, 1.0, "17", 9223372036854775808])
def test_source_request_strict_parent_rejected_before_write(parent):
    async def exercise():
        sent = []
        async def write(frame): sent.append(frame)
        async def handler(ctx): return {}
        conn = Connection(asyncio.StreamReader(), write, handler)
        with pytest.raises(ValueError):
            await conn.request("sources.group_photo", {"account_id": "a", "parent_request_id": parent})
        assert sent == [] and not conn._pending
    asyncio.run(exercise())


def test_valid_callback_required_nulls_and_actual_parent_id_roundtrip():
    async def exercise():
        sent, parents = [], []
        async def write(frame): sent.append(json.loads(frame))
        async def handler(ctx):
            parents.append(ctx.id)
            return {}
        conn = Connection(asyncio.StreamReader(), write, handler)
        request = asyncio.create_task(conn.request("sources.group_photo", {"account_id": "a", "parent_request_id": 41}))
        await asyncio.sleep(0)
        await conn._dispatch(encode_frame({"jsonrpc": "2.0", "id": sent[0]["id"], "result": deepcopy(RESULT)}))
        assert await request == RESULT
        assert "review_context" in RESULT and "bytes_base64" in RESULT
        await conn._dispatch(encode_frame({"jsonrpc": "2.0", "id": 41, "method": "group.edit_photo", "params": PARAMS}))
        await conn.finish_inflight(1)
        assert parents == [41]
        assert sum(frame.get("method") == "sources.group_photo" for frame in sent) == 1
    asyncio.run(exercise())


def test_known_unrelated_method_does_not_infer_photo_semantics_from_result_shape():
    async def exercise():
        sent = []
        async def write(frame): sent.append(json.loads(frame))
        async def handler(ctx): return {}
        conn = Connection(asyncio.StreamReader(), write, handler)
        pending = asyncio.create_task(conn.request("secrets.set", {"account_id": "a", "key": "synthetic", "value": "synthetic"}))
        await asyncio.sleep(0)
        raw = json.dumps(RESULT)[:-1] + ',"remaining_ms":1}'
        frame = '{"jsonrpc":"2.0","id":' + json.dumps(sent[0]["id"]) + ',"result":' + raw + '}\n'
        await conn._dispatch(frame.encode())
        assert await pending == {**RESULT, "remaining_ms": 1}
    asyncio.run(exercise())
