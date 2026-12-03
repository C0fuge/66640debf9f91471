"""Pinned layer233 finite DeleteHistory request and exact AffectedHistory receive.

Source pins were mechanically derived with stdlib AST from the private primary
Telethon1.46.0 audit copies; no dependency was imported to produce these pins.
"""
import hashlib
import inspect
from telethon import functions, types as tl
from telethon.tl.alltlobjects import tlobjects
from . import group_create_wire as base, raw_transport

_SHAPES = {
    tl.Message: ('id', 'peer_id', 'date', 'message', 'out', 'mentioned', 'media_unread', 'silent', 'post', 'from_scheduled', 'legacy', 'edit_hide', 'pinned', 'noforwards', 'invert_media', 'offline', 'video_processing_pending', 'paid_suggested_post_stars', 'paid_suggested_post_ton', 'from_id', 'from_boosts_applied', 'from_rank', 'saved_peer_id', 'fwd_from', 'via_bot_id', 'via_business_bot_id', 'guestchat_via_from', 'reply_to', 'media', 'reply_markup', 'entities', 'views', 'forwards', 'replies', 'edit_date', 'post_author', 'grouped_id', 'reactions', 'restriction_reason', 'ttl_period', 'quick_reply_shortcut_id', 'effect', 'factcheck', 'report_delivery_until_date', 'paid_message_stars', 'suggested_post', 'schedule_repeat_period', 'summary_from_language', 'rich_message'),
    tl.messages.AffectedHistory: ('pts', 'pts_count', 'offset'),
    tl.updates.State: ('pts', 'qts', 'date', 'seq', 'unread_count'),
    functions.messages.DeleteHistoryRequest: ('peer', 'max_id', 'just_clear', 'revoke', 'min_date', 'max_date'),
}
_PINS = (
    (tl.Message, 0x7600b9d3, '_bytes', 'c76ff881bcfef34937bf76e9a8e3b8496366432ed2ec7461fa0aff1020a3effa'),
    (tl.Message, 0x7600b9d3, 'from_reader', '258c93098d389f919da8d4bd917d7db450cce93894326615191438afe2665004'),
    (tl.messages.AffectedHistory, 0xb45c69d1, '_bytes', '64ef90b4360cf0bc9ab23b78d8bac265428207aac1af0bcb0bf41119005723d8'),
    (tl.messages.AffectedHistory, 0xb45c69d1, 'from_reader', 'ced93dcd725ea70edf59a20d7def55bdb86595336fdef9cbb5ceb74208f2a856'),
    (tl.updates.State, 0xa56c2a3e, '_bytes', '478a7de16b13dbca11d065f03a54ad54d14f716de7883f29dcd40df371648367'),
    (tl.updates.State, 0xa56c2a3e, 'from_reader', 'd0812c6c48bde31b96ff880f1ffdea0b20bf573a307ab3959b865e2371872cbb'),
    (functions.messages.DeleteHistoryRequest, 0xb08f922a, '_bytes', '8ab681b4d610e52af798afd7d3183e3698cd484cf3dc31d7dfd882f0c5c45517'),
    (functions.messages.DeleteHistoryRequest, 0xb08f922a, 'from_reader', '9fc3badb476c79305e5f22635ea42ac54f6f9b53aee4ac6489c5ad1e28075e8e'),
)
_ALIASES = (
    (tl, 'Message', tl.Message),
    (tl.messages, 'AffectedHistory', tl.messages.AffectedHistory),
    (tl.updates, 'State', tl.updates.State),
    (functions.messages, 'DeleteHistoryRequest', functions.messages.DeleteHistoryRequest),
)

def _implementation(value):
    return getattr(value, "__func__", value)

_IMPLEMENTATIONS = tuple((cls, cid, name, _implementation(getattr(cls, name)),
    _implementation(getattr(cls, name)).__code__) for cls, cid, name, sha in _PINS)
try:
    _SOURCES_VALID = all(hashlib.sha256(inspect.getsource(getattr(cls, name)).encode()).hexdigest() == sha
        for cls, cid, name, sha in _PINS)
except (OSError, TypeError, AttributeError):
    _SOURCES_VALID = False


def pinned():
    return (base.pinned() and raw_transport.pinned() and _SOURCES_VALID
        and all(getattr(ns, name, None) is cls for ns, name, cls in _ALIASES)
        and all(cls.CONSTRUCTOR_ID == cid and tlobjects.get(cid) is cls
            and _implementation(getattr(cls, name)) is original and original.__code__ is code
            for cls, cid, name, original, code in _IMPLEMENTATIONS))


def shape(value, cls):
    if cls not in _SHAPES:
        return base.shape(value, cls)
    if type(value) is not cls or any(not hasattr(value, key) for key in _SHAPES[cls]):
        from .group_metadata import fail
        raise fail()
    return value
