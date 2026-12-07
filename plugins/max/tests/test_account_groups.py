"""Exact MAX observations and mutation acknowledgments using recorded invocation."""
import asyncio
from types import SimpleNamespace

import pytest
from contact_hub_sdk import InvalidParams, PluginError
from pymax.protocol import Opcode

from max_plugin.adapter import PyMaxAdapter
from max_plugin.settings import Settings


CONTACT = {"id": 2, "updateTime": 1, "names": [{"type": "ONEME", "firstName": "Fixture"}], "flags": 512}
CHAT = {"id": -10, "type": "CHAT", "status": "ACTIVE", "owner": 1, "participants": {"1": 0, "2": 0},
        "title": "Original", "description": "Original description", "restrictions": 0,
        "options": {"ONLY_OWNER_CAN_CHANGE_ICON_TITLE": True, "ONLY_ADMIN_CAN_ADD_MEMBER": True,
                    "ALL_CAN_PIN_MESSAGE": False}}


def adapter(invoke):
    owner = PyMaxAdapter(None, None, Settings(30, None), None)
    owner.client = SimpleNamespace(_app=SimpleNamespace(invoke=invoke))
    owner.me = 1
    owner._profile_active = True
    return owner


def test_member_pages_replay_only_the_native_scoped_marker():
    async def run():
        calls = []

        async def invoke(opcode, payload):
            calls.append((opcode, payload))
            if opcode == Opcode.CHAT_INFO:
                return SimpleNamespace(payload={"chats": [CHAT]})
            if "marker" in payload:
                return SimpleNamespace(payload={"members": []})
            return SimpleNamespace(payload={"members": [{"contact": CONTACT}], "marker": -875})

        value = adapter(invoke)
        rows, cursor = await value.member_page(-10, "MEMBER", 10, None)
        assert len(rows) == 1 and rows[0].user.id == "2" and rows[0].role == "member"
        assert await value.member_page(-10, "MEMBER", 10, cursor) == ([], None)
        assert [p for opcode, p in calls if opcode == Opcode.CHAT_MEMBERS] == [
            {"chatId": -10, "type": "MEMBER", "count": 10},
            {"chatId": -10, "type": "MEMBER", "count": 10, "marker": -875}]
        for iface, chat, filter in ((value, -11, "MEMBER"), (value, -10, "ADMIN"), (adapter(invoke), -10, "MEMBER")):
            with pytest.raises(InvalidParams):
                await iface.member_page(chat, filter, 10, cursor)
        assert len(calls) == 4

    asyncio.run(run())


@pytest.mark.parametrize("wrong", [False, True])
def test_group_title_write_uses_fresh_rights_and_exact_returned_title(wrong):
    async def run():
        calls = []
        dispatched = []

        async def invoke(opcode, payload):
            calls.append((opcode, payload))
            if opcode == Opcode.CHAT_INFO:
                return SimpleNamespace(payload={"chats": [CHAT]})
            assert dispatched == [True]
            return SimpleNamespace(payload={"chat": dict(CHAT, title="Wrong" if wrong else "New")})

        value = adapter(invoke)
        profile = await value.get_chat(-10)
        assert profile.ext["max"]["group_metadata"]["can_edit_title"]
        assert profile.permissions == {"invite_users": False, "pin_messages": False, "change_info": False}
        op = value.edit_group(-10, "title", "New", lambda: dispatched.append(True))
        if wrong:
            with pytest.raises(PluginError, match="group text"):
                await op
        else:
            assert (await op).title == "New"
        assert calls == [(Opcode.CHAT_INFO, {"chatIds": [-10]})] * 2 + [
            (Opcode.CHAT_UPDATE, {"chatId": -10, "theme": "New"})]

    asyncio.run(run())


def test_privacy_write_uses_one_setting_and_clears_an_unconfirmed_observation():
    async def run():
        requests = []

        async def invoke(opcode, payload):
            requests.append((opcode, payload))
            return SimpleNamespace(payload={"user": {"SEARCH_BY_PHONE": "CONTACTS"}})

        value = adapter(invoke)
        value._observe_privacy({"user": {"SEARCH_BY_PHONE": "CONTACTS", "CHATS_INVITE": "ALL"}})
        assert [(rule.key, rule.value) for rule in await value.privacy_rules()] == [
            ("find_by_phone", "contacts"), ("chat_invites", "everybody")]
        with pytest.raises(PluginError, match="confirm"):
            await value.set_privacy("find_by_phone", "everybody", lambda: None)
        assert requests == [(Opcode.CONFIG, {"settings": {"user": {"SEARCH_BY_PHONE": "ALL"}}})]
        assert [r.key for r in await value.privacy_rules()] == ["chat_invites"]

    asyncio.run(run())


