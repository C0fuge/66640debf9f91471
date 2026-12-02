"""Original permanent-link reuse/rotation, actual lane and isolated wire evidence."""
import asyncio
import copy
import os
import sys
from pathlib import Path
from types import SimpleNamespace

import pytest
from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.testing import FakeCore, schema_check
from contact_hub_sdk.wire import to_wire
from telethon import errors as tg, functions, types as tl

from group_invite_native import InviteNative, EDIT, FORBIDDEN, OLD, NEW, exported
from stub import NOW
from test_group_metadata import fixture as metadata_fixture, read, title, about
from telegram_plugin import chat_flags, group_invite_link


def fixture(kind="supergroup", name="a", plugin=None):
    plugin, account, client, _ = metadata_fixture(kind, name, plugin)
    native = InviteNative(kind)
    client.side_effect = native.__call__
    client.get_me.side_effect = native.me
    client.get_input_entity.side_effect = native.resolve
    return plugin, account, client, native


async def use(plugin, account, native, revoke=False):
    return await plugin.group_invite_link(account, dto.GroupInviteLinkParams(
        account_id=account.id, chat_id=native.chat_id, revoke=revoke))


def edits(native):
    return [request for request in native.calls if type(request) is EDIT]


@pytest.mark.parametrize("kind", ["basicGroup", "supergroup", "broadcast", "forum"])
@pytest.mark.parametrize("revoke", [None, False, True, "absent"])
def test_one_shared_full_read_then_exact_reuse_or_single_revoked_only_edit(kind, revoke):
    async def run():
        plugin, account, client, native = fixture("supergroup" if kind == "forum" else kind)
        if kind == "forum": native.entity.forum = True
        view = await read(plugin, account, native)
        assert native.full_calls == 1 and not edits(native)
        assert view.ext["telegram"]["group_invite_link"] == {
            "kind": native.kind, "link": OLD, "can_reuse": True, "can_rotate": True}
        work = account.data["chat_settings_work"]
        assert work["group_view"]["snapshot"].raw_full.exported_invite is None
        if work["slow_view"] is not None:
            assert work["slow_view"]["snapshot"].metadata.raw_full.exported_invite is None
        if revoke == "absent":
            result = await plugin.group_invite_link(account, SimpleNamespace(account_id="a", chat_id=native.chat_id))
        else:
            result = await use(plugin, account, native, revoke)
        assert to_wire(result) == {"link": NEW if revoke is True else OLD}
        assert native.full_calls == (3 if revoke is True else 2) and len(edits(native)) == int(revoke is True)
        assert not any(type(request) in FORBIDDEN for request in native.calls)
        assert all(work.get(key) is None for key in ("group_view", "slow_view", "invite_view"))
        with pytest.raises(rpc.Unavailable): await use(plugin, account, native)
        with pytest.raises(rpc.Unavailable): await title(plugin, account, native)
        account.conversations_upsert.assert_not_awaited()
        assert all(not call.kwargs.get("input_peer") for call in client.get_me.await_args_list)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("value", [0, 1, "true", [], {}])
def test_only_literal_boolean_or_null_revoke_is_accepted_before_network(value):
    async def run():
        plugin, account, _, native = fixture()
        await read(plugin, account, native)
        before = len(native.calls)
        with pytest.raises(rpc.InvalidParams): await use(plugin, account, native, value)
        assert len(native.calls) == before
    asyncio.run(run())


@pytest.mark.parametrize("right,allowed", [("creator", True), ("invite_users", True), ("change_info", False),
    ("ban_users", False), ("manage_topics", False), ("other", False), ("member", False), ("default", False)])
def test_only_creator_or_actual_invite_users_bit_exposes_self_owned_link(right, allowed):
    async def run():
        plugin, account, _, native = fixture()
        native.entity.creator = right == "creator"
        native.entity.admin_rights = tl.ChatAdminRights(**{right: True}) if right not in ("creator", "member", "default") else None
        if right == "default": native.entity.default_banned_rights = tl.ChatBannedRights(NOW, invite_users=False)
        value = (await read(plugin, account, native)).ext["telegram"]["group_invite_link"]
        assert value["link"] == (OLD if allowed else None) and value["can_reuse"] is allowed and value["can_rotate"] is allowed
        if allowed: assert (await use(plugin, account, native)).link == OLD
        else:
            with pytest.raises(rpc.Unavailable): await use(plugin, account, native)
        assert not edits(native)
    asyncio.run(run())


