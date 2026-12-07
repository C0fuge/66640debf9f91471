"""Telegram's configured GIF inline provider, with original query receipts."""
import math
import re
import secrets
from dataclasses import dataclass
from time import monotonic

from contact_hub_sdk import errors as rpc, types as dto
from telethon import functions, types as tl
from telethon.tl.alltlobjects import tlobjects

PAGE_LIMIT = 100
RECEIPT_SECONDS = 300


def supported():
    return all(tlobjects.get(cls.CONSTRUCTOR_ID) is cls for cls in (
        functions.help.GetConfigRequest, functions.contacts.ResolveUsernameRequest,
        functions.messages.GetInlineBotResultsRequest, tl.Config, tl.contacts.ResolvedPeer,
        tl.messages.BotResults, tl.BotInlineMediaResult, tl.BotInlineResult,
        functions.upload.GetWebFileRequest, tl.upload.WebFile, tl.WebDocument, tl.WebDocumentNoProxy,
    ))


@dataclass(frozen=True)
class Inline:
    query_id: int
    result_id: str
    bot_id: int
    animation: object
    expires: float


@dataclass(frozen=True)
class Cursor:
    token: str
    query: str
    offset: str
    expires: float


def text(value, limit):
    return type(value) is str and 0 < len(value.encode("utf-8")) <= limit and "\x00" not in value


def query(params, catalog):
    if not text(params.query, 512) or not params.query.strip():
        raise rpc.InvalidParams(field="query")
    limit = PAGE_LIMIT if params.limit is None else params.limit
    if type(limit) is not int or not 1 <= limit <= PAGE_LIMIT:
        raise rpc.InvalidParams(field="limit")
    if params.cursor is None:
        return limit, ""
    cursor = catalog.cursor
    if (cursor is None or params.cursor != cursor.token or params.query != cursor.query
            or cursor.expires <= monotonic()):
        raise rpc.InvalidParams(field="cursor")
    return limit, cursor.offset


async def find(guard, params, search):
    from . import saved_gifs

    limit, offset = search
    config = await guard.call(functions.help.GetConfigRequest())
    if type(config) is not tl.Config or not isinstance(config.gif_search_username, str):
        raise rpc.Unavailable("Telegram did not provide a GIF search bot.")
    username = config.gif_search_username
    if not re.fullmatch(r"[A-Za-z0-9_]{1,32}", username):
        raise rpc.Unavailable("Telegram did not provide a supported GIF search bot.")
    resolved = await guard.call(functions.contacts.ResolveUsernameRequest(username))
    if (type(resolved) is not tl.contacts.ResolvedPeer or type(resolved.peer) is not tl.PeerUser
            or type(resolved.users) is not list or len(resolved.users) != 1
            or resolved.chats != []):
        raise rpc.Unavailable("Telegram did not resolve its GIF search bot.")
    bot = resolved.users[0]
    if (type(bot) is not tl.User or bot.id != resolved.peer.user_id or bot.bot is not True
            or bot.min is True or bot.deleted is True or bot.bot_inline_placeholder is None
            or bot.bot_inline_geo is True
            or not saved_gifs.bounded(bot.id, 1, 2**63 - 1)
            or not saved_gifs.bounded(bot.access_hash, -2**63, 2**63 - 1) or bot.access_hash == 0):
        raise rpc.Unavailable("Telegram did not resolve a supported GIF search bot.")
    result = await guard.call(functions.messages.GetInlineBotResultsRequest(
        tl.InputUser(bot.id, bot.access_hash), tl.InputPeerEmpty(), params.query, offset,
    ))
    if (type(result) is not tl.messages.BotResults or type(result.results) is not list
            or len(result.results) > PAGE_LIMIT or not saved_gifs.bounded(result.query_id, -2**63, 2**63 - 1)
            or result.query_id == 0):
        raise rpc.Unavailable("Telegram did not return a bounded GIF result page.")
    expires = monotonic() + RECEIPT_SECONDS
    rows, refs, seen = [], {}, set()
    for item in result.results:
        if type(item) not in (tl.BotInlineMediaResult, tl.BotInlineResult) or item.type not in ("gif", "mpeg4_gif"):
            continue
        if not text(item.id, 128) or item.id in seen:
            raise rpc.Unavailable("Telegram returned invalid GIF result identities.")
        seen.add(item.id)
        sent = item.send_message
        if (type(sent) is not tl.BotInlineMessageMediaAuto or sent.message != ""
                or sent.entities not in (None, []) or sent.reply_markup is not None):
            continue
        parsed = (saved_gifs.animation(item.document) if type(item) is tl.BotInlineMediaResult
                  else saved_gifs.web_animation(item, config.webfile_dc_id))
        if parsed is None:
            continue
        reference, video = parsed
        if len(rows) < limit:
            token = secrets.token_hex(16)
            refs[token] = Inline(result.query_id, item.id, bot.id, reference, expires)
            rows.append(dto.Gif(id=token, width=video.w, height=video.h,
                                duration=math.ceil(video.duration), mime="video/mp4"))
    await guard.self_identity()
    next_offset = result.next_offset
    cursor = (Cursor(secrets.token_hex(16), params.query, next_offset, expires)
              if text(next_offset, 512) and next_offset != offset else None)
    guard.catalog.search_references = refs
    guard.catalog.cursor = cursor
    return dto.GifsResult(gifs=rows, next_cursor=cursor.token if cursor else None)
