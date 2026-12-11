"""Display metadata from exact locked TL service constructors."""
import pytest
from contact_hub_sdk.wire import to_wire
from telethon import types as tl
from telethon.extensions import BinaryReader

from stub import NOW
from telegram_plugin.mapping import message


def row(action, **changes):
    values = {"id": 71, "peer_id": tl.PeerChannel(8), "from_id": tl.PeerUser(17), "date": NOW}
    original = tl.MessageService(action=action, **(values | changes))
    raw = BinaryReader(bytes(original)).tgread_object()
    assert type(raw.action) is type(action)
    return to_wire(message(raw))


@pytest.mark.parametrize("action,expected", [
    (tl.MessageActionPhoneCall(9, reason=tl.PhoneCallDiscardReasonBusy()), {"video": False, "missed": True}),
    (tl.MessageActionPhoneCall(9, video=True, reason=tl.PhoneCallDiscardReasonMissed()), {"video": True, "missed": True}),
    (tl.MessageActionPhoneCall(9, reason=tl.PhoneCallDiscardReasonHangup(), duration=23),
     {"video": False, "missed": False, "seconds": 23}),
    (tl.MessageActionPhoneCall(9, duration=-1), {"video": False}),
    (tl.MessageActionConferenceCall(9, missed=True, video=True, duration=74,
                                    other_participants=[tl.PeerUser(17), tl.PeerUser(23), tl.PeerUser(23)]),
     {"missed": True, "video": True, "seconds": 74, "target_ids": ["23"]}),
    (tl.MessageActionConferenceCall(9, active=True, other_participants=[tl.PeerUser(23), tl.PeerChannel(23)]),
     {"missed": False, "video": False}),
])
def test_calls_only_copy_the_observed_native_flags_seconds_and_participants(action, expected):
    result = row(action)
    assert result["action"] == {"kind": "call", "actor_id": "17", **expected}
    assert "text" not in result and "media" not in result


@pytest.mark.parametrize("action,kind,targets", [
    (tl.MessageActionChatAddUser([17]), "joined", ["17"]),
    (tl.MessageActionChatAddUser([23, 24]), "joined", ["23", "24"]),
    (tl.MessageActionChatJoinedByLink(99), "joined", ["17"]),
    (tl.MessageActionChatJoinedByRequest(), "joined", ["17"]),
    (tl.MessageActionChatDeleteUser(17), "left", ["17"]),
    (tl.MessageActionChatDeleteUser(23), "left", ["23"]),
])
def test_membership_preserves_separate_original_actor_and_targets(action, kind, targets):
    assert row(action)["action"] == {"kind": kind, "actor_id": "17", "target_ids": targets}


def test_missing_or_unproven_join_actor_does_not_invent_self_or_inviter_as_target():
    for from_id in (None, tl.PeerChannel(8)):
        result = row(tl.MessageActionChatJoinedByLink(99), from_id=from_id)
        assert result["action"]["kind"] == "joined"
        assert "target_ids" not in result["action"]


@pytest.mark.parametrize("header,clickable", [
    (tl.MessageReplyHeader(reply_to_msg_id=48), True),
    (tl.MessageReplyHeader(reply_to_msg_id=48, reply_to_peer_id=tl.PeerChannel(8)), True),
    (tl.MessageReplyHeader(reply_to_msg_id=48, reply_to_peer_id=tl.PeerChannel(9)), False),
    (tl.MessageReplyHeader(reply_to_msg_id=48, reply_to_scheduled=True), False),
    (tl.MessageReplyHeader(reply_to_msg_id=48, reply_to_ephemeral=True), False),
    (None, False),
])
def test_pin_target_requires_a_same_peer_non_ephemeral_native_reply(header, clickable):
    result = row(tl.MessageActionPinMessage(), reply_to=header)
    expected = {"kind": "pinned", "actor_id": "17"}
    if clickable:
        expected["message_id"] = "48"
    assert result["action"] == expected


def test_unknown_native_actions_use_generic_label_and_custom_text_remains_bounded():
    unknown = row(tl.MessageActionGroupCall(tl.InputGroupCall(71, 72)))
    assert unknown["action"] == {"kind": "other", "actor_id": "17"}
    assert row(tl.MessageActionCustomAction("Literal action"))["action"]["text"] == "Literal action"
    assert "text" not in row(tl.MessageActionCustomAction("x" * 4097))["action"]
    literal = tl.Message(71, tl.PeerChannel(8), NOW, "busy call", from_id=tl.PeerUser(17))
    mapped = to_wire(message(BinaryReader(bytes(literal)).tgread_object()))
    assert mapped["text"] == "busy call" and "action" not in mapped