@pytest.mark.parametrize("defect", ["missing", "public", "temporary", "revoked", "foreign", "expiry", "start", "usage-limit", "request", "title", "paid"])
def test_unusable_invite_is_unavailable_without_creation_or_loss_of_sibling_observations(defect):
    async def run():
        plugin, account, _, native = fixture()
        raw = native.full.exported_invite
        if defect == "missing": native.full.exported_invite = None
        elif defect == "public": native.full.exported_invite = tl.ChatInvitePublicJoinRequests()
        elif defect == "temporary": raw.permanent = False
        elif defect == "revoked": raw.revoked = True
        elif defect == "foreign": raw.admin_id = 101
        elif defect in ("expiry", "start"): setattr(raw, "expire_date" if defect == "expiry" else "start_date", NOW)
        elif defect == "usage-limit": raw.usage_limit = 10
        elif defect == "request": raw.request_needed = True
        elif defect == "title": raw.title = "Named link"
        else: raw.subscription_pricing = tl.StarsSubscriptionPricing(30, 1)
        observed = await read(plugin, account, native)
        assert observed.ext["telegram"]["group_invite_link"] == {
            "kind": "supergroup", "link": None, "can_reuse": False, "can_rotate": False}
        assert observed.title == "Original" and observed.about == "Description" and observed.slow_mode_seconds == 0
        with pytest.raises(rpc.Unavailable): await use(plugin, account, native, True)
        assert native.full_calls == 1 and not edits(native)
    asyncio.run(run())


@pytest.mark.parametrize("bad", ["", "https://t.me/public", "http://t.me/+FAKE", "https://t.me:443/+FAKE", "https://t.me/+FAKE?x=1",
    "https://t.me/+FAKE#x", "https://t.me/+FAKE/", "https://t.me/+FAKE%20", "https://t.me/+FАKE", "https://t.me/+FAKE\n",
    "https://t.me/+FAKE\\x", "https://user@t.me/+FAKE", "https://t.me.evil/+FAKE", "tg://join?invite=FAKE", "https://t.me/+" + "F" * 2035])
def test_strict_ascii_url_subset_never_normalizes_or_leaks_bad_value(bad):
    with pytest.raises(rpc.Internal) as caught: group_invite_link.link(bad)
    assert bad not in str(caught.value) or bad == ""
    assert group_invite_link.link(OLD) == OLD and group_invite_link.link(NEW) == NEW
    assert len(group_invite_link.link("https://t.me/+" + "F" * 2034)) == 2048


@pytest.mark.parametrize("defect", ["url", "bool-id", "scalar-codec", "date", "flag", "counter", "counter-bool", "title-type", "constructor", "size"])
def test_malformed_invite_only_omits_invite_namespace_and_preserves_safe_metadata_proof(defect):
    async def run():
        plugin, account, _, native = fixture()
        async def changed(value):
            raw = value.full_chat.exported_invite
            if defect == "url": raw.link = "https://t.me/+FAKE?secret=invalid"
            elif defect == "bool-id": raw.admin_id = True
            elif defect == "scalar-codec": raw.admin_id = 2**64
            elif defect == "date": raw.date = None
            elif defect == "flag": raw.permanent = 1
            elif defect == "counter": raw.usage = -1
            elif defect == "counter-bool": raw.requested = True
            elif defect == "title-type": raw.title = False
            elif defect == "constructor": value.full_chat.exported_invite = {"link": OLD}
            else: raw.link = "https://t.me/+" + "F" * (1024 * 1024)
            return value
        native.full_hook = changed
        observed = await read(plugin, account, native)
        assert "group_invite_link" not in observed.ext["telegram"]
        assert observed.ext["telegram"]["group_metadata"]["can_edit_title"] is True
        assert observed.ext["telegram"]["group_slow_mode"]["can_set"] is True
        assert observed.title == "Original" and observed.about == "Description"
        assert account.data["chat_settings_work"]["group_view"]["snapshot"].raw_full.exported_invite is None
        with pytest.raises(rpc.Unavailable): await use(plugin, account, native, True)
        assert not edits(native)
    asyncio.run(run())


