"""CLR001 cloud bridge: actual SDK + generic Telethon + original raw sender.

No ordinary-send production replacement, invented error or new error taxonomy.
The offline peer holds the original raw response while the real SDK waiter ends.
Host must keep this same process alive until its owned process/worker drain.
"""
import asyncio
import json
import logging
import sys
from pathlib import Path

# Also usable by the isolated Host peer via runpy, outside pytest's pythonpath.
sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parent))

from contact_hub_sdk.transport import encode_frame
from telethon import functions, types as tl, utils
from telethon.client.users import UserMethods
from telethon.sessions import MemorySession

from clear_history_native import Harness, Native
from stub import NOW

SEND = functions.messages.SendMessageRequest


class GenericClient(UserMethods):
    """Use the real generic __call__/_call; only offline identity/session state."""
    def __init__(self, sender):
        self._sender, self._loop = sender, asyncio.get_running_loop()
        self._flood_waited_requests, self._no_updates = {}, False
        self._request_retries, self.flood_sleep_threshold = 0, 0
        self._raise_last_call_error = True
        self.session = MemorySession()
        self._log = {"telethon.client.users": logging.getLogger("offline-native-send")}

    async def get_input_entity(self, peer):
        if type(peer) is tl.PeerChat:
            return tl.InputPeerChat(peer.chat_id)
        if type(peer) is tl.PeerUser:
            assert peer.user_id == 17
            return tl.InputPeerUser(17, 77)
        return utils.get_input_peer(peer)


class SendNative(Native):
    async def body(self, original):
        if type(original) is SEND:
            self.calls.append(original)
            self.raw_requests.append(bytes(original))
            assert original.reply_to is None and original.peer == tl.InputPeerChat(42)
            await self.before(original)
            return bytes(tl.UpdateShortSentMessage(31, 1, 1, NOW, out=True))
        return await super().body(original)


async def capture_unmarked_send_error(variant, request_id):
    """Return exact SDK frame and still-live original fixture; caller owns drain."""
    assert variant in ("cancelled", "timeout")
    h = await Harness.create()
    h.native = SendNative()
    h.client = GenericClient(h.sender)
    h.account.data["client"] = h.client
    h.send_entered, h.send_release = asyncio.Event(), asyncio.Event()
    async def hold(request):
        h.send_entered.set()
        await h.send_release.wait()
    h.native.before = hold
    h.next_id = request_id
    h.responses.pop(request_id, None)
    params = {"account_id": h.account.id, "chat_id": "-42", "text": "Synthetic original send"}
    rid = await h.begin("messages.send", params)
    await h.send_entered.wait()
    h.send_original = h.sent_states[-1]
    h.send_context = h.conn._inflight[rid][1]
    assert type(h.send_original.request) is SEND and not h.send_original.future.done()
    if variant == "cancelled":
        await h.conn._dispatch(encode_frame({"jsonrpc": "2.0", "method": "$/cancelRequest", "params": {"id": rid}}))
    else:
        # Expire the original SDK timeout object; its real cancellation reaches
        # UserMethods._call's direct await on MTProtoSender's original future.
        h.send_context._timeout.reschedule(asyncio.get_running_loop().time() - 1)
    frame = await h.wait(rid)
    assert frame["id"] == request_id and "result" not in frame
    assert frame["error"]["data"] == {"code": "CANCELLED" if variant == "cancelled" else "TIMEOUT"}
    assert h.send_original.future.cancelled()
    assert h.sender._pending_state[h.send_original.msg_id] is h.send_original
    assert all(not task.done() for task in h.transport_tasks)
    assert not h.send_release.is_set() and h.sender._updates_queue.empty()
    return frame, h


async def retain_unmarked_send_error(variant, request_id, emit):
    """Host peer thread emits real native frame, retains actual work until exit."""
    frame, h = await capture_unmarked_send_error(variant, request_id)
    try:
        emit(frame)
        await asyncio.get_running_loop().create_future()
    finally:
        # Only the owning process shutdown path drains these original workers.
        h.send_release.set()
        await h.close()


if __name__ == "__main__":
    import argparse
    parser = argparse.ArgumentParser()
    parser.add_argument("--variant", choices=("cancelled", "timeout"), required=True)
    parser.add_argument("--request-id", type=int, required=True)
    args = parser.parse_args()
    asyncio.run(retain_unmarked_send_error(args.variant, args.request_id,
        lambda frame: print(json.dumps(frame, separators=(",", ":")), flush=True)))
