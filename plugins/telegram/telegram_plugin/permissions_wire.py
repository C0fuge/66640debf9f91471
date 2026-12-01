"""Bounded provenance at Telethon's actual receive decoder, never wire capture.

Install once before clients start. BinaryReader.tgread_object (also used by the
separate MTProto receive task and RPC result reader) dispatches through the same
registered class. No caller context, request-local global swap, or reserialized
object is used as evidence. Unrelated decodes retain the pinned decoder behavior.
"""
import hashlib
import inspect
import struct

from telethon import __version__, types as tl
from telethon.extensions import BinaryReader
from telethon.tl.alltlobjects import LAYER, tlobjects

FIELDS = dict(zip(("view_messages", "send_messages", "send_media", "send_stickers", "send_gifs",
    "send_games", "send_inline", "embed_links", "send_polls", "change_info", "invite_users",
    "pin_messages", "manage_topics", "send_photos", "send_videos", "send_roundvideos", "send_audios",
    "send_voices", "send_docs", "send_plain", "edit_rank", "send_reactions", "manage_linked_peers"),
    (*range(9), 10, 15, *range(17, 29))))
MASK = sum(1 << bit for bit in FIELDS.values())
_SOURCE = "e2bb4c98b68dbb47d23b270c0cdcd3cef39a475fd5be64fb2194905a998ed58e"
_TOKEN = object()
_INSTALLED = None


def _install():
    global _INSTALLED
    original = tl.ChatBannedRights.from_reader
    try:
        compatible = (__version__ == "1.46.0" and LAYER == 233
            and tl.ChatBannedRights.CONSTRUCTOR_ID == 0x9f120418
            and tlobjects.get(0x9f120418) is tl.ChatBannedRights
            and hashlib.sha256(inspect.getsource(original).encode()).hexdigest() == _SOURCE)
    except (OSError, TypeError):
        compatible = False
    if not compatible:
        return  # Reads survive; no write proof is possible without this hook.

    def received(cls, reader):
        # Peek only the fixed eight-byte payload and restore the cursor before
        # delegating. No buffer or payload is retained. The generated decoder
        # remains responsible for decoding and errors on every constructor.
        position = reader.tell_position()
        try:
            flags, until = reader.read_int(signed=False), reader.read_int()
        finally:
            reader.set_position(position)
        value = original(reader)
        if cls is tl.ChatBannedRights and type(reader) is BinaryReader and type(value) is cls:
            value._ch_permissions_wire = (_TOKEN, id(value), flags, until)
        return value

    tl.ChatBannedRights.from_reader = classmethod(received)
    _INSTALLED = received


_install()


def evidence(value):
    """Return immutable scalar evidence only for this exact received object."""
    if (type(value) is not tl.ChatBannedRights or _INSTALLED is None
            or tl.ChatBannedRights.from_reader.__func__ is not _INSTALLED
            or tlobjects.get(0x9f120418) is not tl.ChatBannedRights):
        return None
    proof = getattr(value, "_ch_permissions_wire", None)
    if (type(proof) is not tuple or len(proof) != 4 or proof[0] is not _TOKEN or proof[1] != id(value)):
        return None
    _, _, mask, until = proof
    # The comparison detects mutations after receipt. Unknown bits cannot match
    # the pinned serializer, so they can never acquire losslessness evidence.
    if mask & ~MASK or bytes(value) != struct.pack("<IIi", 0x9f120418, mask, until):
        return None
    return mask, until
