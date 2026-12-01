"""ADR0065 wire prerequisite only: genuine received masks, no action proof."""
import asyncio
import copy
from datetime import timedelta
import struct

import pytest
from telethon import functions, types as tl
from telethon.extensions import BinaryReader

from group_permissions_native import receive
from stub import NOW
from telegram_plugin import permissions_wire as wire


def received_admin(mask):
    async def run():
        return await receive(struct.pack("<II", 0x5fb224d5, mask),
            functions.messages.GetFullChatRequest(chat_id=8))
    return asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("mask", [0, wire.ADMIN_MASK, *(1 << bit for bit in (*range(6), 7, *range(9, 21)))])
def test_received_admin_mask_all_nineteen_literal_flags(mask):
    value = received_admin(mask)
    assert type(value) is tl.ChatAdminRights
    assert len(wire.ADMIN_FIELDS) == 19
    assert wire.admin_evidence(value) == mask
    assert bytes(value) == struct.pack("<II", 0x5fb224d5, mask)
    for key, bit in wire.ADMIN_FIELDS.items():
        assert getattr(value, key) is bool(mask & (1 << bit))


@pytest.mark.parametrize("bit", [6, 8, *range(21, 32)])
def test_raw_unknown_admin_bits_through_production_rpc_receive_are_refused(bit):
    mask = (1 << bit) | (1 << 5)
    value = received_admin(mask)
    assert value.invite_users is True
    assert value._ch_admin_permissions_wire[1:] == (id(value), mask)
    assert bytes(value) == struct.pack("<II", 0x5fb224d5, 1 << 5)
    assert bytes(value) != struct.pack("<II", 0x5fb224d5, mask)
    assert wire.admin_evidence(value) is None


@pytest.mark.parametrize("key", list(wire.ADMIN_FIELDS))
@pytest.mark.parametrize("invalid", [None, 0, 1, "true"])
def test_every_admin_flag_requires_literal_boolean_even_when_bytes_match(key, invalid):
    # Pinned Telethon 1.46.0 ChatAdminRights._bytes clears optional true flags
    # only for None or literal False; integer 0 still serializes the set bit.
    mask = 0 if invalid is None else 1 << wire.ADMIN_FIELDS[key]
    value = received_admin(mask)
    before = struct.pack("<II", 0x5fb224d5, mask)
    assert getattr(value, key) is (invalid is not None)
    assert bytes(value) == before and wire.admin_evidence(value) == mask
    setattr(value, key, invalid)
    assert bytes(value) == before
    assert wire.admin_evidence(value) is None


@pytest.mark.parametrize("defect", ["copy", "deepcopy", "constructed", "stolen", "changed", "missing-proof",
    "missing-field", "extra-field", "wrong-token", "wrong-shape", "bad-mask"])
def test_exact_object_shape_provenance_and_later_mutation(defect):
    value = received_admin(1 << 5)
    if defect == "copy": value = copy.copy(value)
    elif defect == "deepcopy": value = copy.deepcopy(value)
    elif defect in ("constructed", "stolen"):
        other = tl.ChatAdminRights(**{key: key == "invite_users" for key in wire.ADMIN_FIELDS})
        if defect == "stolen": other._ch_admin_permissions_wire = value._ch_admin_permissions_wire
        value = other
    elif defect == "changed": value.invite_users = False
    elif defect == "missing-proof": del value._ch_admin_permissions_wire
    elif defect == "missing-field": del value.manage_welcome_messages
    elif defect == "extra-field": value.future_flag = False
    elif defect == "wrong-token": value._ch_admin_permissions_wire = (object(), id(value), 1 << 5)
    elif defect == "wrong-shape": value._ch_admin_permissions_wire = list(value._ch_admin_permissions_wire)
    else: value._ch_admin_permissions_wire = (wire._ADMIN_TOKEN, id(value), True)
    assert wire.admin_evidence(value) is None


@pytest.mark.parametrize("defect", ["missing", "decoder", "registry", "class", "constructor", "version", "layer"])
def test_incompatible_decoder_integration_invalidates_existing_evidence(monkeypatch, defect):
    value = received_admin(0)
    assert wire.admin_evidence(value) == 0
    if defect == "missing": monkeypatch.setattr(wire, "_ADMIN_INSTALLED", None)
    elif defect == "decoder":
        monkeypatch.setattr(tl.ChatAdminRights, "from_reader", classmethod(lambda cls, reader: value))
    elif defect == "registry": monkeypatch.setitem(wire.tlobjects, 0x5fb224d5, tl.PeerUser)
    elif defect == "class": monkeypatch.setattr(tl, "ChatAdminRights", tl.PeerUser)
    elif defect == "constructor": monkeypatch.setattr(tl.ChatAdminRights, "CONSTRUCTOR_ID", 0)
    elif defect == "version": monkeypatch.setattr(wire, "__version__", "1.46.1")
    else: monkeypatch.setattr(wire, "LAYER", 234)
    assert wire.admin_evidence(value) is None


