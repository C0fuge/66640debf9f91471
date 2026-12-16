"""Synthetic transport; every request and normal response uses pinned TL codecs."""
import copy
from datetime import UTC, datetime, timedelta

from telethon import functions, types as tl, utils
from telethon.extensions import BinaryReader

NOW = datetime.now(UTC).replace(microsecond=0)
PLANNED = NOW + timedelta(days=1)
OLD_LINK = "https://example.test/old"


def codec(value):
    return BinaryReader(bytes(value)).tgread_object()


def row(mid=30, peer=None, **changes):
    raw = tl.Message(mid, peer or tl.PeerChannel(8), PLANNED, "Literal <scheduled> 😀", out=True,
                     from_id=tl.PeerUser(100))
    for name, value in changes.items():
        setattr(raw, name, value)
    return raw


def preview(url, **options):
    return tl.MessageMediaWebPage(tl.WebPage(1, url, url, 2, title="Fixture"), **options)


def formatted_preview_row(mid=30):
    prefix = "😀 old "
    return row(mid, message=prefix + OLD_LINK, entities=[tl.MessageEntityBold(3, 3),
               tl.MessageEntityUrl(len(prefix) + 1, len(OLD_LINK))],
               media=preview(OLD_LINK, manual=True, force_small_media=True),
               invert_media=True, silent=True, reply_to=tl.MessageReplyHeader(reply_to_msg_id=7))


def photo():
    return tl.MessageMediaPhoto(photo=tl.Photo(19, 20, b"sample", NOW, [tl.PhotoSize("s", 4, 3, 3)], 1))


class Native:
    def __init__(self):
        self.rows = {30: row()}
        self.calls = []
        self.me = 100
        self.hook = None
        self.write_error = None
        self.ack = None
        self.missing_empty = False

    async def get_me(self, **kwargs):
        assert not kwargs.get("input_peer")  # Full self, never cached input-self.
        return tl.User(self.me, is_self=True, access_hash=1000, first_name="Fixture")

    def entity(self, peer):
        raw, kind = utils.resolve_id(utils.get_peer_id(peer))
        return tl.InputPeerUser(raw, 0) if kind is tl.PeerUser else tl.InputPeerChat(raw) if kind is tl.PeerChat else tl.InputPeerChannel(raw, 0)

    async def __call__(self, request):
        request = codec(request)
        self.calls.append(request)
        if isinstance(request, functions.messages.GetScheduledHistoryRequest):
            result = tl.messages.Messages(copy.deepcopy(list(self.rows.values())), [], [], [])
        elif isinstance(request, functions.messages.GetScheduledMessagesRequest):
            result = tl.messages.Messages([copy.deepcopy(self.rows[mid]) for mid in request.id if mid in self.rows], [], [], [])
            if not result.messages and self.missing_empty:
                result.messages = [tl.MessageEmpty(request.id[0], peer_id=utils.get_peer(request.peer))]
        else:
            if self.write_error is not None:
                raise self.write_error
            if isinstance(request, functions.messages.EditMessageRequest):
                raw = self.rows[request.id]
                if request.message is not None:
                    raw.message, raw.entities = request.message, request.entities
                    raw.media = None
                raw.invert_media = request.invert_media
                raw.date, raw.edit_date = request.schedule_date, NOW
                result = tl.Updates([tl.UpdateNewScheduledMessage(copy.deepcopy(raw))], [], [], NOW, 1)
            elif isinstance(request, (functions.messages.DeleteScheduledMessagesRequest, functions.messages.SendScheduledMessagesRequest)):
                for mid in request.id:
                    self.rows.pop(mid, None)
                sent = [900 + mid for mid in request.id] if isinstance(request, functions.messages.SendScheduledMessagesRequest) else None
                result = tl.Updates([tl.UpdateDeleteScheduledMessages(utils.get_peer(request.peer), request.id, sent_messages=sent)], [], [], NOW, 1)
            else:
                raise AssertionError(type(request))
            if self.ack is not None:
                result = copy.deepcopy(self.ack)
        result = codec(result)
        return await self.hook(request, result) if self.hook is not None else result
