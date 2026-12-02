"""Pinned layer233 join serializers/receivers. Syntax is never authority."""
import hashlib
import inspect
from telethon import functions, types as tl
from telethon.tl.alltlobjects import tlobjects
from . import raw_transport, group_create_wire as creation_wire

_SHAPES = {
    tl.Channel: ('id', 'title', 'photo', 'date', 'creator', 'left', 'broadcast', 'verified', 'megagroup', 'restricted', 'signatures', 'min', 'scam', 'has_link', 'has_geo', 'slowmode_enabled', 'call_active', 'call_not_empty', 'fake', 'gigagroup', 'noforwards', 'join_to_send', 'join_request', 'forum', 'stories_hidden', 'stories_hidden_min', 'stories_unavailable', 'signature_profiles', 'autotranslation', 'broadcast_messages_allowed', 'monoforum', 'forum_tabs', 'in_news', 'forum_sidebar', 'access_hash', 'username', 'restriction_reason', 'admin_rights', 'banned_rights', 'default_banned_rights', 'participants_count', 'usernames', 'stories_max_id', 'color', 'profile_color', 'emoji_status', 'level', 'subscription_until_date', 'bot_verification_icon', 'send_paid_messages_stars', 'linked_monoforum_id', 'linked_community_id', 'pinned_msg_id'),
    tl.ChannelFull: ('id', 'about', 'read_inbox_max_id', 'read_outbox_max_id', 'unread_count', 'chat_photo', 'notify_settings', 'bot_info', 'pts', 'can_view_participants', 'can_set_username', 'can_set_stickers', 'hidden_prehistory', 'can_set_location', 'has_scheduled', 'can_view_stats', 'blocked', 'can_delete_channel', 'antispam', 'participants_hidden', 'translations_disabled', 'stories_pinned_available', 'view_forum_as_messages', 'restricted_sponsored', 'can_view_revenue', 'paid_media_allowed', 'can_view_stars_revenue', 'paid_reactions_available', 'stargifts_available', 'paid_messages_available', 'has_welcome_messages', 'participants_count', 'admins_count', 'kicked_count', 'banned_count', 'online_count', 'exported_invite', 'migrated_from_chat_id', 'migrated_from_max_id', 'pinned_msg_id', 'stickerset', 'available_min_id', 'folder_id', 'linked_chat_id', 'location', 'slowmode_seconds', 'slowmode_next_send_date', 'stats_dc', 'call', 'ttl_period', 'pending_suggestions', 'groupcall_default_join_as', 'theme_emoticon', 'requests_pending', 'recent_requesters', 'default_send_as', 'available_reactions', 'reactions_limit', 'stories', 'wallpaper', 'boosts_applied', 'boosts_unrestrict', 'emojiset', 'bot_verification', 'stargifts_count', 'send_paid_messages_stars', 'main_tab', 'guard_bot_id', 'share_theme'),
    tl.ChatInvite: ('title', 'photo', 'participants_count', 'color', 'channel', 'broadcast', 'public', 'megagroup', 'request_needed', 'verified', 'scam', 'fake', 'can_refulfill_subscription', 'about', 'participants', 'subscription_pricing', 'subscription_form_id', 'bot_verification'),
    tl.ChatInviteAlready: ('chat',),
    tl.ChatInvitePeek: ('chat', 'expires'),
    tl.ChannelParticipant: ('user_id', 'date', 'subscription_until_date', 'rank'),
    tl.ChannelParticipantSelf: ('user_id', 'inviter_id', 'date', 'via_request', 'subscription_until_date', 'rank'),
    tl.InputChannel: ('channel_id', 'access_hash'),
    tl.InputPeerSelf: (),
    tl.PeerChannel: ('channel_id',),
    tl.MessageActionChatJoinedByLink: ('inviter_id',),
    tl.UpdateNewChannelMessage: ('message', 'pts', 'pts_count'),
    tl.ChatPhoto: ('photo_id', 'dc_id', 'has_video', 'stripped_thumb'),
    tl.ChatPhotoEmpty: (),
    tl.Photo: ('id', 'access_hash', 'file_reference', 'date', 'sizes', 'dc_id', 'has_stickers', 'video_sizes'),
    tl.PhotoEmpty: ('id',),
    tl.messages.ChatInviteJoinResultOk: ('updates',),
    functions.messages.CheckChatInviteRequest: ('hash',),
    functions.messages.ImportChatInviteRequest: ('hash',),
    functions.channels.GetFullChannelRequest: ('channel',),
    functions.channels.GetParticipantRequest: ('channel', 'participant'),
    tl.channels.ChannelParticipant: ('participant', 'chats', 'users'),
}
_PINS = (
    (tl.Channel, 0x7ad15240, '_bytes', '5b4fc54065fdf364c88dbb6ea814cf0a4e35bf41111ac135df74f610db1cef94'),
    (tl.Channel, 0x7ad15240, 'from_reader', '396fd8e7a956adfe8a99dedb3ab4645b1ec3dc48049fc8a50eddf6861cbf4553'),
    (tl.ChannelFull, 0xc4c4dd40, '_bytes', '3d4ccf8d06e0d43fe0355e27b1743f4b32dbb89443e57044c0c56c6e1b7766ad'),
    (tl.ChannelFull, 0xc4c4dd40, 'from_reader', '3ccbf344c26c7a5fce584bac34be1059a9d00944bee9e2ba21410dd6e0168a18'),
    (tl.ChatInvite, 0x5c9d3702, '_bytes', 'a6e2bb48a1906e8706bcc25a370cc61edcc08d965a1b1fae43e0a4c5406fbe66'),
    (tl.ChatInvite, 0x5c9d3702, 'from_reader', '35033f55fe562d4d7907c07c25166de94e21cfcc408cbd811dfd6d226e6e0157'),
    (tl.ChatInviteAlready, 0x5a686d7c, '_bytes', '63469a661398ba42eb4ffd099fad82c422c60bd371626b82da2e68176ef5b630'),
    (tl.ChatInviteAlready, 0x5a686d7c, 'from_reader', 'b40e7d8e657bd8e5bb051aefa3d40a0cdf401362c1da989b358e6db0b0060498'),
    (tl.ChatInvitePeek, 0x61695cb0, '_bytes', 'd4c1cab9630393ab31fa81a45781385a7ddc52209af502ac3afc369e99342dd2'),
    (tl.ChatInvitePeek, 0x61695cb0, 'from_reader', 'fd0dce2843e001753e04a1dfb0c00563a448f5a0ee50ecbc4889d6491d817212'),
    (tl.ChannelParticipant, 0x1bd54456, '_bytes', 'e122be46689d15461534d42d00bbe1e497893ab7cd00a76840ad9ba2c1d25064'),
    (tl.ChannelParticipant, 0x1bd54456, 'from_reader', 'a8045f645c1b2ff6860e7f2f6a1917c07173666eeb27bcba35fb446f0e7d8172'),
    (tl.ChannelParticipantSelf, 0xa9478a1a, '_bytes', '50e315ed5a16141a469170ffcd184586e136ffcb9b2498d1360b98f8ecea300e'),
    (tl.ChannelParticipantSelf, 0xa9478a1a, 'from_reader', 'a3150cae917a615271083a23df0c10f3f7ee52795126d06610c16b149fb91983'),
    (tl.InputChannel, 0xf35aec28, '_bytes', '514accb1c04333f7983f11a38b72054ce067265fde40500127f74c4d962b9095'),
    (tl.InputChannel, 0xf35aec28, 'from_reader', '48627130245bdf976f586bdb2f17f34941137133dbc678b3c89a2a509103774f'),
    (tl.InputPeerSelf, 0x7da07ec9, '_bytes', 'f7d3763beeee2ac832d58a673b149c1168f347bae825656237f19f2c0496dc2c'),
    (tl.InputPeerSelf, 0x7da07ec9, 'from_reader', 'd9ea07861f1f71068fe7a5eff4593ba197b195ddbe27ea7ab371392075608bf4'),
    (tl.PeerChannel, 0xa2a5371e, '_bytes', '425a76f5dc103b3372c7c4356164092d2daf09a23fb1c9fc0410593c70c2a396'),
    (tl.PeerChannel, 0xa2a5371e, 'from_reader', 'ec8d1f2510980bc2e92a29e624ef34209837341aa8c7cd748f26d2d51757692e'),
    (tl.MessageActionChatJoinedByLink, 0x31224c3, '_bytes', '463eebe32c97cae557e29a86f9a632d1d6bd2e38d7ba68a73fcb0e329a9c246f'),
    (tl.MessageActionChatJoinedByLink, 0x31224c3, 'from_reader', 'f9cb4e48a8e9853d296a19a88e1b2a22087ebde3a99a88b954c92f3767a853ba'),
    (tl.UpdateNewChannelMessage, 0x62ba04d9, '_bytes', 'e309e7e8539b3ccf6ac147186528bc56909d626494ab8581ad2b8728234b911b'),
    (tl.UpdateNewChannelMessage, 0x62ba04d9, 'from_reader', '092635c8057a79303d208a03ea1381588d32e5e08a764741f9a8a1d4e0cfd9c5'),
    (tl.ChatPhoto, 0x1c6e1c11, '_bytes', '4982e7c2eb82301e9c56ef5e6aea48c25fdf42c15e840f52939de663e27755f1'),
    (tl.ChatPhoto, 0x1c6e1c11, 'from_reader', '65997b5d79ed09a38abd70a32e86a0cbe83fb4366e81d37cc7af74c4091e04a0'),
    (tl.ChatPhotoEmpty, 0x37c1011c, '_bytes', '64436c145d3c37acfc3f2176b9270669cea03c4339c690f4894fa303786dad3d'),
    (tl.ChatPhotoEmpty, 0x37c1011c, 'from_reader', 'd9ea07861f1f71068fe7a5eff4593ba197b195ddbe27ea7ab371392075608bf4'),
    (tl.Photo, 0xfb197a65, '_bytes', '702ebc24dce437af97cd190b1d8b7de23cfde0f8814002ee3ddf9dbdd8ed38ef'),
    (tl.Photo, 0xfb197a65, 'from_reader', '7a977422c228497841413c22cf3a45f044178ad6f08ad63dcf522b525c9b8aee'),
    (tl.PhotoEmpty, 0x2331b22d, '_bytes', '93e00f63bd774e2e90e8d8e97576df8731a1da02faf83e777fdcf82754acc413'),
    (tl.PhotoEmpty, 0x2331b22d, 'from_reader', '1936c711279659d0285cb31c21d3a3dd1ee317c1d2b4673bdbc7768679ba7164'),
    (tl.messages.ChatInviteJoinResultOk, 0x445663a7, '_bytes', '85ff1882a2fd94442475d2293bbdac96ef21dfcfd682ba9461803e4033303e34'),
    (tl.messages.ChatInviteJoinResultOk, 0x445663a7, 'from_reader', 'e819702daccee871e4de5cdd74103ef5e615ad87b7152a6f012121469c26fb9c'),
    (functions.messages.CheckChatInviteRequest, 0x3eadb1bb, '_bytes', '37f5da1cd8dba69d7f84ebc479c674e50bc044b39e1616f9f5513b0a623665e4'),
    (functions.messages.CheckChatInviteRequest, 0x3eadb1bb, 'from_reader', '7597dd9ade6845bfeddbe3743d37875945a67ba0f7844bfa109d674a5f8ebea9'),
    (functions.messages.ImportChatInviteRequest, 0xde91436e, '_bytes', '9466250ad2d65e626faa964dac1b6de026ffd826ca2acecf2080de2652048b8d'),
    (functions.messages.ImportChatInviteRequest, 0xde91436e, 'from_reader', '7597dd9ade6845bfeddbe3743d37875945a67ba0f7844bfa109d674a5f8ebea9'),
    (functions.channels.GetFullChannelRequest, 0x8736a09, '_bytes', '08bb768570ace6f8f4bdecf2786fd0a17134e6a5683c8816e9404e6b6fc2f149'),
    (functions.channels.GetFullChannelRequest, 0x8736a09, 'from_reader', 'dbd3808b65bdae6817e04eb06d04a3714547f6aedc59f64e053e3ea7d750991c'),
    (functions.channels.GetParticipantRequest, 0xa0ab6cc6, '_bytes', '8b97db0cf9c2f2c67fb2274909d1426c25ee3854163ffd65da01e088b42de792'),
    (functions.channels.GetParticipantRequest, 0xa0ab6cc6, 'from_reader', '737632d180e9bc9fc56d42504386988e5534fd9e90517f7ed1ef2bba80dd5b8e'),
    (tl.channels.ChannelParticipant, 0xdfb80317, '_bytes', '85c9378e1ce4a1e46b8f9c7deb4f69670c65f1f13f024630535deb2147e2d9ea'),
    (tl.channels.ChannelParticipant, 0xdfb80317, 'from_reader', '0d95aad7f46ea885b1464801ea2d07b804b6c308bafe988a232f18fc4c92033b'),
)
_ALIASES = (
    (tl, 'Channel', tl.Channel),
    (tl, 'ChannelFull', tl.ChannelFull),
    (tl, 'ChatInvite', tl.ChatInvite),
    (tl, 'ChatInviteAlready', tl.ChatInviteAlready),
    (tl, 'ChatInvitePeek', tl.ChatInvitePeek),
    (tl, 'ChannelParticipant', tl.ChannelParticipant),
    (tl, 'ChannelParticipantSelf', tl.ChannelParticipantSelf),
    (tl, 'InputChannel', tl.InputChannel),
    (tl, 'InputPeerSelf', tl.InputPeerSelf),
    (tl, 'PeerChannel', tl.PeerChannel),
    (tl, 'MessageActionChatJoinedByLink', tl.MessageActionChatJoinedByLink),
    (tl, 'UpdateNewChannelMessage', tl.UpdateNewChannelMessage),
    (tl, 'ChatPhoto', tl.ChatPhoto),
    (tl, 'ChatPhotoEmpty', tl.ChatPhotoEmpty),
    (tl, 'Photo', tl.Photo),
    (tl, 'PhotoEmpty', tl.PhotoEmpty),
    (tl.messages, 'ChatInviteJoinResultOk', tl.messages.ChatInviteJoinResultOk),
    (functions.messages, 'CheckChatInviteRequest', functions.messages.CheckChatInviteRequest),
    (functions.messages, 'ImportChatInviteRequest', functions.messages.ImportChatInviteRequest),
    (functions.channels, 'GetFullChannelRequest', functions.channels.GetFullChannelRequest),
    (functions.channels, 'GetParticipantRequest', functions.channels.GetParticipantRequest),
    (tl.channels, 'ChannelParticipant', tl.channels.ChannelParticipant),
)

