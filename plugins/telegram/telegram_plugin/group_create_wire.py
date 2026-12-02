"""Native opt-in raw four-member creation profile; frozen SDK stays open."""
import json
from dataclasses import dataclass

from contact_hub_sdk import errors as rpc
from contact_hub_sdk.group_create import raw_members, validate_wire
from contact_hub_sdk.transport import Connection, RequestContext

METHOD = "group.create"
PREVIEW = "group.preview_create"


def closed_json(text):
    def pairs(rows):
        result = {}
        for key, value in rows:
            if key in result:
                raise ValueError("duplicate creation field")
            result[key] = value
        return result
    return json.loads(text, object_pairs_hook=pairs,
        parse_constant=lambda value: (_ for _ in ()).throw(ValueError()))


def canonical_user(value):
    if (type(value) is not str or not value.isascii() or not value.isdecimal()
            or not value or value[0] == "0" or len(value) > 19 or not 0 < int(value) < 2**63):
        raise rpc.InvalidParams("Invalid original creation intent.")
    return int(value)


def params(value, method):
    keys = {"account_id", "title", "user_id"} if method == PREVIEW else {"account_id", "title", "user_ids", "kind"}
    if type(value) is not dict or set(value) != keys:
        raise rpc.InvalidParams("Invalid original creation intent.")
    values = [value["user_id"]] if method == PREVIEW else value["user_ids"]
    if (type(values) is not list or len(values) != 1
            or method == METHOD and (type(value["kind"]) is not str or value["kind"] != "group")):
        raise rpc.InvalidParams("Invalid original creation intent.")
    chosen = values[0]
    canonical_user(chosen)
    # Use the shared title predicate, including all unsafe bidi scalars.
    try:
        validate_wire("GroupPreviewCreateParams", {"account_id": value["account_id"], "title": value["title"], "user_id": chosen})
    except ValueError:
        raise rpc.InvalidParams("Invalid original creation intent.") from None
    return Intent(value["account_id"], value["title"], chosen)


@dataclass(frozen=True)
class Intent:
    account_id: str
    title: str
    user_id: str


class Boundary:
    """Runs on the original raw SDK frame before optional/default decoding.

    This grants no creation authority and emits no positive refusal detail.
    The genuine RequestContext and settled native job are separate requirements.
    """
    def __init__(self, conn, plugin=None):
        self.plugin = plugin
        self.conn, self.original = conn, conn._dispatch
        self.dispatch = self.receive
        conn._dispatch = self.dispatch

    def live(self):
        return (type(self.conn) is Connection and raw_transport.contains_dispatch(self.conn, self.dispatch)
                and not self.conn.closed and not self.conn._done_reading)

    def collides(self, fields):
        # Request and response ID spaces are independent. Even an invalid method
        # value is a request candidate; genuine opposite-direction replies pass.
        if not any(key == "method" for key, raw in fields):
            return False
        collided = False
        for key, raw in fields:
            if key != "id":
                continue
            try:
                rid = json.loads(raw)
            except (ValueError, RecursionError):
                continue
            # Python dictionary IDs alias int with integral float and bool. Check
            # those malformed candidates too; admission still requires strict int.
            entry = self.conn._inflight.get(rid) if type(rid) in (int, float, bool) else None
            if entry is None:
                continue
            _task, ctx = entry
            if (type(ctx) is not RequestContext or ctx.conn is not self.conn
                    or type(ctx.id) is not int or not 0 < ctx.id < 2**63
                    or ctx.method not in (METHOD, PREVIEW)
                    or self.conn._inflight.get(ctx.id) is not entry):
                continue
            collided = True
            # The actual SDK entry covers queued _serve, actual work, response
            # writing and its finally cleanup. Never replace it, cancel its task
            # or send another reply while any part of that interval remains.
            ctx._cancel.set()
            account = ctx.account
            if account is None and self.plugin is not None:
                aid = ctx.raw_params.get("account_id")
                account = self.plugin.accounts.get(aid) if type(aid) is str else None
            data = getattr(account, "data", None)
            work = data.get("chat_settings_work") if type(data) is dict else None
            if type(work) is dict:
                work["create_view"] = None
                timer = work.pop("create_timer", None)
                if timer is not None:
                    timer.cancel()
        return collided

    async def receive(self, line):
        try:
            text = line.decode("utf-8").rstrip("\r\n")
            fields = raw_members(text)
            if fields is None:
                return await self.original(line)
            # Inspect EVERY raw ID (including duplicate members and numeric
            # aliases) before method filtering, error responses or delegation.
            if self.collides(fields):
                return
            methods = [json.loads(raw) for key, raw in fields if key == "method"]
            if not any(value in (METHOD, PREVIEW) for value in methods):
                return await self.original(line)
            ids = [json.loads(raw) for key, raw in fields if key == "id"]
            rid = ids[-1] if ids and type(ids[-1]) is int and 0 < ids[-1] < 2**63 else None
            if len(text.encode("utf-8")) > 135168:
                raise ValueError()
            msg = closed_json(text)
            if (set(msg) != {"jsonrpc", "id", "method", "params"} or msg["jsonrpc"] != "2.0"
                    or type(msg["id"]) is not int or not 0 < msg["id"] < 2**63):
                raise ValueError()
            bodies = [raw for key, raw in fields if key == "params"]
            if len(bodies) != 1 or len(bodies[0].encode("utf-8")) > 131072:
                raise ValueError()
            params(msg["params"], msg["method"])
        except (ValueError, UnicodeError, RecursionError, TypeError, KeyError, rpc.PluginError):
            if any(value in (METHOD, PREVIEW) for value in locals().get("methods", ())):
                if self.plugin is not None:
                    from . import group_member_invite
                    for account in self.plugin.accounts.values():
                        work = account.data.get("chat_settings_work") or {}
                        for family in group_member_invite.FAMILIES:
                            work[family] = None
                        for key in ("invite_timer", "join_requests_timer", "photo_timer", "create_timer"):
                            timer = work.pop(key, None)
                            if timer is not None:
                                timer.cancel()
                await self.conn._respond(locals().get("rid"), error=rpc.InvalidParams("Invalid original creation intent."))
                return
            return await self.original(line)
        return await self.original(line)