def test_admin_install_is_pinned_and_one_time(monkeypatch):
    installed = tl.ChatAdminRights.from_reader.__func__
    wire._install_admin()
    assert tl.ChatAdminRights.from_reader.__func__ is installed
    assert wire._ADMIN_INSTALLED is installed
    # A source mismatch cannot install or confer proof, even with exact bytes.
    monkeypatch.setattr(wire, "_ADMIN_INSTALLED", None)
    monkeypatch.setattr(wire.inspect, "getsource", lambda value: "incompatible decoder")
    wire._install_admin()
    assert tl.ChatAdminRights.from_reader.__func__ is installed
    assert wire._ADMIN_INSTALLED is None
    assert wire.admin_evidence(received_admin(0)) is None


def test_other_reader_types_remain_readable_without_admin_attestation():
    class OtherReader(BinaryReader):
        pass
    body = struct.pack("<II", 0x5fb224d5, 1 << 5)
    value = OtherReader(body).tgread_object()
    assert bytes(value) == body and value.invite_users is True
    assert wire.admin_evidence(value) is None

    class OtherRights(tl.ChatAdminRights):
        pass
    value = OtherRights.from_reader(BinaryReader(body[4:]))
    assert type(value) is OtherRights and bytes(value) == body
    assert wire.admin_evidence(value) is None


@pytest.mark.parametrize("mask", [0, wire.MASK, 1 << 10])
@pytest.mark.parametrize("until", [0, -1, 1, 2**31 - 1])
def test_banned_mask_date_and_unrelated_reads_are_unchanged(mask, until):
    async def run():
        body = struct.pack("<IIi", 0x9f120418, mask, until)
        value = await receive(body, functions.messages.GetFullChatRequest(chat_id=8))
        assert wire.evidence(value) == (mask, until)
        assert value.until_date.timestamp() == until and bytes(value) == body
        assert wire.admin_evidence(value) is None
        peer = tl.PeerUser(user_id=17)
        result = await receive(bytes(peer), functions.messages.GetFullChatRequest(chat_id=8))
        assert type(result) is tl.PeerUser and bytes(result) == bytes(peer)
        assert not hasattr(result, "_ch_admin_permissions_wire")
    asyncio.run(asyncio.wait_for(run(), 5))


def test_nested_group_self_target_and_ack_admin_rights_keep_separate_banned_provenance():
    async def run():
        def admin(user_id, mask, own=False):
            return tl.ChannelParticipantAdmin(user_id=user_id, promoted_by=99, date=NOW,
                admin_rights=tl.ChatAdminRights(**{key: bool(mask & (1 << bit)) for key, bit in wire.ADMIN_FIELDS.items()}),
                is_self=True if own else None, inviter_id=99 if own else None, can_edit=not own)

        group = tl.Channel(id=8, title="Synthetic", photo=tl.ChatPhotoEmpty(), date=NOW,
            access_hash=1, megagroup=True, admin_rights=tl.ChatAdminRights(invite_users=True),
            default_banned_rights=tl.ChatBannedRights(until_date=NOW + timedelta(seconds=3), change_info=True),
            banned_rights=tl.ChatBannedRights(until_date=NOW + timedelta(seconds=7), invite_users=True))
        for own in (False, True):
            body = bytes(tl.channels.ChannelParticipant(participant=admin(100 if own else 17, 1 << 9, own),
                chats=[group], users=[]))
            result = await receive(body, functions.channels.GetParticipantRequest(
                channel=tl.InputChannel(channel_id=8, access_hash=1), participant=tl.InputPeerSelf()))
            assert wire.admin_evidence(result.participant.admin_rights) == 1 << 9
            assert wire.admin_evidence(result.chats[0].admin_rights) == 1 << 5
            assert wire.evidence(result.chats[0].default_banned_rights) == (1 << 10, int(NOW.timestamp()) + 3)
            assert wire.evidence(result.chats[0].banned_rights) == (1 << 15, int(NOW.timestamp()) + 7)
        event = tl.UpdateChannelParticipant(channel_id=8, date=NOW, actor_id=100, user_id=17, qts=1,
            prev_participant=admin(17, 1 << 5), new_participant=admin(17, 1 << 7))
        result = await receive(bytes(tl.Updates(updates=[event], users=[], chats=[group], date=NOW, seq=1)),
            functions.channels.GetParticipantRequest(channel=tl.InputChannel(channel_id=8, access_hash=1),
                participant=tl.InputPeerSelf()))
        assert wire.admin_evidence(result.updates[0].prev_participant.admin_rights) == 1 << 5
        assert wire.admin_evidence(result.updates[0].new_participant.admin_rights) == 1 << 7
        assert wire.admin_evidence(result.chats[0].admin_rights) == 1 << 5
    asyncio.run(asyncio.wait_for(run(), 5))
