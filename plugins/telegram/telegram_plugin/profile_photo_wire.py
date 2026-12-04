"""Purpose-specific layer233 receive pins from publisher-audited Telethon1.46.0.

Generated mechanically from primary source with stdlib AST; no dependency import.
The whole raw envelope must also roundtrip losslessly before these shape checks.
"""
import hashlib
import inspect
import math
from datetime import datetime, timedelta
from contact_hub_sdk import errors as rpc
from telethon import functions, types as tl
from telethon.tl.alltlobjects import tlobjects
from . import raw_transport

_FIELDS = {
    functions.photos.GetUserPhotosRequest: (('user_id', ('objects', ('tl.InputUserEmpty', 'tl.InputUserSelf', 'tl.InputUser', 'tl.InputUserFromMessage'))), ('offset', 'int'), ('max_id', 'int'), ('limit', 'int')),
    functions.upload.GetFileRequest: (('location', ('objects', ('tl.InputFileLocation', 'tl.InputEncryptedFileLocation', 'tl.InputDocumentFileLocation', 'tl.InputSecureFileLocation', 'tl.InputTakeoutFileLocation', 'tl.InputPhotoFileLocation', 'tl.InputPhotoLegacyFileLocation', 'tl.InputPeerPhotoFileLocation', 'tl.InputStickerSetThumb', 'tl.InputGroupCallStream'))), ('offset', 'int'), ('limit', 'int'), ('precise', ('optional', 'bool')), ('cdn_supported', ('optional', 'bool'))),
    functions.users.GetUsersRequest: (('id', ('list', ('objects', ('tl.InputUserEmpty', 'tl.InputUserSelf', 'tl.InputUser', 'tl.InputUserFromMessage')))),),
    tl.EmojiStatus: (('document_id', 'int'), ('until', ('optional', 'datetime'))),
    tl.EmojiStatusCollectible: (('collectible_id', 'int'), ('document_id', 'int'), ('title', 'str'), ('slug', 'str'), ('pattern_document_id', 'int'), ('center_color', 'int'), ('edge_color', 'int'), ('pattern_color', 'int'), ('text_color', 'int'), ('until', ('optional', 'datetime'))),
    tl.EmojiStatusEmpty: (),
    tl.FileHash: (('offset', 'int'), ('limit', 'int'), ('hash', 'bytes')),
    tl.InputEmojiStatusCollectible: (('collectible_id', 'int'), ('until', ('optional', 'datetime'))),
    tl.InputPeerColorCollectible: (('collectible_id', 'int'),),
    tl.InputPeerUser: (('user_id', 'int'), ('access_hash', 'int')),
    tl.InputPhotoFileLocation: (('id', 'int'), ('access_hash', 'int'), ('file_reference', 'bytes'), ('thumb_size', 'str')),
    tl.InputStickerSetAnimatedEmoji: (),
    tl.InputStickerSetAnimatedEmojiAnimations: (),
    tl.InputStickerSetDice: (('emoticon', 'str'),),
    tl.InputStickerSetEmojiChannelDefaultStatuses: (),
    tl.InputStickerSetEmojiDefaultStatuses: (),
    tl.InputStickerSetEmojiDefaultTopicIcons: (),
    tl.InputStickerSetEmojiGenericAnimations: (),
    tl.InputStickerSetEmpty: (),
    tl.InputStickerSetID: (('id', 'int'), ('access_hash', 'int')),
    tl.InputStickerSetPremiumGifts: (),
    tl.InputStickerSetShortName: (('short_name', 'str'),),
    tl.InputStickerSetTonGifts: (),
    tl.InputUser: (('user_id', 'int'), ('access_hash', 'int')),
    tl.InputUserSelf: (),
    tl.PeerColor: (('color', ('optional', 'int')), ('background_emoji_id', ('optional', 'int'))),
    tl.PeerColorCollectible: (('collectible_id', 'int'), ('gift_emoji_id', 'int'), ('background_emoji_id', 'int'), ('accent_color', 'int'), ('colors', ('list', 'int')), ('dark_accent_color', ('optional', 'int')), ('dark_colors', ('optional', ('list', 'int')))),
    tl.PeerUser: (('user_id', 'int'),),
    tl.Photo: (('id', 'int'), ('access_hash', 'int'), ('file_reference', 'bytes'), ('date', ('optional', 'datetime')), ('sizes', ('list', ('objects', ('tl.PhotoSizeEmpty', 'tl.PhotoSize', 'tl.PhotoCachedSize', 'tl.PhotoStrippedSize', 'tl.PhotoSizeProgressive', 'tl.PhotoPathSize')))), ('dc_id', 'int'), ('has_stickers', ('optional', 'bool')), ('video_sizes', ('optional', ('list', ('objects', ('tl.VideoSize', 'tl.VideoSizeEmojiMarkup', 'tl.VideoSizeStickerMarkup')))))),
    tl.PhotoCachedSize: (('type', 'str'), ('w', 'int'), ('h', 'int'), ('bytes', 'bytes')),
    tl.PhotoEmpty: (('id', 'int'),),
    tl.PhotoPathSize: (('type', 'str'), ('bytes', 'bytes')),
    tl.PhotoSize: (('type', 'str'), ('w', 'int'), ('h', 'int'), ('size', 'int')),
    tl.PhotoSizeEmpty: (('type', 'str'),),
    tl.PhotoSizeProgressive: (('type', 'str'), ('w', 'int'), ('h', 'int'), ('sizes', ('list', 'int'))),
    tl.PhotoStrippedSize: (('type', 'str'), ('bytes', 'bytes')),
    tl.RecentStory: (('live', ('optional', 'bool')), ('max_id', ('optional', 'int'))),
    tl.RestrictionReason: (('platform', 'str'), ('reason', 'str'), ('text', 'str')),
    tl.User: (('id', 'int'), ('is_self', ('optional', 'bool')), ('contact', ('optional', 'bool')), ('mutual_contact', ('optional', 'bool')), ('deleted', ('optional', 'bool')), ('bot', ('optional', 'bool')), ('bot_chat_history', ('optional', 'bool')), ('bot_nochats', ('optional', 'bool')), ('verified', ('optional', 'bool')), ('restricted', ('optional', 'bool')), ('min', ('optional', 'bool')), ('bot_inline_geo', ('optional', 'bool')), ('support', ('optional', 'bool')), ('scam', ('optional', 'bool')), ('apply_min_photo', ('optional', 'bool')), ('fake', ('optional', 'bool')), ('bot_attach_menu', ('optional', 'bool')), ('premium', ('optional', 'bool')), ('attach_menu_enabled', ('optional', 'bool')), ('bot_can_edit', ('optional', 'bool')), ('close_friend', ('optional', 'bool')), ('stories_hidden', ('optional', 'bool')), ('stories_unavailable', ('optional', 'bool')), ('contact_require_premium', ('optional', 'bool')), ('bot_business', ('optional', 'bool')), ('bot_has_main_app', ('optional', 'bool')), ('bot_forum_view', ('optional', 'bool')), ('bot_forum_can_manage_topics', ('optional', 'bool')), ('bot_can_manage_bots', ('optional', 'bool')), ('bot_guestchat', ('optional', 'bool')), ('bot_guard', ('optional', 'bool')), ('bot_forum_sidebar', ('optional', 'bool')), ('access_hash', ('optional', 'int')), ('first_name', ('optional', 'str')), ('last_name', ('optional', 'str')), ('username', ('optional', 'str')), ('phone', ('optional', 'str')), ('photo', ('optional', ('objects', ('tl.UserProfilePhotoEmpty', 'tl.UserProfilePhoto')))), ('status', ('optional', ('objects', ('tl.UserStatusEmpty', 'tl.UserStatusOnline', 'tl.UserStatusOffline', 'tl.UserStatusRecently', 'tl.UserStatusLastWeek', 'tl.UserStatusLastMonth')))), ('bot_info_version', ('optional', 'int')), ('restriction_reason', ('optional', ('list', ('objects', ('tl.RestrictionReason',))))), ('bot_inline_placeholder', ('optional', 'str')), ('lang_code', ('optional', 'str')), ('emoji_status', ('optional', ('objects', ('tl.EmojiStatusEmpty', 'tl.EmojiStatus', 'tl.EmojiStatusCollectible', 'tl.InputEmojiStatusCollectible')))), ('usernames', ('optional', ('list', ('objects', ('tl.Username',))))), ('stories_max_id', ('optional', ('objects', ('tl.RecentStory',)))), ('color', ('optional', ('objects', ('tl.PeerColor', 'tl.PeerColorCollectible', 'tl.InputPeerColorCollectible')))), ('profile_color', ('optional', ('objects', ('tl.PeerColor', 'tl.PeerColorCollectible', 'tl.InputPeerColorCollectible')))), ('bot_active_users', ('optional', 'int')), ('bot_verification_icon', ('optional', 'int')), ('send_paid_messages_stars', ('optional', 'int')), ('linked_community_id', ('optional', 'int'))),
    tl.UserEmpty: (('id', 'int'),),
    tl.UserProfilePhoto: (('photo_id', 'int'), ('dc_id', 'int'), ('has_video', ('optional', 'bool')), ('personal', ('optional', 'bool')), ('stripped_thumb', ('optional', 'bytes'))),
    tl.UserProfilePhotoEmpty: (),
    tl.UserStatusEmpty: (),
    tl.UserStatusLastMonth: (('by_me', ('optional', 'bool')),),
    tl.UserStatusLastWeek: (('by_me', ('optional', 'bool')),),
    tl.UserStatusOffline: (('was_online', ('optional', 'datetime')),),
    tl.UserStatusOnline: (('expires', ('optional', 'datetime')),),
    tl.UserStatusRecently: (('by_me', ('optional', 'bool')),),
    tl.Username: (('username', 'str'), ('editable', ('optional', 'bool')), ('active', ('optional', 'bool')), ('deletable', ('optional', 'bool')), ('expired', ('optional', 'bool'))),
    tl.VideoSize: (('type', 'str'), ('w', 'int'), ('h', 'int'), ('size', 'int'), ('video_start_ts', ('optional', 'float'))),
    tl.VideoSizeEmojiMarkup: (('emoji_id', 'int'), ('background_colors', ('list', 'int'))),
    tl.VideoSizeStickerMarkup: (('stickerset', ('objects', ('tl.InputStickerSetEmpty', 'tl.InputStickerSetID', 'tl.InputStickerSetShortName', 'tl.InputStickerSetAnimatedEmoji', 'tl.InputStickerSetDice', 'tl.InputStickerSetAnimatedEmojiAnimations', 'tl.InputStickerSetPremiumGifts', 'tl.InputStickerSetEmojiGenericAnimations', 'tl.InputStickerSetEmojiDefaultStatuses', 'tl.InputStickerSetEmojiDefaultTopicIcons', 'tl.InputStickerSetEmojiChannelDefaultStatuses', 'tl.InputStickerSetTonGifts'))), ('sticker_id', 'int'), ('background_colors', ('list', 'int'))),
    tl.photos.Photos: (('photos', ('list', ('objects', ('tl.PhotoEmpty', 'tl.Photo')))), ('users', ('list', ('objects', ('tl.UserEmpty', 'tl.User'))))),
    tl.photos.PhotosSlice: (('count', 'int'), ('photos', ('list', ('objects', ('tl.PhotoEmpty', 'tl.Photo')))), ('users', ('list', ('objects', ('tl.UserEmpty', 'tl.User'))))),
    tl.storage.FileGif: (),
    tl.storage.FileJpeg: (),
    tl.storage.FileMov: (),
    tl.storage.FileMp3: (),
    tl.storage.FileMp4: (),
    tl.storage.FilePartial: (),
    tl.storage.FilePdf: (),
    tl.storage.FilePng: (),
    tl.storage.FileUnknown: (),
    tl.storage.FileWebp: (),
    tl.upload.File: (('type', ('objects', ('tl.storage.FileUnknown', 'tl.storage.FilePartial', 'tl.storage.FileJpeg', 'tl.storage.FileGif', 'tl.storage.FilePng', 'tl.storage.FilePdf', 'tl.storage.FileMp3', 'tl.storage.FileMov', 'tl.storage.FileMp4', 'tl.storage.FileWebp'))), ('mtime', 'int'), ('bytes', 'bytes')),
    tl.upload.FileCdnRedirect: (('dc_id', 'int'), ('file_token', 'bytes'), ('encryption_key', 'bytes'), ('encryption_iv', 'bytes'), ('file_hashes', ('list', ('objects', ('tl.FileHash',))))),
}
_PINS = (
    (functions.photos.GetUserPhotosRequest, 0x91cd32a8, '_bytes', '2899916c832011df49563a9ba22c1681a889acce38ab7b9618a14592319a1103'),
    (functions.photos.GetUserPhotosRequest, 0x91cd32a8, 'from_reader', '274bc3ece5728ef87e68c9911e95d8fb8fe73c23d73f67df0bd6dad072fbce39'),
    (functions.upload.GetFileRequest, 0xbe5335be, '_bytes', '1691ef4b4f9d06403e253c8256a0a146973a35a7796371fa343f0690ba7cc397'),
    (functions.upload.GetFileRequest, 0xbe5335be, 'from_reader', 'a41cda4f3ab746434a43fb9be82b98a12be60ea710a642bacee829f8158c78fd'),
    (functions.users.GetUsersRequest, 0xd91a548, '_bytes', '66199070408d128979fc2224aa8fa590380bc954c697d25e3d41797c0be10fbf'),
    (functions.users.GetUsersRequest, 0xd91a548, 'from_reader', '2169e26863d119e688bab13ca4db9763d91ee29b17e5660fbe5d91212c8d2e76'),
    (tl.EmojiStatus, 0xe7ff068a, '_bytes', 'c85c3d3ed784e4b704b1130a097ccde923930dde74fa0cee53bb052159bcc285'),
    (tl.EmojiStatus, 0xe7ff068a, 'from_reader', '8f660c8e5a9c774926b5a0d9fa01fb4cb17008a7175817e3af10b2024f7ddd18'),
    (tl.EmojiStatusCollectible, 0x7184603b, '_bytes', '0c51b4a50bc8a21a1f7b1f9686cb69b77135887f1c1a0777d9e7936cd9f0a35a'),
    (tl.EmojiStatusCollectible, 0x7184603b, 'from_reader', 'feae12b499c1e490afc412ddab6a591651482083fefc8426ca11a3dfa846bac4'),
    (tl.EmojiStatusEmpty, 0x2de11aae, '_bytes', 'd8796efa63a83dd753b45454af5f7e4e480be691adb94e594d797944373e9c50'),
    (tl.EmojiStatusEmpty, 0x2de11aae, 'from_reader', 'd9ea07861f1f71068fe7a5eff4593ba197b195ddbe27ea7ab371392075608bf4'),
    (tl.FileHash, 0xf39b035c, '_bytes', '7bb414ef086ea47560a3f3b46231f85012d0b5677d0dad012e01d680760f6ac4'),
    (tl.FileHash, 0xf39b035c, 'from_reader', '39aca2cf60c7871f021da583c2fdc55bb7959d222d5af53372bb3ef389e514da'),
    (tl.InputEmojiStatusCollectible, 0x7141dbf, '_bytes', '64fe0102388b04241976baa64a186376c697b638383f77e01782c7acb9796c98'),
    (tl.InputEmojiStatusCollectible, 0x7141dbf, 'from_reader', '7d966d7f10cc5bdb8ac4c2b0f60ac780b3f4b748ad6d2c58ba5cf7c28e888964'),
    (tl.InputPeerColorCollectible, 0xb8ea86a9, '_bytes', '8847e1ebdf0e663b96d40c015864a50a4b77769f0c03a3aa5d317030c431d70a'),
    (tl.InputPeerColorCollectible, 0xb8ea86a9, 'from_reader', '6fc08012d9158b00fbecee164a1d3c9dfdd683e38446d0259f7ffcb3d866aede'),
    (tl.InputPeerUser, 0xdde8a54c, '_bytes', '835301ce5a1434a4cc15f5bcc6017039c0c7d98fbb5dbd1fb09b15b8f489d7fa'),
    (tl.InputPeerUser, 0xdde8a54c, 'from_reader', 'd0674ae12c7fb371d722e4383f5a14a72325924019d96cb4d4a16ac7573865f7'),
    (tl.InputPhotoFileLocation, 0x40181ffe, '_bytes', 'a6e1647629ea60a009b4d13830aa1cd83658416c2d284e44e3cab73e969a193b'),
    (tl.InputPhotoFileLocation, 0x40181ffe, 'from_reader', '81feabb2215992de1c82a2d4e980f7a0599630c5a9436266b9fc97173eb75f4d'),
    (tl.InputStickerSetAnimatedEmoji, 0x28703c8, '_bytes', 'd4ff9d6196f71dac1841e01ea7b1973b9daa0e04afe3ceadf23fd915e6a973c9'),
    (tl.InputStickerSetAnimatedEmoji, 0x28703c8, 'from_reader', 'd9ea07861f1f71068fe7a5eff4593ba197b195ddbe27ea7ab371392075608bf4'),
    (tl.InputStickerSetAnimatedEmojiAnimations, 0xcde3739, '_bytes', '6983c2bcfa4fa9427f0ecb563de9648c7c03e4016f1d67f93b1c1a89b62897a5'),
    (tl.InputStickerSetAnimatedEmojiAnimations, 0xcde3739, 'from_reader', 'd9ea07861f1f71068fe7a5eff4593ba197b195ddbe27ea7ab371392075608bf4'),
    (tl.InputStickerSetDice, 0xe67f520e, '_bytes', '473527b2a5848f82bb8db1114c1fbf79054ce530e513ab67afa75f798f1b32fd'),
    (tl.InputStickerSetDice, 0xe67f520e, 'from_reader', 'ae5f63075bc575e12c9701f52b55ac5f0427e739194f628254707ac3a87b3958'),
    (tl.InputStickerSetEmojiChannelDefaultStatuses, 0x49748553, '_bytes', '1130fde416578086e63f1a7b384045a4224cc4e6ee51f5a10237aeb0b07c37ac'),
    (tl.InputStickerSetEmojiChannelDefaultStatuses, 0x49748553, 'from_reader', 'd9ea07861f1f71068fe7a5eff4593ba197b195ddbe27ea7ab371392075608bf4'),
    (tl.InputStickerSetEmojiDefaultStatuses, 0x29d0f5ee, '_bytes', '458d02b099496e3e80fb0faf2b52565ad033caddfc5a604256d0ffc1a4c8b493'),
    (tl.InputStickerSetEmojiDefaultStatuses, 0x29d0f5ee, 'from_reader', 'd9ea07861f1f71068fe7a5eff4593ba197b195ddbe27ea7ab371392075608bf4'),
    (tl.InputStickerSetEmojiDefaultTopicIcons, 0x44c1f8e9, '_bytes', 'c28d56b96f214457e6573e0fcf51804ba236a0bac8180da365b393c96db726d5'),
    (tl.InputStickerSetEmojiDefaultTopicIcons, 0x44c1f8e9, 'from_reader', 'd9ea07861f1f71068fe7a5eff4593ba197b195ddbe27ea7ab371392075608bf4'),
    (tl.InputStickerSetEmojiGenericAnimations, 0x4c4d4ce, '_bytes', '54e5234150ac588840e61ab823c8e3cb134b6c9d159ced6fd5aa181d8e6f92fe'),
    (tl.InputStickerSetEmojiGenericAnimations, 0x4c4d4ce, 'from_reader', 'd9ea07861f1f71068fe7a5eff4593ba197b195ddbe27ea7ab371392075608bf4'),
    (tl.InputStickerSetEmpty, 0xffb62b95, '_bytes', '3a6d6e587849ea33addfdcf8000624b9526c959365d2f12d9ea8f31fb546fd8b'),
    (tl.InputStickerSetEmpty, 0xffb62b95, 'from_reader', 'd9ea07861f1f71068fe7a5eff4593ba197b195ddbe27ea7ab371392075608bf4'),
    (tl.InputStickerSetID, 0x9de7a269, '_bytes', '916cae10dcf2428b9b6f90cb6d15f919b271f2861836d362138a56627465b9ec'),
    (tl.InputStickerSetID, 0x9de7a269, 'from_reader', '52f7fa34ae75bb58ca6efe93e0dd8751a71156ea61b24684aaeb7780d4c200b8'),
    (tl.InputStickerSetPremiumGifts, 0xc88b3b02, '_bytes', 'bd741de5b2e34e69136eb1c96dd73338ace56718ff7983a557e6d6ac21ec2276'),
    (tl.InputStickerSetPremiumGifts, 0xc88b3b02, 'from_reader', 'd9ea07861f1f71068fe7a5eff4593ba197b195ddbe27ea7ab371392075608bf4'),
    (tl.InputStickerSetShortName, 0x861cc8a0, '_bytes', 'b6e207fc3ab04cbd22fbb0748533d70782c456f57ef1783b946c05d25294c121'),
    (tl.InputStickerSetShortName, 0x861cc8a0, 'from_reader', 'eb2dadd0bad39dcc1a3edaf2cc0d2d12e53ce4905998bbe4b301969da28ff690'),
    (tl.InputStickerSetTonGifts, 0x1cf671a0, '_bytes', '877ca8c5c091f1f0ce68d4a816be4c77b554579746ca66ae38f0c6242d4884de'),
    (tl.InputStickerSetTonGifts, 0x1cf671a0, 'from_reader', 'd9ea07861f1f71068fe7a5eff4593ba197b195ddbe27ea7ab371392075608bf4'),
    (tl.InputUser, 0xf21158c6, '_bytes', '492d43de2002aae50ef36fe6e06ea99f4429ef90f84e10068a9821f4770b5af6'),
    (tl.InputUser, 0xf21158c6, 'from_reader', 'd0674ae12c7fb371d722e4383f5a14a72325924019d96cb4d4a16ac7573865f7'),
    (tl.InputUserSelf, 0xf7c1b13f, '_bytes', '9e5d630574e625fe1d25c16bf4a6c6f9a1488d3de45150ff62280a52f32e72cc'),
    (tl.InputUserSelf, 0xf7c1b13f, 'from_reader', 'd9ea07861f1f71068fe7a5eff4593ba197b195ddbe27ea7ab371392075608bf4'),
    (tl.PeerColor, 0xb54b5acf, '_bytes', '770aa7bcd5f93e4097a1a16bd9b0e7fd4026739d1f84df07487f33bbfc5b2aad'),
    (tl.PeerColor, 0xb54b5acf, 'from_reader', '20813d151198de9f9a3ad8e4cd2d6202f7f9c8185b2b6e48e06ca8d3cd010ec5'),
    (tl.PeerColorCollectible, 0xb9c0639a, '_bytes', 'b29aa6bf1f6d262c438a83eb7f5cb332ad7d0c00905254ca40e5de41fb2ddd47'),
    (tl.PeerColorCollectible, 0xb9c0639a, 'from_reader', '7cf139e01484c214e44c176b7c7c317a1d1066a92ac400dec3b906f88afd2cea'),
    (tl.PeerUser, 0x59511722, '_bytes', 'aec9e53d04a2742d08f90869e1b5d1799a07d9b0600e426c74cad1627c6b7419'),
    (tl.PeerUser, 0x59511722, 'from_reader', 'dce59b00d229b922a80d8f592c998ea15ce3b864908a0ea8d980bdc641c6f4a7'),
    (tl.Photo, 0xfb197a65, '_bytes', '702ebc24dce437af97cd190b1d8b7de23cfde0f8814002ee3ddf9dbdd8ed38ef'),
    (tl.Photo, 0xfb197a65, 'from_reader', '7a977422c228497841413c22cf3a45f044178ad6f08ad63dcf522b525c9b8aee'),
    (tl.PhotoCachedSize, 0x21e1ad6, '_bytes', '083dc5a2305f55c2b6a04d115a7f6415a8fda468f47270d0d4421e36d5ae71ab'),
    (tl.PhotoCachedSize, 0x21e1ad6, 'from_reader', 'fa23b57e8e206db065a5c2aa5575ab3418f280e081ce7d82e04a851f410af31d'),
    (tl.PhotoEmpty, 0x2331b22d, '_bytes', '93e00f63bd774e2e90e8d8e97576df8731a1da02faf83e777fdcf82754acc413'),
    (tl.PhotoEmpty, 0x2331b22d, 'from_reader', '1936c711279659d0285cb31c21d3a3dd1ee317c1d2b4673bdbc7768679ba7164'),
    (tl.PhotoPathSize, 0xd8214d41, '_bytes', '0cd2c1028c7fa86a1eedb8fe0455107d8c4fdb6b9964c26c50ce6562bc626b91'),
    (tl.PhotoPathSize, 0xd8214d41, 'from_reader', '74c7c4900356bfedf7ba706c85810eb0911cfbaae3f3eee2bb63f6548be66906'),
    (tl.PhotoSize, 0x75c78e60, '_bytes', 'c1086fcfc1df4cad82ae19e73eb722d8d2496f2a2c5c708ebc406ec40ee87772'),
    (tl.PhotoSize, 0x75c78e60, 'from_reader', '2df3aa0bcdc7dc51e2fbebd7198eb88185ff99e57340205a49fddf3241d5959c'),
    (tl.PhotoSizeEmpty, 0xe17e23c, '_bytes', '6f5703dfd7423117427a844b562d664546e70a6e165645ba983c9bb65c9ff751'),
    (tl.PhotoSizeEmpty, 0xe17e23c, 'from_reader', '50aff316829af44e518c6219cb375e9d9871e1add184152f801205f6d7d92a87'),
    (tl.PhotoSizeProgressive, 0xfa3efb95, '_bytes', 'dd4f8ee9895ecaafae4a8420cf63e2caa80b084c6090a6bdcd909f75a0ed5c4a'),
    (tl.PhotoSizeProgressive, 0xfa3efb95, 'from_reader', '533e8b5af17843b0a000c10bd898ba62c77350d78ce6778a1963e3589ba777c5'),
    (tl.PhotoStrippedSize, 0xe0b0bc2e, '_bytes', '672804d9654a3dac6002e0885722a8d108c878f8acb13f83f8e38081317021f4'),
    (tl.PhotoStrippedSize, 0xe0b0bc2e, 'from_reader', '74c7c4900356bfedf7ba706c85810eb0911cfbaae3f3eee2bb63f6548be66906'),
    (tl.RecentStory, 0x711d692d, '_bytes', '86561d3ba8f5b5eb0c854b34276b07d96ea4bb0de3dadb1563d7ca162d8ff9c1'),
    (tl.RecentStory, 0x711d692d, 'from_reader', '0f236935bdbdb410e0da0acaf189f273b07bd965c1ac01dc977fab42e20a608c'),
    (tl.RestrictionReason, 0xd072acb4, '_bytes', '326e4b8526314d708e1a422c855a7b312dc159b5d1292a3dcca9439bedb886e3'),
    (tl.RestrictionReason, 0xd072acb4, 'from_reader', 'f2e72b5ef7c6e3906fec66a8092534f28997b5c9601dce5f4ca1b4e2f5f549f9'),
    (tl.User, 0xb1b8cc83, '_bytes', '1255962086ff6f7e93dcc890a764c2a3c834526cb273f3f48c6eb080c6309702'),
    (tl.User, 0xb1b8cc83, 'from_reader', '3c691318f9ffd1788ce709e39fb56bd8b54ca66c6f80b4a63a7e4107a7555e3a'),
    (tl.UserEmpty, 0xd3bc4b7a, '_bytes', '02d552e50faeb2a7e10ede30c51ca82ddb711ea7c6f5900bbf924cbaa8f07dab'),
    (tl.UserEmpty, 0xd3bc4b7a, 'from_reader', '1936c711279659d0285cb31c21d3a3dd1ee317c1d2b4673bdbc7768679ba7164'),
    (tl.UserProfilePhoto, 0x82d1f706, '_bytes', 'a2c63023011433f5eeee7039116802880b23c02fe7886ac9e543201b67669034'),
    (tl.UserProfilePhoto, 0x82d1f706, 'from_reader', 'b2f839f38b27b76ebbb302cee6a98ccba4c00b57ba087846eafc5b54795a9f84'),
    (tl.UserProfilePhotoEmpty, 0x4f11bae1, '_bytes', 'bed97413268faf5d4948b7002f21970b996a59bdc96bccdf40c899fcb1231c03'),
    (tl.UserProfilePhotoEmpty, 0x4f11bae1, 'from_reader', 'd9ea07861f1f71068fe7a5eff4593ba197b195ddbe27ea7ab371392075608bf4'),
    (tl.UserStatusEmpty, 0x9d05049, '_bytes', 'f12de01eed75ecf5410e26d4d9bf0e1717c034b2fc1bc35b6af3eb5458a5aa73'),
    (tl.UserStatusEmpty, 0x9d05049, 'from_reader', 'd9ea07861f1f71068fe7a5eff4593ba197b195ddbe27ea7ab371392075608bf4'),
    (tl.UserStatusLastMonth, 0x65899777, '_bytes', '7f5e26c8dca3df6c67be39363d5ee81b0c4bc0057425cf259e4b2cd5f6f1c6e2'),
    (tl.UserStatusLastMonth, 0x65899777, 'from_reader', '3995061ab8f5324e22e100414abff66b327922787b30071a988a41bd616ba9e0'),
    (tl.UserStatusLastWeek, 0x541a1d1a, '_bytes', 'fcc45821a6752cc10296c44ae858c361a9c8891bd63eaaea1b5256677e77ec65'),
    (tl.UserStatusLastWeek, 0x541a1d1a, 'from_reader', '3995061ab8f5324e22e100414abff66b327922787b30071a988a41bd616ba9e0'),
    (tl.UserStatusOffline, 0x8c703f, '_bytes', '755af28b2da7b340c1f735d6fd4f3aa40712cf94100b5eb33492dcf4ecc10e44'),
    (tl.UserStatusOffline, 0x8c703f, 'from_reader', 'a53c047936b88be621d4aa8781ac476ca46186490f4d43c2cf2502dacf09680c'),
    (tl.UserStatusOnline, 0xedb93949, '_bytes', '4cc0595f885367aea72a5617d91c7c2de42637c68baf22319f3fa0e2525096ea'),
    (tl.UserStatusOnline, 0xedb93949, 'from_reader', '7b0040f5af535f1a1d8dddc3daad11851cb59c04a9675b3cd1801182ff7db68e'),
    (tl.UserStatusRecently, 0x7b197dc8, '_bytes', '2813f5d43b4824dd2756cf70c1485fcb22fe649c4ad43697ba2023b9c2da6c58'),
    (tl.UserStatusRecently, 0x7b197dc8, 'from_reader', '3995061ab8f5324e22e100414abff66b327922787b30071a988a41bd616ba9e0'),
    (tl.Username, 0xb4073647, '_bytes', '934326dd8e77bbd9f838e1d0af0d0e2ffa639ed36a4f48cb9bcd5664130d3bc3'),
    (tl.Username, 0xb4073647, 'from_reader', '683f2a7af2309883be2ff14af2485ab3e059768ded8bc870c1bb12d1734ea72a'),
    (tl.VideoSize, 0xde33b094, '_bytes', '951af0ac2fba0908413e99c71960dc6440b9c30daa667d4e3d0e535c850fcc39'),
    (tl.VideoSize, 0xde33b094, 'from_reader', '7de8e915fe1d22371f3d6ddf4889fb6a2e3d981bd5190a075cac47feeb4a0e0b'),
    (tl.VideoSizeEmojiMarkup, 0xf85c413c, '_bytes', '2797ff5e6308fee8237b72f2bc8f31efa19a5aff817a57551e9f127c8d0d3faa'),
    (tl.VideoSizeEmojiMarkup, 0xf85c413c, 'from_reader', '695a4b77be806d1e4cb20275897676b9f5eb6ba87144e8d28680307f2534d7ca'),
    (tl.VideoSizeStickerMarkup, 0xda082fe, '_bytes', 'b5e2199a7b25ec0a606ff03fa67afa71d485ed27c6642bb445506671bca52212'),
    (tl.VideoSizeStickerMarkup, 0xda082fe, 'from_reader', '698dfc21aaa0a89d9b5c219c9b150183376183b23bafcc9ca3bde5269fa3f4d2'),
    (tl.photos.Photos, 0x8dca6aa5, '_bytes', '1318c1b3e8ae0ba087a35d9930583551d91d2bf0feeffcaeca1863ee798757d3'),
    (tl.photos.Photos, 0x8dca6aa5, 'from_reader', '55752f68d2767184f0164189cded69cc8ecd97f3c8a29293ea1722a359f66ee4'),
    (tl.photos.PhotosSlice, 0x15051f54, '_bytes', '9d061e9bce1e49d6a8636cf7f1a6053a6dd259a4da1a35e4f9bff880b352af0e'),
    (tl.photos.PhotosSlice, 0x15051f54, 'from_reader', '9edd6e704dfab868de4da46cc9ddb12a053780662d7ff4116befd20b0cbe3190'),
    (tl.storage.FileGif, 0xcae1aadf, '_bytes', '46c7474714c9b7238e4f50436a074d8b0334b6982b74028d19043fb50c55effb'),
    (tl.storage.FileGif, 0xcae1aadf, 'from_reader', 'd9ea07861f1f71068fe7a5eff4593ba197b195ddbe27ea7ab371392075608bf4'),
    (tl.storage.FileJpeg, 0x7efe0e, '_bytes', '6c31ddbcaf37ae930156d38f64fc1504230f5f266fabadb852d5f4be4502dee0'),
    (tl.storage.FileJpeg, 0x7efe0e, 'from_reader', 'd9ea07861f1f71068fe7a5eff4593ba197b195ddbe27ea7ab371392075608bf4'),
    (tl.storage.FileMov, 0x4b09ebbc, '_bytes', 'a8cfd26013727685dcb328b484f123829d9fa9eb990f4b85f9a543d3256af151'),
    (tl.storage.FileMov, 0x4b09ebbc, 'from_reader', 'd9ea07861f1f71068fe7a5eff4593ba197b195ddbe27ea7ab371392075608bf4'),
    (tl.storage.FileMp3, 0x528a0677, '_bytes', '36456f7e314770f9629c7c5974612083951e11355de4aa66b73689692db575fd'),
    (tl.storage.FileMp3, 0x528a0677, 'from_reader', 'd9ea07861f1f71068fe7a5eff4593ba197b195ddbe27ea7ab371392075608bf4'),
    (tl.storage.FileMp4, 0xb3cea0e4, '_bytes', 'd6213387282e0776d4202801fa939daec7806d5d9d1b264d753d430d296b97ac'),
    (tl.storage.FileMp4, 0xb3cea0e4, 'from_reader', 'd9ea07861f1f71068fe7a5eff4593ba197b195ddbe27ea7ab371392075608bf4'),
    (tl.storage.FilePartial, 0x40bc6f52, '_bytes', 'ba671477a98046063afa015d95b9a029f4f2404573911250c4d692e249563a0f'),
    (tl.storage.FilePartial, 0x40bc6f52, 'from_reader', 'd9ea07861f1f71068fe7a5eff4593ba197b195ddbe27ea7ab371392075608bf4'),
    (tl.storage.FilePdf, 0xae1e508d, '_bytes', '32de424188d6183f2e8a40545cf0056b5b551cae7de38be77753f040e5d741f3'),
    (tl.storage.FilePdf, 0xae1e508d, 'from_reader', 'd9ea07861f1f71068fe7a5eff4593ba197b195ddbe27ea7ab371392075608bf4'),
    (tl.storage.FilePng, 0xa4f63c0, '_bytes', '67e595fe9efa41caef387abe17b65042ec8b74d2fd9d1ebe58212271e1b4da81'),
    (tl.storage.FilePng, 0xa4f63c0, 'from_reader', 'd9ea07861f1f71068fe7a5eff4593ba197b195ddbe27ea7ab371392075608bf4'),
    (tl.storage.FileUnknown, 0xaa963b05, '_bytes', '6ca9fe49d2f6090617e459f343f8d8eb9d5f27e2b9939b2fdd7743581e0a7fa2'),
    (tl.storage.FileUnknown, 0xaa963b05, 'from_reader', 'd9ea07861f1f71068fe7a5eff4593ba197b195ddbe27ea7ab371392075608bf4'),
    (tl.storage.FileWebp, 0x1081464c, '_bytes', '15bbddb20d59cd0ba9cca12d86b7b58d570d9f8228ae29c99d8e6aff44b6b9aa'),
    (tl.storage.FileWebp, 0x1081464c, 'from_reader', 'd9ea07861f1f71068fe7a5eff4593ba197b195ddbe27ea7ab371392075608bf4'),
    (tl.upload.File, 0x96a18d5, '_bytes', '72d6a9329c9c329f552f2070cc4db3f330b8a089c5b9235cb8977068d5dcc6b6'),
    (tl.upload.File, 0x96a18d5, 'from_reader', '04d45308314188c168493f404e8449e507cbcfe3aecc49c5cfb3fe1f84f7361b'),
    (tl.upload.FileCdnRedirect, 0xf18cda44, '_bytes', 'a3cdafe836c954fac3fd07e2777166fadf6c3c08e677a06ef5373bb82ea36d92'),
    (tl.upload.FileCdnRedirect, 0xf18cda44, 'from_reader', 'a28b9c606f4a1335d0ba6b5d640677d43d105791015f7b5c1aff341c88855ca9'),
)
_ALIASES = (
    (functions.photos, 'GetUserPhotosRequest', functions.photos.GetUserPhotosRequest),
    (functions.upload, 'GetFileRequest', functions.upload.GetFileRequest),
    (functions.users, 'GetUsersRequest', functions.users.GetUsersRequest),
    (tl, 'EmojiStatus', tl.EmojiStatus),
    (tl, 'EmojiStatusCollectible', tl.EmojiStatusCollectible),
    (tl, 'EmojiStatusEmpty', tl.EmojiStatusEmpty),
    (tl, 'FileHash', tl.FileHash),
    (tl, 'InputEmojiStatusCollectible', tl.InputEmojiStatusCollectible),
    (tl, 'InputPeerColorCollectible', tl.InputPeerColorCollectible),
    (tl, 'InputPeerUser', tl.InputPeerUser),
    (tl, 'InputPhotoFileLocation', tl.InputPhotoFileLocation),
    (tl, 'InputStickerSetAnimatedEmoji', tl.InputStickerSetAnimatedEmoji),
    (tl, 'InputStickerSetAnimatedEmojiAnimations', tl.InputStickerSetAnimatedEmojiAnimations),
    (tl, 'InputStickerSetDice', tl.InputStickerSetDice),
    (tl, 'InputStickerSetEmojiChannelDefaultStatuses', tl.InputStickerSetEmojiChannelDefaultStatuses),
    (tl, 'InputStickerSetEmojiDefaultStatuses', tl.InputStickerSetEmojiDefaultStatuses),
    (tl, 'InputStickerSetEmojiDefaultTopicIcons', tl.InputStickerSetEmojiDefaultTopicIcons),
    (tl, 'InputStickerSetEmojiGenericAnimations', tl.InputStickerSetEmojiGenericAnimations),
    (tl, 'InputStickerSetEmpty', tl.InputStickerSetEmpty),
    (tl, 'InputStickerSetID', tl.InputStickerSetID),
    (tl, 'InputStickerSetPremiumGifts', tl.InputStickerSetPremiumGifts),
    (tl, 'InputStickerSetShortName', tl.InputStickerSetShortName),
    (tl, 'InputStickerSetTonGifts', tl.InputStickerSetTonGifts),
    (tl, 'InputUser', tl.InputUser),
    (tl, 'InputUserSelf', tl.InputUserSelf),
    (tl, 'PeerColor', tl.PeerColor),
    (tl, 'PeerColorCollectible', tl.PeerColorCollectible),
    (tl, 'PeerUser', tl.PeerUser),
    (tl, 'Photo', tl.Photo),
    (tl, 'PhotoCachedSize', tl.PhotoCachedSize),
    (tl, 'PhotoEmpty', tl.PhotoEmpty),
    (tl, 'PhotoPathSize', tl.PhotoPathSize),
    (tl, 'PhotoSize', tl.PhotoSize),
    (tl, 'PhotoSizeEmpty', tl.PhotoSizeEmpty),
    (tl, 'PhotoSizeProgressive', tl.PhotoSizeProgressive),
    (tl, 'PhotoStrippedSize', tl.PhotoStrippedSize),
    (tl, 'RecentStory', tl.RecentStory),
    (tl, 'RestrictionReason', tl.RestrictionReason),
    (tl, 'User', tl.User),
    (tl, 'UserEmpty', tl.UserEmpty),
    (tl, 'UserProfilePhoto', tl.UserProfilePhoto),
    (tl, 'UserProfilePhotoEmpty', tl.UserProfilePhotoEmpty),
    (tl, 'UserStatusEmpty', tl.UserStatusEmpty),
    (tl, 'UserStatusLastMonth', tl.UserStatusLastMonth),
    (tl, 'UserStatusLastWeek', tl.UserStatusLastWeek),
    (tl, 'UserStatusOffline', tl.UserStatusOffline),
    (tl, 'UserStatusOnline', tl.UserStatusOnline),
    (tl, 'UserStatusRecently', tl.UserStatusRecently),
    (tl, 'Username', tl.Username),
    (tl, 'VideoSize', tl.VideoSize),
    (tl, 'VideoSizeEmojiMarkup', tl.VideoSizeEmojiMarkup),
    (tl, 'VideoSizeStickerMarkup', tl.VideoSizeStickerMarkup),
    (tl.photos, 'Photos', tl.photos.Photos),
    (tl.photos, 'PhotosSlice', tl.photos.PhotosSlice),
    (tl.storage, 'FileGif', tl.storage.FileGif),
    (tl.storage, 'FileJpeg', tl.storage.FileJpeg),
    (tl.storage, 'FileMov', tl.storage.FileMov),
    (tl.storage, 'FileMp3', tl.storage.FileMp3),
    (tl.storage, 'FileMp4', tl.storage.FileMp4),
    (tl.storage, 'FilePartial', tl.storage.FilePartial),
    (tl.storage, 'FilePdf', tl.storage.FilePdf),
    (tl.storage, 'FilePng', tl.storage.FilePng),
    (tl.storage, 'FileUnknown', tl.storage.FileUnknown),
    (tl.storage, 'FileWebp', tl.storage.FileWebp),
    (tl.upload, 'File', tl.upload.File),
    (tl.upload, 'FileCdnRedirect', tl.upload.FileCdnRedirect),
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
_CLASSES = {"tl." + cls.__name__: cls for cls in _FIELDS if cls.__module__ == "telethon.tl.types"}
_CLASSES.update({"tl.storage." + cls.__name__: cls for cls in _FIELDS if cls.__module__ == "telethon.tl.types.storage"})


def pinned():
    return (raw_transport.pinned() and _SOURCES_VALID
        and all(getattr(ns, name, None) is cls for ns, name, cls in _ALIASES)
        and all(cls.read_result is raw_transport._REQUEST_READER for cls in
            (functions.users.GetUsersRequest, functions.photos.GetUserPhotosRequest, functions.upload.GetFileRequest))
        and all(cls.CONSTRUCTOR_ID == cid and tlobjects.get(cid) is cls
            and _implementation(getattr(cls, name)) is original and original.__code__ is code
            for cls, cid, name, original, code in _IMPLEMENTATIONS))


def fail():
    return rpc.Internal("Telegram returned invalid profile photo data.")


def validate(value):
    """Finite typed walk, without accepting foreign constructors in nested slots.

    This is detached receive validation, never a parser or network resolver.
    Raw reception retains the independent 1MiB complete/lossless envelope bound.
    """
    todo, visited = [(value, None, 0)], 0
    while todo:
        item, spec, depth = todo.pop()
        visited += 1
        if visited > 65536 or depth > 8:
            raise fail()
        if isinstance(spec, tuple):
            mode, inner = spec
            if mode == "optional":
                if item is None:
                    continue
                todo.append((item, inner, depth))
            elif mode == "list":
                if type(item) is not list or len(item) > 256:
                    raise fail()
                todo.extend((row, inner, depth + 1) for row in item)
            elif mode == "objects":
                if type(item) not in tuple(_CLASSES.get(name) for name in inner):
                    raise fail()
                todo.append((item, None, depth))
            else:
                raise fail()
        elif spec is None:
            fields = _FIELDS.get(type(item))
            if fields is None:
                raise fail()
            for field, expected in fields:
                if not hasattr(item, field):
                    raise fail()
                todo.append((getattr(item, field), expected, depth + 1))
        elif spec == "int":
            if type(item) is not int or not -(2**63) <= item < 2**63:
                raise fail()
        elif spec == "bool":
            if type(item) is not bool:
                raise fail()
        elif spec == "str":
            if type(item) is not str or len(item.encode("utf-8")) > 32768:
                raise fail()
        elif spec == "bytes":
            if type(item) is not bytes or len(item) > 512 * 1024:
                raise fail()
        elif spec == "datetime":
            if (type(item) is not datetime or item.utcoffset() != timedelta(0)
                    or item.microsecond or not -(2**31) <= item.timestamp() < 2**31):
                raise fail()
        elif spec == "float":
            if type(item) is not float or not math.isfinite(item):
                raise fail()
        else:
            raise fail()
    return value
