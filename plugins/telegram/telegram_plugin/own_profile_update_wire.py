"""Finite layer233 own-profile request/full-self pins, derived from primary AST.

Unfamiliar optional full-profile object variants refuse, never cached fallback.
"""
import hashlib
import inspect
from datetime import datetime, timedelta
from contact_hub_sdk import errors as rpc
from telethon import functions, types as tl
from telethon.tl.alltlobjects import tlobjects
from . import group_create_wire as base, profile_photo_wire as photo, raw_transport

_EXTRA = {
    functions.account.UpdateProfileRequest: ('first_name', 'last_name', 'about'),
    tl.users.UserFull: ('full_user', 'chats', 'users'),
    tl.PeerSettings: ('report_spam', 'add_contact', 'block_contact', 'share_contact', 'need_contacts_exception', 'report_geo', 'autoarchived', 'invite_members', 'request_chat_broadcast', 'business_bot_paused', 'business_bot_can_reply', 'geo_distance', 'request_chat_title', 'request_chat_date', 'business_bot_id', 'business_bot_manage_url', 'charge_paid_message_stars', 'registration_month', 'phone_country', 'name_change_date', 'photo_change_date'),
    tl.NotificationSoundDefault: (),
    tl.NotificationSoundNone: (),
    tl.NotificationSoundLocal: ('title', 'data'),
    tl.NotificationSoundRingtone: ('id',),
    tl.Birthday: ('day', 'month', 'year'),
}
_PINS = (
    (functions.account.UpdateProfileRequest, 0x78515775, '_bytes', 'b4f2dfa193d841f4e8e91e77c7f44a2cbb52d12cccd8203b3d43abc13c173280'),
    (functions.account.UpdateProfileRequest, 0x78515775, 'from_reader', '391800c398eb507616f465966699feb26e16d45ee5b94722bb0d688c0082aaf4'),
    (tl.users.UserFull, 0x3b6d152e, '_bytes', '892da5d453837393dd9f6ada24a15ccfeac597de3b91d25b0be13ae07046cbdf'),
    (tl.users.UserFull, 0x3b6d152e, 'from_reader', '363dd23950b33782d22d2b6bbeffa749f0710df65ae496cd86a54f655a396e26'),
    (tl.PeerSettings, 0xf47741f7, '_bytes', '0315b5e70e43ee7597519367851a1c2cae29630af91aff3154d4b52ef389c55f'),
    (tl.PeerSettings, 0xf47741f7, 'from_reader', '78aa4c91db939810e5cba3e0894e32eb7f26dc5d450507212d731ef4c2508a61'),
    (tl.NotificationSoundDefault, 0x97e8bebe, '_bytes', '8887a260146972384ce7babf07a38f9bad2cddffcf9fc30e8705b28536737406'),
    (tl.NotificationSoundDefault, 0x97e8bebe, 'from_reader', 'd9ea07861f1f71068fe7a5eff4593ba197b195ddbe27ea7ab371392075608bf4'),
    (tl.NotificationSoundNone, 0x6f0c34df, '_bytes', '9a15545c6628365bd5cf350ad88ac98d8a4955eff417350fdf2678b8236bb5b0'),
    (tl.NotificationSoundNone, 0x6f0c34df, 'from_reader', 'd9ea07861f1f71068fe7a5eff4593ba197b195ddbe27ea7ab371392075608bf4'),
    (tl.NotificationSoundLocal, 0x830b9ae4, '_bytes', '335a9a1fab24ee9bb120376be03542978e50322ee7ecec25bb846067bfd6afc4'),
    (tl.NotificationSoundLocal, 0x830b9ae4, 'from_reader', '3be4c10d853dd89c4c0f8bdfb15d2993aec65301836890ad5f6e272a02d3b678'),
    (tl.NotificationSoundRingtone, 0xff6c8049, '_bytes', '8f64ee6f5091e94cb33233f9f08e147fa8480abafb9a513dc461744b6f9c3707'),
    (tl.NotificationSoundRingtone, 0xff6c8049, 'from_reader', '1936c711279659d0285cb31c21d3a3dd1ee317c1d2b4673bdbc7768679ba7164'),
    (tl.Birthday, 0x6c8e1e06, '_bytes', '77989e9400f5403b09ae51d055fdf708a9ab80062da210b3e2046d79d5cc39d2'),
    (tl.Birthday, 0x6c8e1e06, 'from_reader', '8ed4549e17245e58f01a56025f6129ebd3afaba954ccf233e316ff77093b9d66'),
)
_BOOLS = {
    tl.UserFull: ('blocked', 'phone_calls_available', 'phone_calls_private', 'can_pin_message', 'has_scheduled', 'video_calls_available', 'voice_messages_forbidden', 'translations_disabled', 'stories_pinned_available', 'blocked_my_stories_from', 'wallpaper_overridden', 'contact_require_premium', 'read_dates_private', 'sponsored_enabled', 'can_view_revenue', 'bot_can_manage_emoji_status', 'display_gifts_button', 'noforwards_my_enabled', 'noforwards_peer_enabled', 'unofficial_security_risk'),
    tl.PeerSettings: ('report_spam', 'add_contact', 'block_contact', 'share_contact', 'need_contacts_exception', 'report_geo', 'autoarchived', 'invite_members', 'request_chat_broadcast', 'business_bot_paused', 'business_bot_can_reply'),
    tl.PeerNotifySettings: ('show_previews', 'silent', 'stories_muted', 'stories_hide_sender'),
}
def _fn(value):
    return getattr(value, "__func__", value)