def _implementation(value):
    return getattr(value, "__func__", value)


_PIN_IMPLEMENTATIONS = tuple((cls, cid, name, _implementation(getattr(cls, name)),
    _implementation(getattr(cls, name)).__code__) for cls, cid, name, sha in _PINS)
try:
    _SOURCES_VALID = all(hashlib.sha256(inspect.getsource(getattr(cls, name)).encode()).hexdigest() == sha
        for cls, cid, name, sha in _PINS)
except (OSError, TypeError, AttributeError):
    _SOURCES_VALID = False


def pinned():
    # Source is checked once; exact function AND code identities are rechecked
    # on every guard boundary without repeatedly tokenizing generated sources.
    return (raw_transport.pinned() and creation_wire.pinned() and _SOURCES_VALID
        and all(getattr(namespace, name, None) is cls for namespace, name, cls in _ALIASES) and all(
        cls.CONSTRUCTOR_ID == cid and tlobjects.get(cid) is cls
        and _implementation(getattr(cls, name)) is original and original.__code__ is code
        for cls, cid, name, original, code in _PIN_IMPLEMENTATIONS))


def shape(value, cls):
    if cls not in _SHAPES:
        return creation_wire.shape(value, cls)
    if type(value) is not cls or any(not hasattr(value, key) for key in _SHAPES[cls]):
        from .group_metadata import fail
        raise fail()
    return value