@pytest.mark.parametrize("drift", ["url", "admin", "rights", "title", "about", "hash", "kind", "forum", "ttl", "notify", "slow", "self-hash"])
def test_fresh_preflight_rejects_original_peer_invite_rights_self_or_full_setting_drift(drift):
    async def run():
        plugin, account, _, native = fixture()
        await read(plugin, account, native)
        if drift == "url": native.full.exported_invite.link = NEW
        elif drift == "admin": native.full.exported_invite.admin_id = 101
        elif drift == "rights": native.entity.admin_rights = tl.ChatAdminRights(invite_users=True)
        elif drift == "title": native.entity.title = "Other"
        elif drift == "about": native.full.about = "Other"
        elif drift == "hash": native.entity.access_hash = 2
        elif drift == "kind": native.entity.megagroup = False; native.entity.broadcast = True
        elif drift == "forum": native.entity.forum = True
        elif drift == "ttl": native.full.ttl_period = 60
        elif drift == "notify": native.full.notify_settings.silent = True
        elif drift == "slow": native.full.slowmode_seconds = 5
        else: native.owner_hash = 2
        with pytest.raises(rpc.PluginError) as caught: await use(plugin, account, native, True)
        assert not caught.value.data.get("outcome") and not edits(native)
        with pytest.raises(rpc.Unavailable): await use(plugin, account, native)
    asyncio.run(run())


@pytest.mark.parametrize("defect", ["topic", "local", "account", "full-id", "full-constructor", "duplicate", "forbidden", "left", "min", "giga", "mono", "migrated", "bad-rights"])
def test_invite_requires_exact_original_supported_whole_peer_without_fanout(defect):
    async def run():
        plugin, account, _, native = fixture("basicGroup" if defect == "migrated" else "supergroup")
        async def changed(value):
            if defect == "full-id": value.full_chat.id = 9
            elif defect == "full-constructor": value.full_chat = tl.UserFull(8, tl.PeerSettings(), tl.PeerNotifySettings(), 0)
            elif defect == "duplicate": value.chats *= 2
            elif defect == "forbidden": value.chats = [tl.ChannelForbidden(8, 1, "Unavailable", megagroup=True)]
            elif defect in ("left", "min"): setattr(value.chats[0], defect, True)
            elif defect == "giga": value.chats[0].gigagroup = True
            elif defect == "mono": value.chats[0].monoforum = True
            elif defect == "migrated": value.chats[0].migrated_to = tl.InputChannel(9, 2)
            elif defect == "bad-rights": value.chats[0].admin_rights = tl.ChatAdminRights(invite_users=1)
            return value
        if defect in ("topic", "local", "account"):
            params = SimpleNamespace(account_id="other" if defect == "account" else "a",
                chat_id="local:1" if defect == "local" else native.chat_id, topic_id="1" if defect == "topic" else None, revoke=True)
            with pytest.raises(rpc.InvalidParams): await plugin.group_invite_link(account, params)
            assert not native.calls
        else:
            native.full_hook = changed
            observed = await read(plugin, account, native)
            assert "group_invite_link" not in observed.ext["telegram"]
            with pytest.raises(rpc.Unavailable): await use(plugin, account, native, True)
        assert not edits(native) and not any(type(request) in FORBIDDEN for request in native.calls)
    asyncio.run(run())


def test_mutable_invite_and_full_counters_are_validated_but_do_not_cause_drift():
    async def run():
        plugin, account, _, native = fixture()
        await read(plugin, account, native)
        native.full.exported_invite.usage = 20
        native.full.exported_invite.requested = 3
        native.full.participants_count = 30
        native.full.online_count = 5
        native.full.read_inbox_max_id = 1
        assert (await use(plugin, account, native)).link == OLD and not edits(native)
    asyncio.run(run())


@pytest.mark.parametrize("kind,field", [("supergroup", "participants_count"), ("supergroup", "admins_count"),
    ("supergroup", "online_count"), ("supergroup", "read_inbox_max_id"), ("supergroup", "read_outbox_max_id"),
    ("supergroup", "unread_count"), ("supergroup", "pts"), ("supergroup", "requests_pending"),
    ("supergroup", "boosts_applied"), ("supergroup", "boosts_unrestrict"), ("supergroup", "stargifts_count"),
    ("basicGroup", "entity.participants_count"), ("basicGroup", "entity.version"), ("basicGroup", "participants.version")])
