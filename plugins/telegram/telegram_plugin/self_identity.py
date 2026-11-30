"""Observe the actual authenticated user; input-peer get_me may return cached self."""
from contact_hub_sdk import errors as rpc
from telethon import types as tl, utils


async def fresh_self_peer(client):
    # With input_peer=False the pinned Telethon implementation always issues
    # users.getUsers(InputUserSelf), even when its entity cache already has self.
    user = await client.get_me()
    if (not isinstance(user, tl.User) or user.is_self is not True
            or user.min is not None and user.min is not False
            or type(user.id) is not int or not 0 < user.id < 2**63):
        raise rpc.AuthRequired()
    try:
        peer = utils.get_input_peer(user, allow_self=False)
    except (TypeError, ValueError):
        raise rpc.AuthRequired() from None
    if not isinstance(peer, tl.InputPeerUser) or peer.user_id != user.id:
        raise rpc.AuthRequired()
    return peer