# SHA256 from the private pinned 1.46.0/layer233 generated primary copies.
# Telethon patches MessageService construction; validate received fields.
import hashlib
import inspect
from telethon import functions, types as tl
from telethon.tl.alltlobjects import tlobjects
from . import raw_transport

_SHAPES = {
    tl.InputDialogPeer: ('peer',),
    tl.InputPeerChat: ('chat_id',),
    tl.InputPeerUser: ('user_id', 'access_hash'),
    tl.InputUser: ('user_id', 'access_hash'),
    tl.InputUserSelf: (),
    tl.PeerChat: ('chat_id',),
    tl.PeerUser: ('user_id',),
    tl.UpdateChatParticipants: ('participants',),
    tl.User: ('id', 'is_self', 'contact', 'mutual_contact', 'deleted', 'bot', 'bot_chat_history', 'bot_nochats', 'verified', 'restricted', 'min', 'bot_inline_geo', 'support', 'scam', 'apply_min_photo', 'fake', 'bot_attach_menu', 'premium', 'attach_menu_enabled', 'bot_can_edit', 'close_friend', 'stories_hidden', 'stories_unavailable', 'contact_require_premium', 'bot_business', 'bot_has_main_app', 'bot_forum_view', 'bot_forum_can_manage_topics', 'bot_can_manage_bots', 'bot_guestchat', 'bot_guard', 'bot_forum_sidebar', 'access_hash', 'first_name', 'last_name', 'username', 'phone', 'photo', 'status', 'bot_info_version', 'restriction_reason', 'bot_inline_placeholder', 'lang_code', 'emoji_status', 'usernames', 'stories_max_id', 'color', 'profile_color', 'bot_active_users', 'bot_verification_icon', 'send_paid_messages_stars', 'linked_community_id'),
    tl.UserFull: ('id', 'settings', 'notify_settings', 'common_chats_count', 'blocked', 'phone_calls_available', 'phone_calls_private', 'can_pin_message', 'has_scheduled', 'video_calls_available', 'voice_messages_forbidden', 'translations_disabled', 'stories_pinned_available', 'blocked_my_stories_from', 'wallpaper_overridden', 'contact_require_premium', 'read_dates_private', 'sponsored_enabled', 'can_view_revenue', 'bot_can_manage_emoji_status', 'display_gifts_button', 'noforwards_my_enabled', 'noforwards_peer_enabled', 'unofficial_security_risk', 'about', 'personal_photo', 'profile_photo', 'fallback_photo', 'bot_info', 'pinned_msg_id', 'folder_id', 'ttl_period', 'theme', 'private_forward_name', 'bot_group_admin_rights', 'bot_broadcast_admin_rights', 'wallpaper', 'stories', 'business_work_hours', 'business_location', 'business_greeting_message', 'business_away_message', 'business_intro', 'birthday', 'personal_channel_id', 'personal_channel_message', 'stargifts_count', 'starref_program', 'bot_verification', 'send_paid_messages_stars', 'disallowed_gifts', 'stars_rating', 'stars_my_pending_rating', 'stars_my_pending_rating_date', 'main_tab', 'saved_music', 'note', 'bot_manager_id', 'wallet_card', 'share_theme'),
    functions.users.GetFullUserRequest: ('id',),
    functions.users.GetUsersRequest: ('id',),
    functions.messages.CreateChatRequest: ('users', 'title', 'ttl_period'),
    functions.messages.GetDefaultHistoryTTLRequest: (),
    functions.messages.GetFullChatRequest: ('chat_id',),
    functions.messages.GetPeerDialogsRequest: ('peers',),
    tl.messages.ChatFull: ('full_chat', 'chats', 'users'),
    tl.messages.InvitedUsers: ('updates', 'missing_invitees'),
    tl.messages.PeerDialogs: ('dialogs', 'messages', 'chats', 'users', 'state'),
    tl.Chat: ('id', 'title', 'photo', 'participants_count', 'date', 'version', 'creator', 'left', 'deactivated', 'call_active', 'call_not_empty', 'noforwards', 'migrated_to', 'admin_rights', 'default_banned_rights'),
    tl.ChatFull: ('id', 'about', 'participants', 'notify_settings', 'can_set_username', 'has_scheduled', 'translations_disabled', 'has_welcome_messages', 'chat_photo', 'exported_invite', 'bot_info', 'pinned_msg_id', 'folder_id', 'call', 'ttl_period', 'groupcall_default_join_as', 'theme_emoticon', 'requests_pending', 'recent_requesters', 'available_reactions', 'reactions_limit'),
    tl.ChatParticipant: ('user_id', 'inviter_id', 'date', 'rank'),
    tl.ChatParticipantCreator: ('user_id', 'rank'),
    tl.ChatParticipants: ('chat_id', 'participants', 'version'),
    tl.ChatPhotoEmpty: (),
    tl.DefaultHistoryTTL: ('period',),
    tl.Dialog: ('peer', 'top_message', 'read_inbox_max_id', 'read_outbox_max_id', 'unread_count', 'unread_mentions_count', 'unread_reactions_count', 'unread_poll_votes_count', 'notify_settings', 'pinned', 'unread_mark', 'view_forum_as_messages', 'pts', 'draft', 'folder_id', 'ttl_period'),
    tl.MessageActionChatCreate: ('title', 'users'),
    tl.MessageService: ('id', 'peer_id', 'date', 'action', 'out', 'mentioned', 'media_unread', 'reactions_are_possible', 'silent', 'post', 'legacy', 'from_id', 'saved_peer_id', 'reply_to', 'reactions', 'ttl_period'),
    tl.MissingInvitee: ('user_id', 'premium_would_allow_invite', 'premium_required_for_pm'),
    tl.PeerNotifySettings: ('show_previews', 'silent', 'mute_until', 'ios_sound', 'android_sound', 'other_sound', 'stories_muted', 'stories_hide_sender', 'stories_ios_sound', 'stories_android_sound', 'stories_other_sound'),
    tl.PhotoEmpty: ('id',),
    tl.UpdateNewMessage: ('message', 'pts', 'pts_count'),
    tl.Updates: ('updates', 'users', 'chats', 'date', 'seq'),
    tl.UpdatesCombined: ('updates', 'users', 'chats', 'date', 'seq_start', 'seq'),
}
_PINS = (
    (tl.InputDialogPeer, 0xfcaafeb7, '_bytes', '5f0eae39146f2c90c58e67f8183101a71537e0105b194323295d376d5f925cc8'),
    (tl.InputDialogPeer, 0xfcaafeb7, 'from_reader', 'eee96a20666fa6ac8e33b89deb7f01f4064a908d4f2ec18eff0689c64ca2bf96'),
    (tl.InputPeerChat, 0x35a95cb9, '_bytes', 'b131576b257eaf082d81a67ca08da5ae5bc2f188e65cc5c66fd0f62410db84e0'),
    (tl.InputPeerChat, 0x35a95cb9, 'from_reader', '4fc2eada99d81293a9145135e345e4c27d9d8c060bde7585ff84384a50cbf392'),
    (tl.InputPeerUser, 0xdde8a54c, '_bytes', '835301ce5a1434a4cc15f5bcc6017039c0c7d98fbb5dbd1fb09b15b8f489d7fa'),
    (tl.InputPeerUser, 0xdde8a54c, 'from_reader', 'd0674ae12c7fb371d722e4383f5a14a72325924019d96cb4d4a16ac7573865f7'),
    (tl.InputUser, 0xf21158c6, '_bytes', '492d43de2002aae50ef36fe6e06ea99f4429ef90f84e10068a9821f4770b5af6'),
    (tl.InputUser, 0xf21158c6, 'from_reader', 'd0674ae12c7fb371d722e4383f5a14a72325924019d96cb4d4a16ac7573865f7'),
    (tl.InputUserSelf, 0xf7c1b13f, '_bytes', '9e5d630574e625fe1d25c16bf4a6c6f9a1488d3de45150ff62280a52f32e72cc'),
    (tl.InputUserSelf, 0xf7c1b13f, 'from_reader', 'd9ea07861f1f71068fe7a5eff4593ba197b195ddbe27ea7ab371392075608bf4'),
    (tl.PeerChat, 0x36c6019a, '_bytes', '06658f69acbec5ab6f25457e1fac7d1bf6e7adcccc530e455d7a2c5edbaa00b4'),
    (tl.PeerChat, 0x36c6019a, 'from_reader', '4fc2eada99d81293a9145135e345e4c27d9d8c060bde7585ff84384a50cbf392'),
    (tl.PeerUser, 0x59511722, '_bytes', 'aec9e53d04a2742d08f90869e1b5d1799a07d9b0600e426c74cad1627c6b7419'),
    (tl.PeerUser, 0x59511722, 'from_reader', 'dce59b00d229b922a80d8f592c998ea15ce3b864908a0ea8d980bdc641c6f4a7'),
    (tl.UpdateChatParticipants, 0x7761198, '_bytes', '870ed3ab23aecb89e90be71e898a5ac90691a95dde91295c4a19cb795fa2133d'),
    (tl.UpdateChatParticipants, 0x7761198, 'from_reader', 'd256fa15c042bd1d003e2a41e884615dd13c3111133669f6f6e3f516b49c6c1e'),
    (tl.User, 0xb1b8cc83, '_bytes', '1255962086ff6f7e93dcc890a764c2a3c834526cb273f3f48c6eb080c6309702'),
    (tl.User, 0xb1b8cc83, 'from_reader', '3c691318f9ffd1788ce709e39fb56bd8b54ca66c6f80b4a63a7e4107a7555e3a'),
    (tl.UserFull, 0xb90c2afd, '_bytes', '30e90ea4327288463a52e22ed0f48dadfc366ebe42ae71358e43f947105f47d7'),
    (tl.UserFull, 0xb90c2afd, 'from_reader', '2cc5cd3b95915ad4c0ed009e03ad388462474d8598a46b33ba3947dd0e0fb844'),
    (functions.users.GetFullUserRequest, 0xb60f5918, '_bytes', '7f03ae7372a507fd93a88017afa3611c668216ec36d80a48695e2eb3740516ef'),
    (functions.users.GetFullUserRequest, 0xb60f5918, 'from_reader', '7bb2be3f772b9618a2eaf3372a7878c1d739529e053b3d4a49418895bf2395ee'),
    (functions.users.GetUsersRequest, 0xd91a548, '_bytes', '66199070408d128979fc2224aa8fa590380bc954c697d25e3d41797c0be10fbf'),
    (functions.users.GetUsersRequest, 0xd91a548, 'from_reader', '2169e26863d119e688bab13ca4db9763d91ee29b17e5660fbe5d91212c8d2e76'),
    (functions.messages.CreateChatRequest, 0x92ceddd4, '_bytes', 'f30fb6a7d4ed6900b86234b5f76746aa57fcd4d159b769be5076c7b4af73c252'),
    (functions.messages.CreateChatRequest, 0x92ceddd4, 'from_reader', 'b38fe2cc4703c67c3bb5bc9f15557dcff35e651272f68043f058ad19d20e7e79'),
    (functions.messages.GetDefaultHistoryTTLRequest, 0x658b7188, '_bytes', '49c7d7536012e7dae5aee6e87d7a66678ddef6d71f6e8589243347e89a028f30'),
    (functions.messages.GetDefaultHistoryTTLRequest, 0x658b7188, 'from_reader', 'd9ea07861f1f71068fe7a5eff4593ba197b195ddbe27ea7ab371392075608bf4'),
    (functions.messages.GetFullChatRequest, 0xaeb00b34, '_bytes', '0d40c3b2070a9d2251308240a2442871a0ce297559b8e62a5d884cb86ebb387e'),
    (functions.messages.GetFullChatRequest, 0xaeb00b34, 'from_reader', '4fc2eada99d81293a9145135e345e4c27d9d8c060bde7585ff84384a50cbf392'),
    (functions.messages.GetPeerDialogsRequest, 0xe470bcfd, '_bytes', 'ba6485934b4623ae9cec16a67a9b046562e41ca071f8e104e54869f8139b8311'),
    (functions.messages.GetPeerDialogsRequest, 0xe470bcfd, 'from_reader', '302cb2c41d9b6237427a4eb6697a4c18cbefd7c4ef6ad59ef989763d51b03950'),
    (tl.messages.ChatFull, 0xe5d7d19c, '_bytes', 'b4db1eef33097c1b7d4fb2b8ddd694d3728ae9c0e4a85ef567a1d5312a6e699a'),
    (tl.messages.ChatFull, 0xe5d7d19c, 'from_reader', '371bac178f4f0117bfdcafc31422be7aabbd379568b4e773d56b34cbdc9e487b'),
    (tl.messages.InvitedUsers, 0x7f5defa6, '_bytes', '38a151a6f0e9dd10834ee02280cf3b3a43d88d7336b3bb75eb670af156ccf076'),
    (tl.messages.InvitedUsers, 0x7f5defa6, 'from_reader', '6997279d5c2ac8311d414be355d93429c594aa9a57315911389547400302e1d2'),
    (tl.messages.PeerDialogs, 0x3371c354, '_bytes', '4e3b809d8b687a4dba56ee78344bae8526039e57633249d3f05e0d87a7c437a7'),
    (tl.messages.PeerDialogs, 0x3371c354, 'from_reader', '95addcfdda502c2ec83939c3d47ee4c43d3db5735fc4647fec9114a660a1d8d1'),
    (tl.Chat, 0x41cbf256, '_bytes', 'c578f2c9b06d3899955eca50f1e10e8ad9409a0a0a9d9680b13fbbb190de7a5b'),
    (tl.Chat, 0x41cbf256, 'from_reader', 'f4e60db91779fc5872bfd3ec3e7f70f0980dc6cf98e4c8d5f6b330dfc9977e5d'),
    (tl.ChatFull, 0x2633421b, '_bytes', '40b8735a462ea6cd5e2766ae4abea759ea043bd33b61b772cdebcd7b92b07a52'),
    (tl.ChatFull, 0x2633421b, 'from_reader', '322c7e8666afa3b6066acb753e83de115ed6d38f7c83b69dd1795da647bf55bd'),
    (tl.ChatParticipant, 0x38e79fde, '_bytes', '773af7e96082d405016ac7149071c7253ab0230ae6b34cf257ea1d6ef9ec8911'),
    (tl.ChatParticipant, 0x38e79fde, 'from_reader', 'a28a8f7cb45c649e049e2122b3324be2139d0642d96c34e6c12231e1c71708e7'),
    (tl.ChatParticipantCreator, 0xe1f867b8, '_bytes', '6cdb7931c04a54a3a53ef317ce62619c286cb4981cd55c6519026827a30e8179'),
    (tl.ChatParticipantCreator, 0xe1f867b8, 'from_reader', '23f06b2a41e06a9586f81c7d5758b3a397ec6664a3aa7b3fd36f0316c807bd8b'),
    (tl.ChatParticipants, 0x3cbc93f8, '_bytes', 'dc920ddd4b80d3c77794e01ccd739003718723aaafab5cafd390c89282e85d85'),
    (tl.ChatParticipants, 0x3cbc93f8, 'from_reader', 'b89198b22cbd75d722172637d319f01207740400ae1afafb48fb96a82b38f9ca'),
    (tl.ChatPhotoEmpty, 0x37c1011c, '_bytes', '64436c145d3c37acfc3f2176b9270669cea03c4339c690f4894fa303786dad3d'),
    (tl.ChatPhotoEmpty, 0x37c1011c, 'from_reader', 'd9ea07861f1f71068fe7a5eff4593ba197b195ddbe27ea7ab371392075608bf4'),
    (tl.DefaultHistoryTTL, 0x43b46b20, '_bytes', '464d7fb33d27c972f65a73c08a9a9224e209591f2ede09b00a0baffa00270c39'),
    (tl.DefaultHistoryTTL, 0x43b46b20, 'from_reader', '894d89c9cc8bc6c1723743fd93eb38f3988316547a44767ce536b527a0db63b6'),
    (tl.Dialog, 0xfc89f7f3, '_bytes', 'ef792aafe948ff25bd6222eb1eb828d74dc67349b6adc05608f14425ff247098'),
    (tl.Dialog, 0xfc89f7f3, 'from_reader', '853016b79f36f73c064e074e4edd122cb54dcc255d12b2b73656f59cdfcccee1'),
    (tl.MessageActionChatCreate, 0xbd47cbad, '_bytes', '284d9f771da0bba089bcc5843fc5acee395c6304a2390e26bb13759fa5f35cd6'),
    (tl.MessageActionChatCreate, 0xbd47cbad, 'from_reader', 'd38e664458ab5eafb9dbf1eab7b55d46b98db0e7976604aed7e0851046d933fa'),
    (tl.MessageService, 0x7a800e0a, '_bytes', 'c7f682defdfebedd3f1280114b31b1f1998a0a54d878b6d7733480b0c1137029'),
    (tl.MessageService, 0x7a800e0a, 'from_reader', '0b611480105972c06a808c0c6218a2bbaa24e768dde0dd1f6de4e1c05c8f74c2'),
    (tl.MissingInvitee, 0x628c9224, '_bytes', '6c996ecb1318541740758f53b194bb37185cfafc6068ca2034d54b1a3672fb06'),
    (tl.MissingInvitee, 0x628c9224, 'from_reader', '0e49df34e4c81ca064b79c343cf2b749f0697199d0c0d2b70649a9a4a4784c4d'),
    (tl.PeerNotifySettings, 0x99622c0c, '_bytes', '8a2f5ec6f0cae5dba0ed9692910f69c5cb50358bda918fc180d41eb72677cf1e'),
    (tl.PeerNotifySettings, 0x99622c0c, 'from_reader', 'bf2d1a9bf8acaa5bafa2472a398d995264cc6f716d4706d5d681d04d2908dd28'),
    (tl.PhotoEmpty, 0x2331b22d, '_bytes', '93e00f63bd774e2e90e8d8e97576df8731a1da02faf83e777fdcf82754acc413'),
    (tl.PhotoEmpty, 0x2331b22d, 'from_reader', '1936c711279659d0285cb31c21d3a3dd1ee317c1d2b4673bdbc7768679ba7164'),
    (tl.UpdateNewMessage, 0x1f2b0afd, '_bytes', 'a80367d129ed3d88c24d52c7311720390840338503c996de0d96592dd35a7eb4'),
    (tl.UpdateNewMessage, 0x1f2b0afd, 'from_reader', '092635c8057a79303d208a03ea1381588d32e5e08a764741f9a8a1d4e0cfd9c5'),
    (tl.Updates, 0x74ae4240, '_bytes', '0c60fb19096c90fefd26f8e6870b0c8ff5a7dd05913d434915cd9787e6d4a7cf'),
    (tl.Updates, 0x74ae4240, 'from_reader', 'f489f9f7fee717110993dc2a09b3d64f8e32453c78b7ed79c0e7972f4ba6c32c'),
    (tl.UpdatesCombined, 0x725b04c3, '_bytes', '15ce5f2932ed6fe66f70601d6a9f3a5dcc4f8146fc4f1ce06743f3b00e7328a6'),
    (tl.UpdatesCombined, 0x725b04c3, 'from_reader', 'cd42d8200abcae4d3613014640f9a21459c55c6e4244c741bdb972cb61137069'),
)