@pytest.mark.parametrize("bad", [True, -1])
def test_full_counters_require_strict_nonnegative_int_before_invite_authority_and_preserve_siblings(kind, field, bad):
    async def run():
        plugin, account, _, native = fixture(kind)
        async def changed(value):
            target = value.chats[0] if field.startswith("entity.") else value.full_chat.participants if field.startswith("participants.") else value.full_chat
            setattr(target, field.split(".")[-1], bad)
            if field == "requests_pending": value.full_chat.recent_requesters = []
            return value
        native.full_hook = changed
        observed = await read(plugin, account, native)
        assert "group_invite_link" not in observed.ext["telegram"]
        assert observed.ext["telegram"]["group_metadata"]["can_edit_title"] is True
        if kind == "basicGroup" and field == "entity.participants_count":
            assert observed.member_count is None and observed.is_forum is False
            assert account.data["chat_settings_work"]["group_view"] is not None
        assert observed.ext["telegram"]["chat_settings"]["mute_state"] == "inherited"
        if kind == "supergroup": assert observed.ext["telegram"]["group_slow_mode"]["can_set"] is True
        with pytest.raises(rpc.Unavailable): await use(plugin, account, native, True)
        assert not edits(native)
    asyncio.run(run())


@pytest.mark.parametrize("defect", ["ordinary", "bool", "dict", "old-active", "old-other", "new-same", "new-foreign", "new-revoked", "new-public",
    "new-url", "duplicate-users", "contradictory-self", "users-bound", "readback-link", "readback-title", "readback-about", "readback-settings", "readback-rights"])
def test_rotation_needs_exact_old_revoked_new_active_different_self_owned_and_exact_full_confirmation(defect):
    async def run():
        plugin, account, _, native = fixture()
        await read(plugin, account, native)
        def malformed(value):
            if defect == "ordinary": return tl.messages.ExportedChatInvite(value.new_invite, [])
            if defect == "bool": return True
            if defect == "dict": return {"link": NEW}
            if defect == "old-active": value.invite.revoked = False
            elif defect == "old-other": value.invite.link = NEW
            elif defect == "new-same": value.new_invite.link = OLD
            elif defect == "new-foreign": value.new_invite.admin_id = 101
            elif defect == "new-revoked": value.new_invite.revoked = True
            elif defect == "new-public": value.new_invite = tl.ChatInvitePublicJoinRequests()
            elif defect == "new-url": value.new_invite.link = "https://t.me/+FAKE?bad=secret"
            elif defect == "duplicate-users": value.users = [tl.User(100, access_hash=1, is_self=True)] * 2
            elif defect == "contradictory-self": value.users = [tl.User(101, access_hash=1, is_self=True)]
            elif defect == "users-bound": value.users = [tl.User(index + 1) for index in range(257)]
            return value
        def drift(server):
            if defect == "readback-link": server.full.exported_invite.link = OLD
            elif defect == "readback-title": server.entity.title = "Other"
            elif defect == "readback-about": server.full.about = "Other"
            elif defect == "readback-settings": server.full.ttl_period = 60
            elif defect == "readback-rights": server.entity.creator = False
        native.reply_hook, native.after_write = malformed, drift
        with pytest.raises(rpc.PluginError) as caught: await use(plugin, account, native, True)
        assert caught.value.data["outcome"] == "unknown" and caught.value.data["retry_safe"] is False
        assert OLD not in str(caught.value) and NEW not in str(caught.value) and len(edits(native)) == 1
        with pytest.raises(rpc.Unavailable): await use(plugin, account, native, True)
        account.conversations_upsert.assert_not_awaited()
    asyncio.run(run())


