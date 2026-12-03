"""Genuine unmarked CLR001 errors while original MTProtoSender remains live."""
import asyncio

import pytest
from telethon import types as tl
from ordinary_send_native import capture_unmarked_send_error
from test_clear_history import run


@pytest.mark.parametrize("variant", ["cancelled", "timeout"])
def test_generic_nonreply_send_sdk_error_is_not_original_sender_settlement(variant):
    async def case():
        frame, h = await capture_unmarked_send_error(variant, 777)
        assert frame["error"]["data"]["code"] in ("CANCELLED", "TIMEOUT")
        state = h.send_original
        assert state.future.cancelled() and h.sender._pending_state[state.msg_id] is state
        assert all(not worker.done() for worker in h.transport_tasks)
        # Only the same original raw response is released here. The real sender
        # drops the cancelled waiter's result and cannot publish a replacement
        # SDK completion frame. Its real own-update queue is synthetic here.
        h.send_release.set()
        for _ in range(8): await asyncio.sleep(0)
        assert state.msg_id not in h.sender._pending_state
        assert state.future.cancelled() and h.responses[777] is frame
        assert sum(row.get("id") == 777 for row in h.frames) == 1
        assert type(h.sender._updates_queue.get_nowait()) is tl.UpdateShortSentMessage
        await h.close()
        assert all(worker.done() for worker in h.transport_tasks)
    run(case())
