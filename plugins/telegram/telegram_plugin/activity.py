"""Explicit read receipts, typing and server drafts."""
from contact_hub_sdk import errors as rpc
from telethon import functions, types as tl, utils

from . import live_updates
from .mapping import entities_to_tl, identifier, peer_id, resolve_chat


TYPING = {
    "typing": tl.SendMessageTypingAction,
    "recording_voice": tl.SendMessageRecordAudioAction,
    "recording_video": tl.SendMessageRecordVideoAction,
    "choosing_sticker": tl.SendMessageChooseStickerAction,
    "playing": tl.SendMessageGamePlayAction,
    "cancel": tl.SendMessageCancelAction,
}


INCOMING_ACTIONS = {
    tl.SendMessageTypingAction: "typing",
    tl.SendMessageCancelAction: "cancel",
    tl.SendMessageRecordAudioAction: "recording_voice",
    tl.SendMessageRecordRoundAction: "recording_video",
    tl.SendMessageRecordVideoAction: "recording_video",
    tl.SendMessageChooseStickerAction: "choosing_sticker",
    tl.SendMessageGamePlayAction: "playing",
    tl.SpeakingInGroupCallAction: "speaking",
}
UPLOAD_ACTIONS = (
    tl.SendMessageUploadAudioAction, tl.SendMessageUploadDocumentAction, tl.SendMessageUploadPhotoAction,
    tl.SendMessageUploadRoundAction, tl.SendMessageUploadVideoAction,
)


def typing_scope(update):
    if type(update) is tl.UpdateUserTyping:
        sender = update.user_id
        peer = tl.PeerUser(sender)
        topic = update.top_msg_id
    else:
        if type(update.from_id) is not tl.PeerUser:
            return None
        sender = update.from_id.user_id
        if type(update) is tl.UpdateChatUserTyping:
            if type(update.chat_id) is not int or not 0 < update.chat_id < 10**12:
                return None
            peer, topic = tl.PeerChat(update.chat_id), None
        else:
            if type(update.channel_id) is not int or not 0 < update.channel_id <= 2**63 - 10**12:
                return None
            peer, topic = tl.PeerChannel(update.channel_id), update.top_msg_id
    if type(sender) is not int or not 0 < sender < 2**63:
        return None
    if topic is not None and (type(topic) is not int or not 0 < topic < 2**31):
        return None
    return sender, peer_id(peer), str(topic) if topic is not None else None


async def received_typing(account, client, update):
    if (client is None or account.data.get("client") is not client or not account.running
            or account.plugin.accounts.get(account.id) is not account or not client.is_connected()):
        return
    expires_at = live_updates.typing_expiry(account, update)
    own = account.data.get("chat_settings_self_key")
    if expires_at is None or type(own) is not tuple or len(own) != 2 or type(own[0]) is not int or not 0 < own[0] < 2**63:
        return
    scope = typing_scope(update)
    if scope is None:
        return
    sender, chat, topic = scope
    if sender == own[0]:
        return
    action = update.action
    if type(action) in UPLOAD_ACTIONS:
        if type(action.progress) is not int or not 0 <= action.progress <= 100:
            return
        label = "uploading"
    else:
        label = INCOMING_ACTIONS.get(type(action))
    if label is not None:
        await account.presence(str(sender), chat_id=chat, topic_id=topic, action=label, expires_at=expires_at, live=True)


async def read(account, client, p):
    peer = await resolve_chat(client, p.chat_id)
    if account.ghost:
        return
    maximum = identifier(p.max_message_id, "max_message_id")
    if p.topic_id is not None:
        await client(functions.messages.ReadDiscussionRequest(peer=peer,
                     msg_id=identifier(p.topic_id, "topic_id"), read_max_id=maximum))
    elif isinstance(peer, tl.InputPeerChannel):
        await client(functions.channels.ReadHistoryRequest(channel=utils.get_input_channel(peer), max_id=maximum))
    else:
        await client(functions.messages.ReadHistoryRequest(peer=peer, max_id=maximum))


async def typing(account, client, p):
    if p.action not in TYPING:
        raise rpc.NotSupported("Unsupported Telegram typing action.", capability="typing")
    peer = await resolve_chat(client, p.chat_id)
    if account.ghost:
        return
    await client(functions.messages.SetTypingRequest(peer=peer, action=TYPING[p.action](),
                 top_msg_id=identifier(p.topic_id, "topic_id") if p.topic_id is not None else None))


async def save_draft(client, p):
    peer = await resolve_chat(client, p.chat_id)
    if p.topic_id is not None and not isinstance(peer, tl.InputPeerChannel):
        raise rpc.NotSupported("Topic drafts require a Telegram forum.", capability="drafts.sync")
    topic = identifier(p.topic_id, "topic_id") if p.topic_id is not None else None
    draft = p.draft
    if len(draft.text) > 4096:
        raise rpc.InvalidParams(field="draft.text")
    # Empty text is the contract's explicit clear operation, even when a stale
    # reply target accompanied it. A reply-only Telegram draft is not a clear.
    reply = identifier(draft.reply_to, "draft.reply_to") if draft.text and draft.reply_to is not None else None
    # A topic draft, including a clear, is routed through an original reply
    # header. The topic's opening message is the header target without a reply.
    header = tl.InputReplyToMessage(reply_to_msg_id=reply or topic, top_msg_id=topic) if reply or topic else None
    entities = await entities_to_tl(client, draft.text, draft.entities)
    result = await client(functions.messages.SaveDraftRequest(peer=peer, message=draft.text,
                         entities=entities, reply_to=header))
    if result is not True:
        raise rpc.Unavailable("Telegram did not confirm the draft update.")
