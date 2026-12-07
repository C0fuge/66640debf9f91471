"""Original Telegram custom emoji catalogs and explicit document reads."""
import io
import json
import secrets
import zlib

from contact_hub_sdk import errors as rpc, types as dto
from telethon import functions, types as tl
from telethon.tl.alltlobjects import tlobjects

from .cache import LimitedWriter
from .downloads import DownloadQueue
from .gif_search import text
from .saved_gifs import bounded
from .sticker_thumbs import _publish, static_format

PACK_LIMIT = 256
DOCUMENT_LIMIT = 512
FILE_BATCH = 32
FILE_LIMIT = 2 * 1024**2
TGS_LIMIT = 64 * 1024
ANIMATION_LIMIT = 512 * 1024
MIMES = {"image/webp": "static", "application/x-tgsticker": "animated", "video/webm": "video"}


def supported(animated=False):
    shared = (functions.messages.GetStickerSetRequest, tl.messages.StickerSet, tl.Document)
    required = ((tl.InputStickerSetAnimatedEmoji, tl.DocumentAttributeSticker) if animated else (
        functions.messages.GetEmojiStickersRequest, functions.messages.GetCustomEmojiDocumentsRequest,
        tl.messages.AllStickers, tl.InputStickerSetID, tl.DocumentAttributeCustomEmoji,
    ))
    return all(tlobjects.get(cls.CONSTRUCTOR_ID) is cls for cls in (*shared, *required))


def pack(set_value, token, installed):
    if (type(set_value) is not tl.StickerSet or set_value.emojis is not True
            or set_value.masks is True or not bounded(set_value.id, 1, 2**63 - 1)
            or not bounded(set_value.access_hash, -2**63, 2**63 - 1)
            or set_value.access_hash == 0 or not text(set_value.title, 512)
            or not bounded(set_value.count, 0, DOCUMENT_LIMIT)):
        raise rpc.Unavailable("Telegram did not return a supported custom emoji pack.")
    return dto.StickerPack(id=token, title=set_value.title, kind="emoji",
                           count=set_value.count, installed=installed)


def observed_document(document, animated=False):
    if (type(document) is not tl.Document or document.mime_type not in MIMES
            or not bounded(document.id, 1, 2**63 - 1)
            or not bounded(document.access_hash, -2**63, 2**63 - 1) or document.access_hash == 0
            or not bounded(document.dc_id, 1, 1000)
            or type(document.file_reference) is not bytes or not 1 <= len(document.file_reference) <= 4096
            or not bounded(document.size, 1, TGS_LIMIT if document.mime_type == "application/x-tgsticker" else FILE_LIMIT)
            or type(document.attributes) is not list or len(document.attributes) > 16):
        return None
    attribute = tl.DocumentAttributeSticker if animated else tl.DocumentAttributeCustomEmoji
    matches = [item for item in document.attributes if type(item) is attribute]
    if len(matches) != 1 or not text(matches[0].alt, 128):
        return None
    if animated and matches[0].mask is True:
        return None
    if not animated and any(type(item) is tl.DocumentAttributeSticker for item in document.attributes):
        return None
    return matches[0]


def valid_id(value):
    return (type(value) is str and 0 < len(value) <= 19 and value.isascii() and value.isdecimal()
            and value[0] != "0" and int(value) < 2**63)


def prepare(catalog, params, method):
    if method == "emoji.pack":
        pair = catalog.emoji_packs.get(params.pack_id)
        if pair is None:
            raise rpc.NotFound(kind="emoji pack")
        return pair
    if method == "emoji.custom_files":
        if (type(params.ids) is not list or not 1 <= len(params.ids) <= FILE_BATCH
                or not all(valid_id(value) for value in params.ids) or len(set(params.ids)) != len(params.ids)):
            raise rpc.InvalidParams(field="ids")
        return {int(value) for value in params.ids}
    if method == "emoji.animated":
        if not text(params.emoji, 128) or not params.emoji.strip():
            raise rpc.InvalidParams(field="emoji")
    return None


def documents(value):
    if type(value) is not tl.messages.StickerSet or type(value.documents) is not list or len(value.documents) > DOCUMENT_LIMIT:
        raise rpc.Unavailable("Telegram did not return bounded emoji documents.")
    return value.documents


