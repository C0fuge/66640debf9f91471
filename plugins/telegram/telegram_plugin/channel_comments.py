"""One direct comment on an originally reviewed Telegram channel post."""
import asyncio

from contact_hub_sdk import METHODS, errors as rpc, types as dto
from telethon import functions, types as tl

from . import bot_replies
from .mapping import entities_to_tl, identifier, message
from .round_video_transport import Writer
from .scheduled import observed_entities, stamp

CAPABILITY = "comments.send"


def unknown():
    return rpc.NetworkError("Telegram could not confirm the posted comment; the outcome is unknown.",
                            outcome="unknown", retry_safe=False)


class Read:
    method = CAPABILITY

    def __init__(self, client, writer):
        self.client, self.writer = client, writer

    @property
    def session(self):
        return self.client.session

    async def _read(self, function, *args, **kwargs):
        self.writer.check()
        try:
            return await function(*args, **kwargs)
        finally:
            self.writer.check()

    async def __call__(self, request):
        return await self._read(self.client, request)

    async def get_input_entity(self, peer):
        return await self._read(self.client.get_input_entity, peer)

    async def get_me(self, **kwargs):
        return await self._read(self.client.get_me, **kwargs)


def observed(raw, request, discussion, root, mid):
    if (not isinstance(raw, tl.Message) or raw.id != mid or raw.out is not True
            or raw.message != request.message or raw.post or raw.silent or raw.from_scheduled
            or raw.video_processing_pending or raw.edit_date is not None
            or any(getattr(raw, key, None) is not None for key in (
                "grouped_id", "saved_peer_id", "fwd_from", "via_bot_id", "via_business_bot_id",
                "quick_reply_shortcut_id", "reply_markup", "effect", "schedule_repeat_period",
                "suggested_post", "paid_message_stars", "guestchat_via_from", "ttl_period"))
            or raw.media is not None and type(raw.media) is not tl.MessageMediaWebPage):
        raise unknown()
    bot_replies.raw_message(raw, request.peer.channel_id)
    header = raw.reply_to
    if (type(header) is not tl.MessageReplyHeader or header.reply_to_msg_id != root
            or header.reply_to_top_id is not None and header.reply_to_top_id != root
            or header.forum_topic or header.reply_to_ephemeral or header.quote
            or any(getattr(header, key, None) is not None for key in (
                "quote_text", "quote_entities", "quote_offset", "quote_rich", "todo_item_id", "poll_option"))):
        raise unknown()
    observed_entities(raw.entities, request.message, request.entities)
    item = message(raw)
    if item is None or item.chat_id != discussion or item.topic_id is not None or item.reply_to is None:
        raise unknown()
    # In a validated same-peer reply the omitted native reply peer means the
    # message's own peer. Expose that observed discussion, never the source.
    item.reply_to.chat_id = discussion
    return dto.MessageResult(message=item)


async def confirmation(reader, response, request, discussion, root):
    sent = None
    date = None
    if type(response) is tl.UpdateShortSentMessage:
        if (response.out is not True
                or response.media is not None and type(response.media) is not tl.MessageMediaWebPage):
            raise unknown()
        if response.entities is not None:
            observed_entities(response.entities, request.message, request.entities)
        mid = bot_replies.number(response.id)
        date = response.date
        stamp(date)
    elif type(response) is tl.UpdateShort and type(response.update) is tl.UpdateNewChannelMessage:
        direct = response.update.message
        mid = bot_replies.number(direct.id)
        observed(direct, request, discussion, root, mid)
        date = direct.date
    elif type(response) in {tl.Updates, tl.UpdatesCombined}:
        updates = bot_replies.vector(response.updates)
        mappings = [row for row in updates if type(row) is tl.UpdateMessageID]
        if len(mappings) != 1 or mappings[0].random_id != request.random_id:
            raise unknown()
        mid = bot_replies.number(mappings[0].id)
        additions = [row for row in updates if type(row) in {tl.UpdateNewMessage, tl.UpdateNewChannelMessage}]
        if len(additions) > 1 or any(type(row) in {
                tl.UpdateNewScheduledMessage, tl.UpdateEditMessage, tl.UpdateEditChannelMessage,
                tl.UpdateDeleteMessages, tl.UpdateDeleteChannelMessages} for row in updates):
            raise unknown()
        if additions:
            update = additions[0]
            if type(update) is not tl.UpdateNewChannelMessage:
                raise unknown()
            sent = update.message
    else:
        raise unknown()
    if mid == root:
        raise unknown()
    if sent is None:
        sent = await bot_replies.addressed(reader, request.peer, mid)
        if date is not None and sent.date != date:
            raise unknown()
    return observed(sent, request, discussion, root, mid)


async def send(client, params, current):
    source_post = identifier(params.comment_to, "comment_to")
    review = params.comment_review
    if review is None:
        raise rpc.InvalidParams("Read the discussion before posting a comment.", field="comment_review")
    reviewed_chat = identifier(review.thread_chat_id, "comment_review.thread_chat_id", peer=True)
    reviewed_root = identifier(review.root_message_id, "comment_review.root_message_id")
    if params.chat_id == str(reviewed_chat):
        raise rpc.InvalidParams("A channel post and its discussion must belong to distinct chats.", field="comment_review")
    if any(getattr(params, name) is not None for name in (
            "topic_id", "reply_to", "schedule_at", "silent", "no_webpage", "effect_id", "client_id")):
        raise rpc.NotSupported("Only a direct, immediate channel comment is supported.", capability=CAPABILITY)
    if not isinstance(params.text, str) or not 1 <= len(params.text) <= 4096:
        raise rpc.InvalidParams("Telegram text must contain 1 to 4096 characters.", field="text")
    entities = await entities_to_tl(client, params.text, params.entities)
    writer = Writer(client, current)
    reader = Read(client, writer)
    scope = dto.RepliesListParams(account_id=params.account_id, chat_id=params.chat_id,
                                  message_id=str(source_post), limit=1)
    async with asyncio.timeout(METHODS["messages.send"].timeout_seconds):
        peer, root, discussion, _, topic = await bot_replies.reply_scope(reader, scope, broadcast_required=True)
        if topic is not None or discussion != str(reviewed_chat) or root.id != reviewed_root:
            raise rpc.Unavailable("The original channel discussion changed. Reopen the comments before posting.")
        writer.check()
        request = functions.messages.SendMessageRequest(peer=peer, message=params.text, entities=entities,
            reply_to=tl.InputReplyToMessage(reply_to_msg_id=reviewed_root))
        original = bytes(request)

        def check_target():
            if bytes(request) != original:
                raise rpc.Unavailable("The original channel comment changed before sending.")

        try:
            response = await writer.send_comment(request, check_target)
            result = await confirmation(reader, response, request, discussion, reviewed_root)
            writer.check()
            return result
        except (Exception, asyncio.CancelledError):
            raise unknown() from None