@pytest.mark.parametrize("replacement", ["read", "failed-read", "flags", "auto-delete", "title", "about", "slow"])
def test_every_existing_lane_admission_consumes_original_invite_and_invite_consumes_all_siblings(replacement):
    async def run():
        plugin, account, _, native = fixture()
        await read(plugin, account, native)
        if replacement == "read": await read(plugin, account, native)
        elif replacement == "failed-read":
            async def fail(request): raise OSError("private request failed")
            native.request_hook = fail
            with pytest.raises(rpc.PluginError): await read(plugin, account, native)
            native.request_hook = None
        elif replacement == "flags":
            await plugin.chats_set_flags(account, dto.ChatsSetFlagsParams(account_id="a", chat_id=native.chat_id, pinned=True))
        elif replacement == "auto-delete":
            await plugin.chats_set_auto_delete(account, dto.ChatsSetAutoDeleteParams(account_id="a", chat_id=native.chat_id, seconds=0))
        elif replacement == "title": await title(plugin, account, native)
        elif replacement == "about": await about(plugin, account, native)
        else: await plugin.group_set_slow_mode(account, dto.GroupSetSlowModeParams(account_id="a", chat_id=native.chat_id, seconds=5))
        if replacement == "read":
            assert (await use(plugin, account, native)).link == OLD
        else:
            with pytest.raises(rpc.Unavailable): await use(plugin, account, native)
        assert not edits(native)
    asyncio.run(run())


@pytest.mark.parametrize("error", [tg.ChatAdminRequiredError(None), tg.InviteHashExpiredError(None), tg.ChatWriteForbiddenError(None)])
def test_trusted_write_denials_are_safe_refusals_and_never_replay(error):
    async def run():
        plugin, account, _, native = fixture()
        await read(plugin, account, native)
        native.reject = error
        with pytest.raises(rpc.PluginError) as caught: await use(plugin, account, native, True)
        assert not caught.value.data.get("outcome") and len(edits(native)) == 1
        with pytest.raises(rpc.Unavailable): await use(plugin, account, native, True)
    asyncio.run(run())


def test_original_read_deadline_consumes_expired_invite_before_network_and_timer_clears_reference(monkeypatch):
    async def run():
        clock = [100.0]
        monkeypatch.setattr(chat_flags, "monotonic", lambda: clock[0])
        monkeypatch.setattr(group_invite_link, "monotonic", lambda: clock[0])
        plugin, account, _, native = fixture()
        await read(plugin, account, native)
        work = account.data["chat_settings_work"]
        assert work["invite_view"]["expires"] == 160
        before = len(native.calls)
        clock[0] = 161
        with pytest.raises(rpc.PluginError): await use(plugin, account, native, True)
        assert len(native.calls) == before and work["invite_view"] is None
        clock[0] = 200
        await read(plugin, account, native)
        timer = work["invite_timer"]
        timer._run()  # Exercise reference release without waiting a real minute.
        assert work["invite_view"] is None
        timer.cancel()
    asyncio.run(run())


def test_caller_loss_holds_actual_lane_slot_and_stop_drain_through_ignored_cancel():
    async def run():
        plugin, account, _, native = fixture()
        await read(plugin, account, native)
        entered, cancelled, release = asyncio.Event(), asyncio.Event(), asyncio.Event()
        async def block(request):
            if type(request) is EDIT:
                entered.set()
                try: await release.wait()
                except asyncio.CancelledError:
                    cancelled.set(); await release.wait()
        native.request_hook = block
        caller = asyncio.create_task(use(plugin, account, native, True))
        try:
            await entered.wait(); caller.cancel()
            with pytest.raises(rpc.PluginError) as caught: await caller
            assert caught.value.data["outcome"] == "unknown"
            actual, = tuple(account.data["chat_settings_tasks"])
            actual.cancel(); await cancelled.wait(); chat_flags.invalidate(account)
            draining = asyncio.create_task(chat_flags.drain(account)); await asyncio.sleep(0)
            assert not draining.done() and plugin._chat_settings_pool["accounts"] == {"a"}
            with pytest.raises(rpc.Unavailable): await read(plugin, account, native)
            release.set(); await draining
        finally:
            release.set(); await asyncio.gather(caller, return_exceptions=True); await chat_flags.drain(account)
        assert len(edits(native)) == 1 and not plugin._chat_settings_pool["accounts"]
    asyncio.run(asyncio.wait_for(run(), 5))


