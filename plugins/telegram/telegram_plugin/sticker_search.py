"""Explicit literal ordinary PACK search; covers never issue document receipts."""
from datetime import datetime
from contact_hub_sdk import errors as rpc, types as dto
from telethon import functions, types as tl

from . import stickers


def params(query, limit):
    if not isinstance(query, str) or not query:
        raise rpc.InvalidParams(field="query")
    try:
        size = len(query.encode("utf-8"))
    except UnicodeEncodeError:
        raise rpc.InvalidParams(field="query") from None
    if size > 8192:
        raise rpc.InvalidParams(field="query")
    limit = 200 if limit is None else limit
    if type(limit) is not int or not 1 <= limit <= 200:
        raise rpc.InvalidParams(field="limit")
    return query, limit


def covered_sets(response):
    if type(response) is not tl.messages.FoundStickerSets:
        raise rpc.Internal("Telegram did not return a fresh sticker pack search.")
    stickers.signed(response.hash)
    rows = stickers.vector(response.sets)
    private = stickers.Batch(stickers.Catalog())
    packs, pack_ids, document_ids, work = [], set(), set(), 0

    def charge(count):
        nonlocal work
        work += count
        if work > stickers.MAX_REFS:
            raise rpc.NotSupported("Sticker search exceeds the local work limit.")

    for covered in rows:
        if type(covered) not in (tl.StickerSetCovered, tl.StickerSetMultiCovered,
                                tl.StickerSetFullCovered, tl.StickerSetNoCovered):
            raise rpc.Internal("Telegram returned an unsupported sticker pack preview.")
        charge(1)
        pack = covered.set
        item = stickers.pack_info(pack, private)
        if (pack.installed_date is not None and (not isinstance(pack.installed_date, datetime)
                or pack.installed_date.tzinfo is None or pack.installed_date.utcoffset() is None)
                or any(value is not None and type(value) is not bool for value in (pack.archived, pack.emojis, pack.masks))):
            raise rpc.Internal("Telegram returned invalid searched installation observations.")
        if pack.id in pack_ids:
            raise rpc.Internal("Telegram returned duplicate searched pack identities.")
        pack_ids.add(pack.id)
        documents = [covered.cover] if type(covered) is tl.StickerSetCovered else getattr(covered, "covers", getattr(covered, "documents", []))
        documents = stickers.vector(documents)
        charge(len(documents))
        if len(documents) > pack.count or type(covered) is tl.StickerSetFullCovered and len(documents) != pack.count:
            raise rpc.Internal("Telegram returned contradictory searched pack documents.")
        known = set()
        for document in documents:
            stickers.sticker_info(document, private, pack)
            if document.id in document_ids:
                raise rpc.Internal("Telegram returned duplicate searched document identities.")
            document_ids.add(document.id)
            known.add(document.id)
        if type(covered) is tl.StickerSetFullCovered:
            associations, keywords = stickers.vector(covered.packs), stickers.vector(covered.keywords)
            charge(len(associations) + len(keywords))
            for group in associations:
                if type(group) is not tl.StickerPack:
                    raise rpc.Internal("Telegram returned invalid searched emoji associations.")
                stickers.text(group.emoticon, 4096)
                ids = stickers.vector(group.documents)
                charge(len(ids))
                if len(ids) != len(set(ids)) or any(stickers.signed(mid) not in known for mid in ids):
                    raise rpc.Internal("Searched emoji associations refer to another document.")
            for keyword in keywords:
                if type(keyword) is not tl.StickerKeyword or stickers.signed(keyword.document_id) not in known:
                    raise rpc.Internal("Searched keywords refer to another document.")
                words = stickers.vector(keyword.keyword)
                charge(len(words))
                for word in words:
                    stickers.text(word, 4096)
        packs.append((pack, item))
    # Bounds cover the ENTIRE result, including previews hidden by the caller's
    # limit. Private validation refs never become account d/preview/send authority.
    if len(bytes(response)) > stickers.MAX_RESULT_BYTES:
        raise rpc.NotSupported("Sticker search exceeds the local native size limit.")
    private.commit(dto.PacksResult(packs=[item for _, item in packs]))
    return [pack for pack, _ in packs]


async def search(guard):
    batch = stickers.Batch(guard.catalog, epoch=guard.work["epoch"])
    response = await guard(functions.messages.SearchStickerSetsRequest(
        q=guard.work["query"], hash=0, exclude_featured=False))
    packs = covered_sets(response)
    guard.check()
    result = dto.PacksResult(packs=[stickers.pack_info(pack, batch) for pack in packs[:guard.work["limit"]]])
    guard.check()
    return batch.commit(result)
