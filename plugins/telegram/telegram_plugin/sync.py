"""Initial snapshots and sparse live events."""
from telethon import events, functions, types as tl
from contact_hub_sdk import types as dto

from . import activity, live_updates, message_extras, polls, profiles, reactions, scheduled, user_lists

from .mapping import contact, conversation, draft, message, peer_id, sid


async def contacts(client):
    response = await client(functions.contacts.GetContactsRequest(hash=0))
    ids = {item.user_id for item in response.contacts}
    return [contact(user) for user in response.users if isinstance(user, tl.User) and user.id in ids]


async def dialogs(account, client, include_archived=True):
    ids, batch, previews = [], [], []
    async for dialog in client.iter_dialogs():
        # The closing snapshot is always complete. A caller may skip fetching
        # rich details for archived dialogs without hiding them in the core.
        ids.append(str(dialog.id))
        item = conversation(dialog)
        if item.archived and not include_archived:
            # Still converge archive/pin state of cached rows after another
            # client moves them; only rich metadata and previews are skipped.
            item = dto.Conversation(id=item.id, kind=item.kind, archived=True, pinned=item.pinned)
        elif dialog.message and (preview := message(dialog.message)):
            polls.observe(account, [preview])
            previews.append(preview)
        batch.append(item)
        if len(batch) == 32:
            await account.conversations_upsert(batch, ack=True)
            if previews:
                await account.messages_upsert(previews, ack=True)
            batch, previews = [], []
    if batch:
        await account.conversations_upsert(batch, ack=True)
    await account.conversations_synced(ids, ack=True)
    if previews:
        await account.messages_upsert(previews, ack=True)


async def sync_all(account, client):
    await dialogs(account, client)
    users = await contacts(client)
    for offset in range(0, len(users), 100):
        await account.contacts_upsert(users[offset:offset + 100], ack=True)


async def raw_update(account, update, client=None):
    if account.data.get("sign_out_retiring") is not None:return
    # Folder updates lack a full entity/kind and do not prove pin state. Reconcile
    # them through an explicit exact chats.get or full sync, without read fanout
    # or inventing a Conversation from a bare channel peer.
    if type(update) in live_updates.TYPING_UPDATES:
        await activity.received_typing(account, client, update)
    elif type(update) is tl.UpdateUserStatus:
        if (client is not None and account.data.get("client") is client and account.running
                and account.plugin.accounts.get(account.id) is account and client.is_connected()
                and live_updates.activity_is_live(account, update) and type(update.user_id) is int
                and 0 < update.user_id < 2**63):
            # The platform explicitly stopped exposing an exact status.
            status = (dto.OnlineStatus(state="hidden") if type(update.status) is tl.UserStatusEmpty
                      else profiles.status(update.status))
            if status is not None:
                await account.presence(str(update.user_id), online=status, live=True)
    elif isinstance(update, (tl.UpdateNewScheduledMessage, tl.UpdateDeleteScheduledMessages)):
        # Scheduled IDs may collide with History IDs. Revoke queue authority only;
        # never forward these updates to ordinary upsert/edit/delete ingestion.
        scheduled.changed(account)
    elif isinstance(update, tl.UpdatePeerBlocked):
        # Conservative invalidation only: never synthesize a profile/contact
        # update from a main/story bit or perform native reads from this event.
        user_lists.changed(account)
    elif isinstance(update, tl.UpdateTranscribedAudio) and client is not None:
        message_extras.transcription_update(account, client, update)
    elif isinstance(update, tl.UpdateMessagePoll) and client is not None:
        await polls.refresh_live(account, client, update)
    elif isinstance(update, tl.UpdateMessageReactions) and client is not None:
        await reactions.refresh_live(account, client, update)
    elif isinstance(update, (tl.UpdateDeleteMessages, tl.UpdateDeleteChannelMessages)):
        chat = peer_id(tl.PeerChannel(update.channel_id)) if isinstance(update, tl.UpdateDeleteChannelMessages) else None
        await account.messages_deleted([str(i) for i in update.messages], chat_id=chat)
    elif isinstance(update, tl.UpdateDraftMessage):
        topic = sid(update.top_msg_id)
        value = draft(update.draft, topic)
        if value is not None and not update.saved_peer_id:
            await account.draft_changed(peer_id(update.peer), value, topic_id=topic)
    elif isinstance(update, (tl.UpdateReadHistoryInbox, tl.UpdateReadHistoryOutbox, tl.UpdateReadChannelInbox,
                             tl.UpdateReadChannelOutbox, tl.UpdateReadChannelDiscussionInbox,
                             tl.UpdateReadChannelDiscussionOutbox)):
        chat = peer_id(update.peer if hasattr(update, "peer") else tl.PeerChannel(update.channel_id))
        topic = sid(getattr(update, "top_msg_id", None))
        maximum = str(update.max_id if hasattr(update, "max_id") else update.read_max_id)
        if isinstance(update, (tl.UpdateReadHistoryInbox, tl.UpdateReadChannelInbox, tl.UpdateReadChannelDiscussionInbox)):
            await account.read_inbox(chat, maximum, topic_id=topic, unread_count=getattr(update, "still_unread_count", None))
        else:
            live = (type(update) is tl.UpdateReadHistoryOutbox and isinstance(update.peer, tl.PeerUser)
                    and live_updates.activity_is_live(account, update))
            await account.read_outbox(chat, maximum, topic_id=topic, live=live)


def bind_updates(account, client):
    live_updates.bind_typing_owner(account, client)

    async def new(event):
        if account.data.get("sign_out_retiring") is not None:return
        if isinstance(getattr(event, "original_update", None), (tl.UpdateNewScheduledMessage, tl.UpdateDeleteScheduledMessages)):
            scheduled.changed(account)
            return
        if item := message(event.message):
            polls.observe(account, [item])
            origin = live_updates.observation(account, getattr(event, "original_update", None))
            await account.messages_upsert([item], live=live_updates.is_current(account, origin))

    async def edited(event):
        if account.data.get("sign_out_retiring") is not None:return
        if isinstance(getattr(event, "original_update", None), (tl.UpdateNewScheduledMessage, tl.UpdateDeleteScheduledMessages)):
            scheduled.changed(account)
            return
        if item := message(event.message):
            polls.observe(account, [item])
            update = getattr(event, "original_update", None)
            live = (isinstance(event.message.peer_id, tl.PeerUser)
                    and live_updates.activity_is_live(account, update))
            await account.message_edited(item, live=live)

    async def raw(event):
        await raw_update(account, event, client)

    client.add_event_handler(new, events.NewMessage())
    client.add_event_handler(edited, events.MessageEdited())
    client.add_event_handler(raw, events.Raw())
