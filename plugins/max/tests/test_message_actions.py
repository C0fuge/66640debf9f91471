"""Synthetic acknowledgment and scope checks for MAX message actions."""
import asyncio
from types import SimpleNamespace

import pytest
from contact_hub_sdk import PluginError
from pymax.protocol import Opcode

from max_plugin import message_actions
from test_account_groups import CHAT, adapter


MESSAGE = {"id": 20, "chatId": -10, "sender": 2, "time": 30, "type": "USER", "text": "fixture"}
POLL = {"_type": "POLL", "pollId": 40, "version": 2, "title": "Fixture question", "settings": 5,
        "answers": [{"answerId": 0, "text": "One"}, {"answerId": 1, "text": "Two"}], "state": {"total": 0}}


@pytest.mark.parametrize("ack", [1, 0])
def test_max_vote_publishes_only_the_selected_answer_returned_by_server(ack):
    async def run():
        trace = []

        async def invoke(opcode, payload):
            trace.append((opcode, payload))
            if opcode == Opcode.MSG_GET:
                return SimpleNamespace(payload={"chatId": -10, "messages": [dict(MESSAGE, attaches=[POLL])]})
            return SimpleNamespace(payload={"state": {"total": 1, "result": [
                {"answerId": ack, "voteCount": 1, "rate": 100, "options": 1}]}})

        op = message_actions.vote_poll(adapter(invoke), -10, 20, ["1"], lambda: None)
        if ack == 1:
            result = await op
            assert [choice.id for choice in result.poll.options if choice.chosen] == ["1"]
        else:
            with pytest.raises(PluginError, match="selected poll vote"):
                await op
        assert trace == [(Opcode.MSG_GET, {"chatId": -10, "messageIds": [20]}),
                         (Opcode.SEND_VOTE, {"chatId": -10, "messageId": 20, "pollId": 40, "answersIds": [1]})]

    asyncio.run(run())


@pytest.mark.parametrize("changed", [20, 21])
def test_max_pin_requires_typed_scope_and_exact_mutation_receipt(changed):
    async def run():
        trace = []
        scope = {"type": 1, "primaryId": -10}

        async def invoke(opcode, payload):
            trace.append((opcode, payload))
            if opcode == Opcode.MSG_GET:
                return SimpleNamespace(payload={"messages": [MESSAGE]})
            if opcode == Opcode.CHAT_INFO:
                return SimpleNamespace(payload={"chats": [CHAT]})
            return SimpleNamespace(payload={"pinnedMessagesState": {"chatId": scope, "lastAction": 0,
                "changedPinnedMessageIds": [changed], "changedPinnedMessageType": 1}})

        op = message_actions.change_pin(adapter(invoke), -10, 20, True, True, False, lambda: None)
        if changed != 20:
            with pytest.raises(PluginError, match="requested message pin"):
                await op
        else:
            await op
        assert trace[-1] == (242, {"chatId": scope, "action": 0, "notify": False, "messageIds": [20], "forMe": False})
        assert len(trace) == 3

    asyncio.run(run())


def test_reaction_acknowledgment_cannot_confirm_mismatching_emoji():
    info = {"yourReaction": "❤", "counters": [{"reaction": "👍", "count": 1}]}
    with pytest.raises(PluginError, match="conflicting viewer"):
        message_actions.reaction_rows(info)
    none = message_actions.reaction_rows({})
    assert none == []