_IMPLEMENTATIONS = tuple((cls, cid, name, _fn(getattr(cls, name)), _fn(getattr(cls, name)).__code__)
    for cls, cid, name, sha in _PINS)
_ALIASES = ((functions.account, "UpdateProfileRequest", functions.account.UpdateProfileRequest),
    (tl.users, "UserFull", tl.users.UserFull),
    *((tl, cls.__name__, cls) for cls in _EXTRA if cls not in (functions.account.UpdateProfileRequest, tl.users.UserFull)))
try:
    _SOURCES_VALID = all(hashlib.sha256(inspect.getsource(getattr(cls, name)).encode()).hexdigest() == sha
        for cls, cid, name, sha in _PINS)
except (OSError, TypeError, AttributeError):
    _SOURCES_VALID = False

def pinned():
    return (base.pinned() and photo.pinned() and raw_transport.pinned() and _SOURCES_VALID
        and all(getattr(ns, name, None) is cls for ns, name, cls in _ALIASES)
        and all(cls.CONSTRUCTOR_ID == cid and tlobjects.get(cid) is cls
            and _fn(getattr(cls, name)) is fn and fn.__code__ is code
            for cls, cid, name, fn, code in _IMPLEMENTATIONS))

def fail():
    return rpc.NotSupported("This complete original self profile is unsupported.", capability="profile.edit")

def validate(value):
    # Iterative bounded whole-object validation after original lossless receive.
    shapes = {**base._SHAPES, **{c: tuple(k for k, _ in v) for c, v in photo._FIELDS.items()}, **_EXTRA}
    todo = [(value, 0)]; nodes = 0
    while todo:
        item, depth = todo.pop(); nodes += 1
        if nodes > 16384 or depth > 16: raise fail()
        if item is None: continue
        if type(item) is bool: continue
        if type(item) is int:
            if not -(2**63) <= item < 2**63: raise fail()
        elif type(item) is str:
            if len(item.encode("utf-8")) > 32768 or "\0" in item: raise fail()
        elif type(item) is bytes:
            if len(item) > 512*1024: raise fail()
        elif type(item) is datetime:
            if item.utcoffset() != timedelta(0) or item.microsecond or not -(2**31) <= item.timestamp() < 2**31: raise fail()
        elif type(item) is list:
            if len(item) > 256: raise fail()
            todo.extend((v, depth+1) for v in item)
        else:
            cls = type(item); fields = shapes.get(cls)
            if fields is None or set(vars(item)) != set(fields): raise fail()
            for k in _BOOLS.get(cls, ()):
                if type(getattr(item,k)) is not bool and not (cls is tl.PeerNotifySettings and getattr(item,k) is None): raise fail()
            if cls is tl.User:
                photo.validate(item)
            todo.extend((getattr(item,k), depth+1) for k in fields)
    return value
