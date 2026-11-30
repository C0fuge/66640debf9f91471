"""Fresh authenticated identity despite a populated Telethon self cache."""
import asyncio

import pytest
from contact_hub_sdk import errors as rpc
from telethon import functions, types as tl
from telethon.extensions import BinaryReader

from test_fresh_native_self import CachedClient
from telegram_plugin.self_identity import fresh_self_peer


def test_actual_get_me_returns_fresh_access_hash_without_repairing_cached_self():
    async def run():
        client = CachedClient()
        try:
            old = await client.get_me(input_peer=True)
            assert old.user_id == 100 and old.access_hash == 123 and not client.queries
            current = await fresh_self_peer(client)
            assert current.user_id == 100 and current.access_hash == 456
            assert len(client.queries) == 1 and type(client.queries[0]) is functions.users.GetUsersRequest
            cached = await client.get_me(input_peer=True)
            assert cached.access_hash == 123 and len(client.queries) == 1
        finally:
            client.session.close()
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("user", [tl.UserEmpty(100), tl.User(100, access_hash=1),
    tl.User(100, is_self=True, min=True, access_hash=1), tl.User(0, is_self=True, access_hash=1),
    tl.User(100, is_self=True)])
def test_full_native_self_needs_real_nonmin_self_and_convertible_observed_peer(user):
    class InvalidSelf(CachedClient):
        async def __call__(self, request, **kwargs):
            request = BinaryReader(bytes(request)).tgread_object()
            assert type(request) is functions.users.GetUsersRequest
            self.queries.append(request)
            return [BinaryReader(bytes(user)).tgread_object()]
    async def run():
        client = InvalidSelf()
        try:
            with pytest.raises(rpc.AuthRequired):
                await fresh_self_peer(client)
            assert len(client.queries) == 1 and client._mb_entity_cache.self_id == 100
        finally:
            client.session.close()
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("operation", ["block", "contact"])
def test_actual_fresh_self_prevents_mutating_self_hidden_by_stale_cached_peer(operation):
    async def run():
        if operation == "block":
            from test_user_lists import fixture, setter, writes
        else:
            from test_contact_edit import fixture, setter, writes
        plugin, owner, transport, state = fixture()
        fresh = CachedClient()
        fresh.current = 17
        transport.get_me.side_effect = fresh.get_me
        try:
            old = await fresh.get_me(input_peer=True)
            assert old.user_id == 100 and not fresh.queries
            with pytest.raises(rpc.PluginError) as caught:
                if operation == "block":
                    await plugin.set_user_blocked(owner, setter())
                else:
                    await plugin.set_contact(owner, setter())
            assert not caught.value.data.get("outcome")
            assert not writes(state)
            assert len(fresh.queries) == 1 and fresh._mb_entity_cache.self_id == 100
        finally:
            fresh.session.close()
    asyncio.run(asyncio.wait_for(run(), 5))