def test_read_receipt_marks_the_fetched_message_time_and_keeps_scope():
    async def run():
        trace = []
        row = {"id": 20, "chatId": -10, "sender": 2, "time": 30, "type": "USER"}

        async def invoke(opcode, payload):
            trace.append((opcode, payload))
            if opcode == Opcode.MSG_GET:
                return SimpleNamespace(payload={"messages": [row]})
            if opcode == Opcode.CHAT_INFO:
                return SimpleNamespace(payload={"chats": [CHAT]})
            return SimpleNamespace(payload={"mark": 30, "unread": 1})

        value = adapter(invoke)
        assert await value.send_read_receipt(-10, 20, lambda: None) == 1
        assert trace == [(Opcode.MSG_GET, {"chatId": -10, "messageIds": [20]}),
                         (Opcode.CHAT_INFO, {"chatIds": [-10]}),
                         (Opcode.CHAT_MARK, {"type": "READ_MESSAGE", "chatId": -10, "messageId": 20, "mark": 30})]

    asyncio.run(run())


def test_max_invite_rotation_uses_one_exact_review_and_refuses_a_replaced_bearer():
    import hashlib

    async def run():
        old = 'https://max.ru/join/synthetic_A'
        changed = 'https://max.ru/join/synthetic_B'
        latest = old
        trace = []

        async def invoke(opcode, payload):
            trace.append((opcode, payload))
            if opcode == Opcode.CHAT_INFO:
                return SimpleNamespace(payload={"chats": [dict(CHAT, link=latest)]})
            return SimpleNamespace(payload={"chat": dict(CHAT, link=changed)})

        value = adapter(invoke)
        convo = await value.get_chat(-10)
        assert convo.ext["max"]["group_invite_link"] == {
            "kind": "basicGroup", "link": old, "can_reuse": True, "can_rotate": True}
        proof = hashlib.sha256(old.encode()).hexdigest()
        def dispatched():
            raise AssertionError('stale proof reached native write')
        latest = changed
        with pytest.raises(InvalidParams, match='changed'):
            await value.group_invite(-10, True, dispatched, proof)
        with pytest.raises(InvalidParams, match='Review'):
            await value.group_invite(-10, True, dispatched, proof)
        assert [opcode for opcode, _ in trace] == [Opcode.CHAT_INFO] * 2
        latest = old
        await value.get_chat(-10)
        result = await value.group_invite(-10, True, lambda: None, proof)
        assert result == changed
        assert trace[-1] == (Opcode.CHAT_UPDATE, {"chatId": -10, "revokePrivateLink": True})

    asyncio.run(run())


@pytest.mark.parametrize("echo", [0, -1])
def test_max_mute_discovers_and_changes_only_an_explicit_native_setting(echo):
    async def run():
        trace = []

        async def invoke(opcode, payload):
            trace.append((opcode, payload))
            if opcode == Opcode.CHAT_INFO:
                return SimpleNamespace(payload={"chats": [CHAT]})
            return SimpleNamespace(payload={"chats": {"-10": {"dontDisturbUntil": echo}}})

        value = adapter(invoke)
        value._observe_chat_mute({"chats": {"-10": {"dontDisturbUntil": -1}, "-11": {"dontDisturbUntil": 0}}})
        observed = await value.get_chat(-10)
        assert observed.muted is True and observed.mute_until is None
        assert observed.ext["max"]["chat_settings"]["can_set_mute"]
        action = value.set_chat_mute(-10, 0, lambda: None)
        if echo != 0:
            with pytest.raises(PluginError, match="mute setting"):
                await action
            assert -10 not in value._chat_mute
        else:
            await action
            assert value._chat_mute[-10] == 0
        assert value._chat_mute[-11] == 0
        assert trace[-1] == (Opcode.CONFIG, {"settings": {"chats": {"-10": {"dontDisturbUntil": 0}}}})

    asyncio.run(run())