async def execute(guard, params, action):
    if guard.method == "emoji.packs":
        result = await guard.call(functions.messages.GetEmojiStickersRequest(hash=0))
        if type(result) is not tl.messages.AllStickers or type(result.sets) is not list or len(result.sets) > PACK_LIMIT:
            raise rpc.Unavailable("Telegram did not return a bounded custom emoji catalog.")
        rows, refs, seen = [], {}, set()
        for item in result.sets:
            token = secrets.token_hex(16)
            rows.append(pack(item, token, True))
            if item.id in seen:
                raise rpc.Unavailable("Telegram returned duplicate custom emoji packs.")
            seen.add(item.id)
            refs[token] = (item.id, item.access_hash)
        await guard.self_identity()
        guard.catalog.emoji_packs = refs
        return dto.PacksResult(packs=rows)
    if guard.method == "emoji.pack":
        result = await guard.call(functions.messages.GetStickerSetRequest(tl.InputStickerSetID(*action), hash=0))
        rows = documents(result)
        info = pack(result.set, params.pack_id, True)
        if (result.set.id, result.set.access_hash) != action:
            raise rpc.Unavailable("The original Telegram custom emoji pack changed.")
        stickers, seen = [], set()
        for document in rows:
            attribute = observed_document(document)
            if attribute is None:
                continue
            if (type(attribute.stickerset) is not tl.InputStickerSetID
                    or attribute.stickerset.id != action[0] or document.id in seen):
                raise rpc.Unavailable("Telegram returned an unrelated custom emoji document.")
            seen.add(document.id)
            stickers.append(dto.Sticker(id=str(document.id), pack_id=params.pack_id,
                                        emoji=attribute.alt, format=MIMES[document.mime_type],
                                        premium=attribute.free is not True))
        await guard.self_identity()
        return dto.PackResult(pack=info, stickers=stickers)
    if guard.method == "emoji.custom_files":
        result = await guard.call(functions.messages.GetCustomEmojiDocumentsRequest(sorted(action)))
        if type(result) is not list or len(result) > len(action):
            raise rpc.Unavailable("Telegram did not return the requested custom emoji documents.")
        seen, files = set(), {}
        for document in result:
            if type(document) not in (tl.Document, tl.DocumentEmpty) or document.id not in action or document.id in seen:
                raise rpc.Unavailable("Telegram returned an unrelated custom emoji document.")
            seen.add(document.id)
            if observed_document(document) is not None:
                path = await download(guard, document)
                if path is not None:
                    files[str(document.id)] = path
        await guard.self_identity()
        return dto.EmojiCustomFilesResult(files=files)
    result = await guard.call(functions.messages.GetStickerSetRequest(tl.InputStickerSetAnimatedEmoji(), hash=0))
    matches = {}
    key = params.emoji.replace("\ufe0f", "")
    for document in documents(result):
        observed = observed_document(document, animated=True)
        if (observed is not None and MIMES[document.mime_type] != "static"
                and observed.alt.replace("\ufe0f", "") == key):
            if document.id in matches:
                raise rpc.Unavailable("Telegram returned duplicate animated emoji documents.")
            matches[document.id] = document
    if len(matches) != 1:
        return dto.PathResult()
    return dto.PathResult(path=await download(guard, next(iter(matches.values()))))


def tgs(data):
    """Expand only one bounded gzip member and keep portable JSON bytes."""
    source = zlib.decompressobj(wbits=31)
    try:
        decoded = source.decompress(data, ANIMATION_LIMIT + 1)
        if len(decoded) > ANIMATION_LIMIT or not source.eof or source.unused_data:
            return None
        parsed = json.loads(decoded)
    except (ValueError, RecursionError, zlib.error):
        return None
    if type(parsed) is not dict or type(parsed.get("layers")) is not list:
        return None
    return decoded


async def download(guard, document):
    queue = guard.data.setdefault("download_queue", DownloadQueue())
    async with queue.slot():
        guard.check()
        sink = LimitedWriter(io.BytesIO(), document.size)
        location = tl.InputDocumentFileLocation(document.id, document.access_hash, document.file_reference, "")
        await guard.awaited(guard.client.download_file, location, file=sink, file_size=document.size, dc_id=document.dc_id)
        if sink.size != document.size:
            raise rpc.Unavailable("Telegram returned an incomplete emoji file.")
        data = sink.stream.getvalue()
        kind = MIMES[document.mime_type]
        if kind == "animated":
            data = tgs(data)
            if data is None:
                return None
            suffix = ".json"
        elif kind == "video":
            if not data.startswith(b"\x1a\x45\xdf\xa3"):
                return None
            suffix = ".webm"
        else:
            suffix = static_format(data, capability="custom_emoji")
        await guard.self_identity()
        return await _publish(guard, data, suffix, limit=FILE_LIMIT)
