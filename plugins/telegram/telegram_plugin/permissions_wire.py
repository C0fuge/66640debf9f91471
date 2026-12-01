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

ADMIN_FIELDS = dict(zip(("change_info", "post_messages", "edit_messages", "delete_messages", "ban_users",
    "invite_users", "pin_messages", "add_admins", "anonymous", "manage_call", "other", "manage_topics",
    "post_stories", "edit_stories", "delete_stories", "manage_direct_messages", "manage_ranks",
    "manage_linked_peers", "manage_welcome_messages"), (*range(6), 7, *range(9, 21))))
ADMIN_MASK = sum(1 << bit for bit in ADMIN_FIELDS.values())
_ADMIN_SOURCE = "b89ed0afc8b581909a0adcd904e0f18df2acdd931da975d8980d6a54abd204d4"
_ADMIN_CLASS = tl.ChatAdminRights
_ADMIN_TOKEN = object()
_ADMIN_INSTALLED = None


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


def _install_admin():
    global _ADMIN_INSTALLED
    original = _ADMIN_CLASS.from_reader
    try:
        compatible = (__version__ == "1.46.0" and LAYER == 233
            and tl.ChatAdminRights is _ADMIN_CLASS
            and _ADMIN_CLASS.CONSTRUCTOR_ID == 0x5fb224d5
            and tlobjects.get(0x5fb224d5) is _ADMIN_CLASS
            and hashlib.sha256(inspect.getsource(original).encode()).hexdigest() == _ADMIN_SOURCE)
    except (OSError, TypeError):
        compatible = False
    if not compatible:
        return  # Keep ordinary reads, but never attest an incompatible decoder.

    def received(cls, reader):
        if cls is not _ADMIN_CLASS or type(reader) is not BinaryReader:
            return original.__func__(cls, reader)
        position = reader.tell_position()
        try:
            flags = reader.read_int(signed=False)
        finally:
            reader.set_position(position)
        value = original(reader)
        if type(value) is _ADMIN_CLASS:
            # Only bounded scalar provenance; no reader, body or request context.
            value._ch_admin_permissions_wire = (_ADMIN_TOKEN, id(value), flags)
        return value

    _ADMIN_CLASS.from_reader = classmethod(received)
    _ADMIN_INSTALLED = received


_install_admin()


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


def admin_evidence(value):
    """Return the lossless received admin mask for this exact object, or None.

    This witnesses only wire fidelity, never permission to perform an action.
    Constructed, detached and mutated rights cannot substitute for received ones.
    """
    if (type(value) is not _ADMIN_CLASS or tl.ChatAdminRights is not _ADMIN_CLASS
            or __version__ != "1.46.0" or LAYER != 233
            or _ADMIN_CLASS.CONSTRUCTOR_ID != 0x5fb224d5
            or _ADMIN_INSTALLED is None
            or getattr(_ADMIN_CLASS.from_reader, "__func__", None) is not _ADMIN_INSTALLED
            or tlobjects.get(0x5fb224d5) is not _ADMIN_CLASS):
        return None
    proof = getattr(value, "_ch_admin_permissions_wire", None)
    if (type(proof) is not tuple or len(proof) != 3
            or proof[0] is not _ADMIN_TOKEN or proof[1] != id(value)):
        return None
    mask = proof[2]
    if (type(mask) is not int or mask < 0 or mask > 0xffffffff or mask & ~ADMIN_MASK
            or set(vars(value)) != set(ADMIN_FIELDS) | {"_ch_admin_permissions_wire"}
            or any(type(getattr(value, key)) is not bool for key in ADMIN_FIELDS)):
        return None
    if bytes(value) != struct.pack("<II", 0x5fb224d5, mask):
        return None
    return mask