_ALIASES = (
    (functions.messages, 'CreateChatRequest', functions.messages.CreateChatRequest),
    (functions.messages, 'GetDefaultHistoryTTLRequest', functions.messages.GetDefaultHistoryTTLRequest),
    (functions.messages, 'GetFullChatRequest', functions.messages.GetFullChatRequest),
    (functions.messages, 'GetPeerDialogsRequest', functions.messages.GetPeerDialogsRequest),
    (functions.users, 'GetFullUserRequest', functions.users.GetFullUserRequest),
    (functions.users, 'GetUsersRequest', functions.users.GetUsersRequest),
    (tl, 'Chat', tl.Chat),
    (tl, 'ChatFull', tl.ChatFull),
    (tl, 'ChatParticipant', tl.ChatParticipant),
    (tl, 'ChatParticipantCreator', tl.ChatParticipantCreator),
    (tl, 'ChatParticipants', tl.ChatParticipants),
    (tl, 'ChatPhotoEmpty', tl.ChatPhotoEmpty),
    (tl, 'DefaultHistoryTTL', tl.DefaultHistoryTTL),
    (tl, 'Dialog', tl.Dialog),
    (tl, 'InputDialogPeer', tl.InputDialogPeer),
    (tl, 'InputPeerChat', tl.InputPeerChat),
    (tl, 'InputPeerUser', tl.InputPeerUser),
    (tl, 'InputUser', tl.InputUser),
    (tl, 'InputUserSelf', tl.InputUserSelf),
    (tl, 'MessageActionChatCreate', tl.MessageActionChatCreate),
    (tl, 'MessageService', tl.MessageService),
    (tl, 'MissingInvitee', tl.MissingInvitee),
    (tl, 'PeerChat', tl.PeerChat),
    (tl, 'PeerNotifySettings', tl.PeerNotifySettings),
    (tl, 'PeerUser', tl.PeerUser),
    (tl, 'PhotoEmpty', tl.PhotoEmpty),
    (tl, 'UpdateChatParticipants', tl.UpdateChatParticipants),
    (tl, 'UpdateNewMessage', tl.UpdateNewMessage),
    (tl, 'Updates', tl.Updates),
    (tl, 'UpdatesCombined', tl.UpdatesCombined),
    (tl, 'User', tl.User),
    (tl, 'UserFull', tl.UserFull),
    (tl.messages, 'ChatFull', tl.messages.ChatFull),
    (tl.messages, 'InvitedUsers', tl.messages.InvitedUsers),
    (tl.messages, 'PeerDialogs', tl.messages.PeerDialogs),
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
    return (raw_transport.pinned() and _SOURCES_VALID
        and all(getattr(namespace, name, None) is cls for namespace, name, cls in _ALIASES) and all(
        cls.CONSTRUCTOR_ID == cid and tlobjects.get(cid) is cls
        and _implementation(getattr(cls, name)) is original and original.__code__ is code
        for cls, cid, name, original, code in _PIN_IMPLEMENTATIONS))


def shape(value, cls):
    if type(value) is not cls or any(not hasattr(value, key) for key in _SHAPES[cls]):
        from .group_metadata import fail
        raise fail()
    return value
