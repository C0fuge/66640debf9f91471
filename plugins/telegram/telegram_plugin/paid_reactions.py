"""One original paid-reaction send; a read after a write is never a receipt."""
import asyncio
import secrets
from time import monotonic, time

from contact_hub_sdk import current_request, errors as rpc, types as dto
from telethon import functions, types as tl, utils

from . import raw_transport, reactions
from .actions import fetch
from .group_create import transport_refs
from .mapping import identifier, message, resolve_chat
from .self_identity import fresh_self_peer


def unknown():
    return rpc.Internal("Paid reaction outcome is unknown. Do not retry this payment.", outcome="unknown")


async def balance(client):
    await fresh_self_peer(client)
    result = await client(functions.payments.GetStarsStatusRequest(peer=tl.InputPeerSelf()))
    amount = result.balance if type(result) is tl.payments.StarsStatus else None
    if (type(amount) is not tl.StarsAmount or type(amount.amount) is not int or amount.amount < 0
            or type(amount.nanos) is not int or not 0 <= amount.nanos < 10**9):
        raise rpc.Internal("Telegram did not return a valid Stars balance.")
    # The wire represents whole Stars. Fractional balances cannot be rounded.
    return dto.ReactionsPaidBalanceResult(balance=amount.amount if amount.nanos == 0 else None, currency="XTR")


class Guard:
    def __init__(self, plugin, account, client):
        self.plugin, self.account, self.client = plugin, account, client
        self.caps = plugin.capabilities
        self.account_id, self.data = account.id, account.data
        self.request = current_request()
        self.transport = transport_refs(client)
        self.state = {"paid_owner": {"sender": getattr(client, "_sender", None)}, "deadline": monotonic() + 60}

    def check(self):
        if (self.account.id != self.account_id or self.plugin.accounts.get(self.account_id) is not self.account
                or not self.account.running or self.account.state != "connected" or self.account.data is not self.data
                or self.data.get("client") is not self.client or self.data.get("sign_out_retiring") is not None
                or self.plugin.capabilities is not self.caps or self.caps.get("paid.react") is not True
                or getattr(self.client, "_sender", None) is not self.state["paid_owner"]["sender"]
                or not all(actual is original for actual, original in zip(transport_refs(self.client), self.transport))):
            raise rpc.Unavailable("The original paid-reaction account run is unavailable.")
        if self.state.get("cancelled") or self.request is not None and self.request.cancelled:
            raise rpc.Cancelled()
        if monotonic() >= self.state["deadline"]:
            raise rpc.RpcTimeout()


def personal(raw):
    values = reactions.reaction_info(getattr(raw, "reactions", None))
    if getattr(raw, "reactions", None) is None:
        return 0
    if values is None:
        raise rpc.Unavailable("A full personal reaction snapshot is required.")
    return next((value.my_count for value in values if value.key.paid), 0)


async def paid(plugin, account, client, p):
    if p.account_id != account.id or type(p.count) is not int or not 1 <= p.count < 2**31:
        raise rpc.InvalidParams(field="count")
    if type(p.anonymous) is not bool:
        raise rpc.InvalidParams("Choose anonymity explicitly before spending Stars.", field="anonymous")
    context = current_request()
    if context is not None and (type(context.raw_params) is not dict
            or type(context.raw_params.get("count")) is not int
            or type(context.raw_params.get("anonymous")) is not bool):
        raise rpc.InvalidParams()
    mid = identifier(p.message_id, "message_id")
    guard = Guard(plugin, account, client)
    guard.check()
    async with account.data.setdefault("reaction_lock", asyncio.Lock()):
        guard.check()
        me = await fresh_self_peer(client)
        peer = await resolve_chat(client, p.chat_id)
        if type(peer) is not tl.InputPeerChannel:
            raise rpc.NotSupported("Paid reactions require a channel post.", capability="paid.react")
        full = await client(functions.channels.GetFullChannelRequest(utils.get_input_channel(peer)))
        if (type(full) is not tl.messages.ChatFull or type(full.full_chat) is not tl.ChannelFull
                or full.full_chat.id != peer.channel_id or full.full_chat.paid_reactions_available is not True):
            raise rpc.Unavailable("Paid reactions are unavailable for this channel.")
        channel = next((value for value in full.chats if type(value) is tl.Channel and value.id == peer.channel_id), None)
        if channel is None or channel.broadcast is not True or channel.megagroup or channel.min or channel.left:
            raise rpc.Unavailable("The current channel is unavailable.")
        raw, item = await fetch(client, peer, p.chat_id, mid)
        if item is None or type(raw) is not tl.Message or raw.post is not True or raw.from_scheduled:
            raise rpc.NotSupported("Paid reactions require a current channel post.", capability="paid.react")
        raw = await reactions.hydrate(client, peer, raw)
        before = personal(raw)
        guard.check()
        if await fresh_self_peer(client) != me:
            raise rpc.Unavailable("The original paid-reaction identity changed.")
        guard.check()
        request = functions.messages.SendPaidReactionRequest(peer=peer, msg_id=mid, count=p.count,
            random_id=((int(time()) & 0x7fffffff) << 32) | secrets.randbits(32),
            private=tl.PaidReactionPrivacyAnonymous() if p.anonymous else tl.PaidReactionPrivacyPeer(tl.InputPeerSelf()))
        try:
            response = await raw_transport.raw(guard, request, mutation=True)
            update = reactions.matching_update(response, raw)
            matches = [item for item in reactions.updates(response) if type(item) is tl.UpdateMessageReactions
                       and item.msg_id == mid and item.peer == raw.peer_id]
            if update is None or update.reactions.min or len(matches) != 1 or matches[0] is not update:
                raise unknown()
            updated = reactions.with_update(raw, update)
            own = [value for value in update.reactions.top_reactors or [] if value.my]
            if (len(own) != 1 or personal(updated) != before + p.count
                    or bool(own[0].anonymous) != p.anonymous
                    or not p.anonymous and own[0].peer_id != tl.PeerUser(me.user_id)):
                raise unknown()
            guard.check()
            return dto.OptionalMessageResult(message=message(updated))
        except (Exception, asyncio.CancelledError):
            if guard.state.get("dispatched"):
                raise unknown() from None
            raise
