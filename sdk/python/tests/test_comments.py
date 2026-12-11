"""The ordinary SDK accepts old shapes; reviewed discussion IDs stay exact."""

import asyncio
import json

import pytest
from contact_hub_sdk import Connection, DecodeError, Plugin, from_wire, method, to_wire, types as T
from conftest import validate


ORDINARY = {"account_id": "a", "chat_id": "channel", "text": "literal text"}
REVIEW = {"thread_chat_id": "discussion", "root_message_id": "root"}
SEND = {**ORDINARY, "comment_to": "post", "comment_review": REVIEW}
PAGE = {"messages": [], "thread_chat_id": "discussion", "thread_root_message_id": "root"}
SEND_SCHEMA = "methods/messages.json#/$defs/messages.send.params"
PAGE_SCHEMA = "methods/threads.json#/$defs/replies.list.result"


class Fixture(Plugin):
    @method("messages.fetch_recent")
    async def recent(self, _account, _params):
        return T.PagedMessagesResult(messages=[])

    @method("messages.send")
    async def send(self, _account, params: T.MessagesSendParams):
        return {"root": params.comment_review.root_message_id} if params.comment_review else {}


def test_typed_review_and_optional_root_pairs():
    assert to_wire(from_wire(T.MessagesSendParams, {**ORDINARY, "comment_to": None, "future": True})) == ORDINARY
    decoded = from_wire(T.MessagesSendParams, SEND)
    assert isinstance(decoded.comment_review, T.CommentReview)
    assert to_wire(decoded) == SEND
    assert to_wire(from_wire(T.RepliesListResult, PAGE)) == PAGE
    assert to_wire(from_wire(T.RepliesListResult, {"messages": [], "thread_chat_id": None})) == {"messages": []}
    validate(SEND, SEND_SCHEMA)
    validate(PAGE, PAGE_SCHEMA)
    for candidate in [{**SEND, "comment_review": None}, {**SEND, "comment_to": None},
                      {**ORDINARY, "comment_review": REVIEW},
                      {**SEND, "comment_review": {**REVIEW, "unknown": None}}]:
        with pytest.raises(DecodeError):
            from_wire(T.MessagesSendParams, candidate)
        with pytest.raises(AssertionError):
            validate(candidate, SEND_SCHEMA)
    for candidate in [{**PAGE, "thread_chat_id": None}, {**PAGE, "thread_root_message_id": None},
                      {"messages": [], "thread_root_message_id": "root"}]:
        with pytest.raises(DecodeError):
            from_wire(T.RepliesListResult, candidate)
        with pytest.raises(AssertionError):
            validate(candidate, PAGE_SCHEMA)
    with pytest.raises(DecodeError):
        to_wire(T.CommentReview(thread_chat_id="discussion", root_message_id="😀" * 65))
    with pytest.raises(DecodeError):
        to_wire(T.RepliesListResult(messages=[], thread_root_message_id="root"))


def test_actual_connection_and_typed_plugin_dispatch_preserve_legacy():
    async def run():
        plugin = Fixture()
        calls, replies = [], []
        page = PAGE

        async def write(frame):
            replies.append(json.loads(frame))

        async def handler(ctx):
            calls.append(ctx.method)
            if ctx.method == "messages.send":
                typed = plugin._decode(T.MessagesSendParams, ctx.raw_params)
                return await plugin._call(plugin.send, None, typed, T.MessagesSendResult)

            async def read(_account, _params):
                return page

            return await plugin._call(read, None, None, T.RepliesListResult)

        conn = Connection(asyncio.StreamReader(), write, handler)

        async def push(text):
            await conn._dispatch(text.encode())
            await conn.finish_inflight(1)
            return replies[-1]

        try:
            frame = json.dumps({"jsonrpc": "2.0", "id": 7, "method": "messages.send", "params": SEND})
            for bad in [frame.replace('"params":', '"params":{},"para\\u006ds":'),
                        frame.replace('"comment_review":', '"comment_review":null,"comment_\\u0072eview":'),
                        frame.replace('"root_message_id":', '"root_message_id":"foreign","root_message_\\u0069d":'),
                        frame.replace('"comment_to": "post"', '"comment_to": null')]:
                assert bad != frame
                assert (await push(bad))["error"]["data"]["code"] == "INVALID_PARAMS"
            assert calls == []
            assert (await push(frame))["result"] == {"root": "root"}
            legacy = '{"jsonrpc":"2.0","id":"legacy","method":"messages.send","params":{"account_id":"a","chat_id":"channel","text":"x","comment_to":null,"future":1,"future":2}}'
            assert (await push(legacy))["result"] == {}
            read = '{"jsonrpc":"2.0","id":8,"method":"replies.list","params":{}}'
            for page, expected in [(None, {}), (T.RepliesListResult(messages=[]), {"messages": []}),
                                   ({"messages": [], "thread_chat_id": None}, {"messages": []}),
                                   (PAGE, PAGE), ({**PAGE, "thread_chat_id": None}, None),
                                   ({**PAGE, "thread_root_message_id": None}, None)]:
                response = await push(read)
                if expected is not None:
                    assert response["result"] == expected
                else:
                    assert "error" in response
        finally:
            await conn.finish_inflight(1)

    asyncio.run(run())