_FLAGS = {
    tl.Channel: ('creator', 'left', 'broadcast', 'verified', 'megagroup', 'restricted', 'signatures', 'min', 'scam', 'has_link', 'has_geo', 'slowmode_enabled', 'call_active', 'call_not_empty', 'fake', 'gigagroup', 'noforwards', 'join_to_send', 'join_request', 'forum', 'stories_hidden', 'stories_hidden_min', 'stories_unavailable', 'signature_profiles', 'autotranslation', 'broadcast_messages_allowed', 'monoforum', 'forum_tabs', 'in_news', 'forum_sidebar'),
    tl.ChannelFull: ('can_view_participants', 'can_set_username', 'can_set_stickers', 'hidden_prehistory', 'can_set_location', 'has_scheduled', 'can_view_stats', 'blocked', 'can_delete_channel', 'antispam', 'participants_hidden', 'translations_disabled', 'stories_pinned_available', 'view_forum_as_messages', 'restricted_sponsored', 'can_view_revenue', 'paid_media_allowed', 'can_view_stars_revenue', 'paid_reactions_available', 'stargifts_available', 'paid_messages_available', 'has_welcome_messages'),
    tl.ChatInvite: ('channel', 'broadcast', 'public', 'megagroup', 'request_needed', 'verified', 'scam', 'fake', 'can_refulfill_subscription'),
}