def test_invite_jobs_share_the_actual_four_slot_pool_with_all_settings_reads():
    async def run():
        plugin, account, _, native = fixture()
        peers = [(account, native)]
        for index in range(1, 4):
            _, owner, _, remote = fixture(name=f"isolated-{index}", plugin=plugin)
            peers.append((owner, remote))
        for owner, remote in peers: await read(plugin, owner, remote)
        entered, release = asyncio.Event(), asyncio.Event()
        count = [0]
        async def block(request):
            if type(request) is EDIT:
                count[0] += 1
                if count[0] == 4: entered.set()
                await release.wait()
        for _, remote in peers: remote.request_hook = block
        callers = [asyncio.create_task(use(plugin, owner, remote, True)) for owner, remote in peers]
        try:
            await entered.wait()
            _, fifth, _, remote = fixture(name="overflow", plugin=plugin)
            with pytest.raises(rpc.Unavailable): await read(plugin, fifth, remote)
            assert not remote.calls and len(plugin._chat_settings_pool["accounts"]) == 4
            for caller in callers: caller.cancel()
            await asyncio.gather(*callers, return_exceptions=True)
            assert len(plugin._chat_settings_pool["accounts"]) == 4
        finally:
            release.set()
            await asyncio.gather(*(chat_flags.drain(owner) for owner, _ in peers))
        assert not plugin._chat_settings_pool["accounts"] and all(len(edits(remote)) == 1 for _, remote in peers)
    asyncio.run(asyncio.wait_for(run(), 5))


def test_combined_proof_capacity_never_evicts_live_metadata_slow_or_invite():
    async def run():
        plugin, first, _, first_native = fixture()
        await read(plugin, first, first_native)
        for index in range(1, 21):
            _, account, _, native = fixture(name=f"isolated-{index}", plugin=plugin)
            await read(plugin, account, native)
        _, account, _, native = fixture(name="last-slot", plugin=plugin)
        observed = await read(plugin, account, native)
        assert observed.ext["telegram"]["group_metadata"]["can_edit_title"] is True
        assert observed.ext["telegram"]["group_slow_mode"]["can_set"] is False
        assert observed.ext["telegram"]["group_invite_link"] == {
            "kind": "supergroup", "link": OLD, "can_reuse": False, "can_rotate": False}
        assert (await use(plugin, first, first_native)).link == OLD
        for owner in plugin.accounts.values(): chat_flags.invalidate(owner)
    asyncio.run(run())


@pytest.fixture
def invite_core(tmp_path):
    root = Path(__file__).resolve().parents[1]
    bootstrap = """
import os,sys
def isolated(event,args):
    if event=='socket.connect': raise AssertionError('No network in invite fixtures')
sys.addaudithook(isolated)
os.umask(0o077)
sys.path.insert(0,'tests')
from group_invite_native import GroupInviteStub
from telegram_plugin.plugin import TelegramPlugin
TelegramPlugin(factory=GroupInviteStub).run()
"""
    with FakeCore([sys.executable, "-c", bootstrap], plugin_dir=root, tmp=tmp_path,
                  env={**os.environ, "HOME": str(tmp_path / "home")}, check=schema_check(root.parents[1] / "schemas")) as core:
        yield core


@pytest.mark.parametrize("mode,kind,chat", [(231, "basicGroup", "-8"), (232, "supergroup", "-1000000000008"), (233, "broadcast", "-1000000000008")])
def test_frozen_sdk_read_reuse_and_object_returning_rotation_without_events(invite_core, mode, kind, chat):
    core = invite_core
    assert core.initialize(api_version="1.3.0")["capabilities"]["group.invite_link"] is True
    core.start("a", {"api_id": mode}, {"api_hash": "0" * 32}); core.event("status", account_id="a", state="connected")
    before = len(core.all_events)
    params = {"account_id": "a", "chat_id": chat}
    for revoke in ("absent", None, False):
        observed = core.call("chats.get", params)["conversation"]
        assert observed["ext"]["telegram"]["group_invite_link"] == {
            "kind": kind, "link": OLD, "can_reuse": True, "can_rotate": True}
        assert core.call("group.invite_link", params if revoke == "absent" else {**params, "revoke": revoke}) == {"link": OLD}
    core.call("chats.get", params)
    assert core.call("group.invite_link", {**params, "revoke": True}) == {"link": NEW}
    assert core.call("chats.get", params)["conversation"]["ext"]["telegram"]["group_invite_link"]["link"] == NEW
    assert len(core.all_events) == before and core.call("ping") == {} and core.shutdown() == 0