_FIELD_TYPES = {
    tl.Channel: {'id': ('int', False), 'title': ('str', False), 'date': ('datetime', True), 'creator': ('bool', True), 'left': ('bool', True), 'broadcast': ('bool', True), 'verified': ('bool', True), 'megagroup': ('bool', True), 'restricted': ('bool', True), 'signatures': ('bool', True), 'min': ('bool', True), 'scam': ('bool', True), 'has_link': ('bool', True), 'has_geo': ('bool', True), 'slowmode_enabled': ('bool', True), 'call_active': ('bool', True), 'call_not_empty': ('bool', True), 'fake': ('bool', True), 'gigagroup': ('bool', True), 'noforwards': ('bool', True), 'join_to_send': ('bool', True), 'join_request': ('bool', True), 'forum': ('bool', True), 'stories_hidden': ('bool', True), 'stories_hidden_min': ('bool', True), 'stories_unavailable': ('bool', True), 'signature_profiles': ('bool', True), 'autotranslation': ('bool', True), 'broadcast_messages_allowed': ('bool', True), 'monoforum': ('bool', True), 'forum_tabs': ('bool', True), 'in_news': ('bool', True), 'forum_sidebar': ('bool', True), 'access_hash': ('int', True), 'username': ('str', True), 'restriction_reason': ('list', True), 'participants_count': ('int', True), 'usernames': ('list', True), 'level': ('int', True), 'subscription_until_date': ('datetime', True), 'bot_verification_icon': ('int', True), 'send_paid_messages_stars': ('int', True), 'linked_monoforum_id': ('int', True), 'linked_community_id': ('int', True), 'pinned_msg_id': ('int', True)},
    tl.ChannelFull: {'id': ('int', False), 'about': ('str', False), 'read_inbox_max_id': ('int', False), 'read_outbox_max_id': ('int', False), 'unread_count': ('int', False), 'bot_info': ('list', False), 'pts': ('int', False), 'can_view_participants': ('bool', True), 'can_set_username': ('bool', True), 'can_set_stickers': ('bool', True), 'hidden_prehistory': ('bool', True), 'can_set_location': ('bool', True), 'has_scheduled': ('bool', True), 'can_view_stats': ('bool', True), 'blocked': ('bool', True), 'can_delete_channel': ('bool', True), 'antispam': ('bool', True), 'participants_hidden': ('bool', True), 'translations_disabled': ('bool', True), 'stories_pinned_available': ('bool', True), 'view_forum_as_messages': ('bool', True), 'restricted_sponsored': ('bool', True), 'can_view_revenue': ('bool', True), 'paid_media_allowed': ('bool', True), 'can_view_stars_revenue': ('bool', True), 'paid_reactions_available': ('bool', True), 'stargifts_available': ('bool', True), 'paid_messages_available': ('bool', True), 'has_welcome_messages': ('bool', True), 'participants_count': ('int', True), 'admins_count': ('int', True), 'kicked_count': ('int', True), 'banned_count': ('int', True), 'online_count': ('int', True), 'migrated_from_chat_id': ('int', True), 'migrated_from_max_id': ('int', True), 'pinned_msg_id': ('int', True), 'available_min_id': ('int', True), 'folder_id': ('int', True), 'linked_chat_id': ('int', True), 'slowmode_seconds': ('int', True), 'slowmode_next_send_date': ('datetime', True), 'stats_dc': ('int', True), 'ttl_period': ('int', True), 'pending_suggestions': ('list', True), 'theme_emoticon': ('str', True), 'requests_pending': ('int', True), 'recent_requesters': ('list', True), 'reactions_limit': ('int', True), 'boosts_applied': ('int', True), 'boosts_unrestrict': ('int', True), 'stargifts_count': ('int', True), 'send_paid_messages_stars': ('int', True), 'guard_bot_id': ('int', True)},
    tl.ChannelParticipant: {'user_id': ('int', False), 'date': ('datetime', True), 'subscription_until_date': ('datetime', True), 'rank': ('str', True)},
    tl.ChannelParticipantSelf: {'user_id': ('int', False), 'inviter_id': ('int', False), 'date': ('datetime', True), 'via_request': ('bool', True), 'subscription_until_date': ('datetime', True), 'rank': ('str', True)},
    tl.ChatInvite: {'title': ('str', False), 'participants_count': ('int', False), 'color': ('int', False), 'channel': ('bool', True), 'broadcast': ('bool', True), 'public': ('bool', True), 'megagroup': ('bool', True), 'request_needed': ('bool', True), 'verified': ('bool', True), 'scam': ('bool', True), 'fake': ('bool', True), 'can_refulfill_subscription': ('bool', True), 'about': ('str', True), 'participants': ('list', True), 'subscription_form_id': ('int', True)},
    tl.ChatPhoto: {'photo_id': ('int', False), 'dc_id': ('int', False), 'has_video': ('bool', True), 'stripped_thumb': ('bytes', True)},
    tl.Photo: {'id': ('int', False), 'access_hash': ('int', False), 'file_reference': ('bytes', False), 'date': ('datetime', True), 'sizes': ('list', False), 'dc_id': ('int', False), 'has_stickers': ('bool', True), 'video_sizes': ('list', True)},
    tl.PhotoEmpty: {'id': ('int', False)},
    tl.User: {'id': ('int', False), 'is_self': ('bool', True), 'contact': ('bool', True), 'mutual_contact': ('bool', True), 'deleted': ('bool', True), 'bot': ('bool', True), 'bot_chat_history': ('bool', True), 'bot_nochats': ('bool', True), 'verified': ('bool', True), 'restricted': ('bool', True), 'min': ('bool', True), 'bot_inline_geo': ('bool', True), 'support': ('bool', True), 'scam': ('bool', True), 'apply_min_photo': ('bool', True), 'fake': ('bool', True), 'bot_attach_menu': ('bool', True), 'premium': ('bool', True), 'attach_menu_enabled': ('bool', True), 'bot_can_edit': ('bool', True), 'close_friend': ('bool', True), 'stories_hidden': ('bool', True), 'stories_unavailable': ('bool', True), 'contact_require_premium': ('bool', True), 'bot_business': ('bool', True), 'bot_has_main_app': ('bool', True), 'bot_forum_view': ('bool', True), 'bot_forum_can_manage_topics': ('bool', True), 'bot_can_manage_bots': ('bool', True), 'bot_guestchat': ('bool', True), 'bot_guard': ('bool', True), 'bot_forum_sidebar': ('bool', True), 'access_hash': ('int', True), 'first_name': ('str', True), 'last_name': ('str', True), 'username': ('str', True), 'phone': ('str', True), 'bot_info_version': ('int', True), 'restriction_reason': ('list', True), 'bot_inline_placeholder': ('str', True), 'lang_code': ('str', True), 'usernames': ('list', True), 'bot_active_users': ('int', True), 'bot_verification_icon': ('int', True), 'send_paid_messages_stars': ('int', True), 'linked_community_id': ('int', True)},
}
