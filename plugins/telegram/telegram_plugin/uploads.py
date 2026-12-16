"""Validated local file handles and explicit MTProto media/caption flags."""
import asyncio
import mimetypes
import os
import re
import stat
from contextlib import ExitStack, contextmanager
from dataclasses import dataclass, replace
from math import ceil, isfinite
from pathlib import Path

from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.round_video import MAX_ROUND_VIDEO_SECONDS, RoundVideoError, RoundVideoMetadata, round_video_metadata
from telethon import functions, types as tl, utils

from . import round_video_transport, scheduled, scheduled_create
from .actions import fetch
from .cache import MAX_BYTES
from .mapping import entities_to_tl, identifier, message, resolve_chat
from .media_info import media_info
from .mp4 import InvalidVideo, video_track


@dataclass
class Upload:
    stream: object
    size: int
    filename: str
    kind: str
    mime: str
    attributes: list
    spoiler: bool | None
    force_file: bool | None
    ttl: int | None
    fingerprint: tuple
    strict_source: bool
    round_video: RoundVideoMetadata | None = None


@contextmanager
def local_file(path):
    selected = Path(path)
    if not selected.is_absolute() or ".." in selected.parts:
        raise rpc.InvalidParams("Select an absolute local file path.", field="path")
    try:
        fd = os.open(selected, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    except OSError:
        raise rpc.InvalidParams("The selected file cannot be opened.", field="path") from None
    try:
        info = os.fstat(fd)
        if not stat.S_ISREG(info.st_mode) or info.st_size <= 0:
            raise rpc.InvalidParams("Select a nonempty regular file.", field="path")
        if info.st_size > MAX_BYTES:
            raise rpc.NotSupported("The selected file exceeds the upload size limit.", capability="send.file")
        try:
            stream = os.fdopen(fd, "rb")
        except OSError:
            raise rpc.InvalidParams("The selected file cannot be opened.", field="path") from None
    except BaseException:
        # fdopen can fail before a stream has taken ownership (for example,
        # an allocation or descriptor error). Close our descriptor in every
        # validation/wrapping failure, including cancellation-like exceptions.
        try:
            os.close(fd)
        except OSError:
            pass
        raise
    with stream:
        yield stream, info.st_size, selected.name


def fingerprint(info, strict_source):
    parts = (info.st_dev, info.st_ino, info.st_size, info.st_mtime_ns)
    return (*parts, info.st_ctime_ns, info.st_nlink) if strict_source else parts


def round_options(p):
    for name in ("as_file", "caption", "entities", "spoiler", "waveform", "ttl_seconds", "schedule_at"):
        value = getattr(p, name, None)
        if value is not None and (name in ("waveform", "ttl_seconds", "schedule_at") or value):
            raise rpc.InvalidParams("This option cannot be used with a video note.", field=name)
    if p.reply_to and (p.reply_to.quote_text is not None or p.reply_to.quote_offset is not None):
        raise rpc.InvalidParams("Video note replies do not include a quote.", field="reply_to")


def specification(stream, size, basename, p, *, allow_round=False, strict_source=False):
    kind = p.kind or "auto"
    if kind not in ("auto", "photo", "document", "voice", "video", "video_note"):
        raise rpc.InvalidParams(field="kind")
    round_note = kind == "video_note"
    strict_source = strict_source or round_note
    if round_note and not allow_round:
        raise rpc.NotSupported("Video notes are available only as individual messages.", capability="send.video_note")
    before = os.fstat(stream.fileno())
    if round_note:
        round_options(p)
        if before.st_nlink != 1:
            raise rpc.InvalidParams("Select an original recording without additional file links.", field="path")
    header = stream.read(12)
    stream.seek(0)
    image = header.startswith(b"\xff\xd8\xff") or header.startswith(b"\x89PNG\r\n\x1a\n")
    if kind == "auto":
        kind = "photo" if image and not p.as_file else "document"
    if p.as_file:
        if kind == "voice":
            raise rpc.InvalidParams("A voice note cannot be forced to a document.", field="as_file")
        kind = "document"
    if kind == "photo" and not image:
        raise rpc.InvalidParams("Select a JPEG or PNG image, or send it as a document.", field="path")
    filename = getattr(p, "filename", None)
    filename = basename if filename is None else filename
    if not filename or filename in (".", "..") or len(filename.encode("utf-8")) > 255 or any(c in filename for c in "/\\") or any(ord(c) < 32 or ord(c) == 127 for c in filename):
        raise rpc.InvalidParams("Enter a plain file name without a directory.", field="filename")
    supplied_mime = getattr(p, "mime", None)
    if supplied_mime is not None and not re.fullmatch(r"[A-Za-z0-9!#$&^_.+-]+/[A-Za-z0-9!#$&^_.+-]+", supplied_mime):
        raise rpc.InvalidParams(field="mime")
    duration, samples = getattr(p, "duration", None), getattr(p, "waveform", None)
    if kind not in ("voice", "video_note") and (duration is not None or samples is not None):
        raise rpc.InvalidParams("Duration and waveform are currently supported for voice notes.", field="duration" if duration is not None else "waveform")
    if kind == "photo" and supplied_mime is not None:
        raise rpc.InvalidParams("Telegram assigns the MIME type of uploaded photos; use a document to set it.", field="mime")
    mime = supplied_mime or mimetypes.guess_type(filename)[0] or ("audio/ogg" if kind == "voice" else "application/octet-stream")
    attributes = [tl.DocumentAttributeFilename(filename)]
    if kind == "video":
        try:
            seconds, width, height = video_track(stream, size)
        except (InvalidVideo, OSError):
            raise rpc.InvalidParams("Select an MP4 video with readable track metadata.", field="path") from None
        if supplied_mime is not None and supplied_mime != "video/mp4":
            raise rpc.InvalidParams("MP4 videos use the video/mp4 MIME type.", field="mime")
        mime = "video/mp4"
        attributes.append(tl.DocumentAttributeVideo(seconds, width, height))
    round_video = None
    if round_note:
        try:
            round_video = round_video_metadata(stream, size)
        except (RoundVideoError, OSError):
            raise rpc.InvalidParams("Select a square AVC/AAC MP4 recording up to one minute.", field="path") from None
        if supplied_mime is not None and supplied_mime != "video/mp4":
            raise rpc.InvalidParams("Video notes use the video/mp4 MIME type.", field="mime")
        if duration is not None and (type(duration) is not int or duration != round_video.duration_seconds):
            raise rpc.InvalidParams("The video note duration does not match the recording.", field="duration")
        mime = "video/mp4"
        attributes.append(tl.DocumentAttributeVideo(round_video.duration_seconds, round_video.width, round_video.height,
                                                    round_message=True, video_codec="h264"))
    if kind == "voice":
        if duration is None or type(duration) is not int or not 0 <= duration < 2**31:
            raise rpc.InvalidParams("Supply the voice note duration in seconds.", field="duration")
        if not mime.startswith("audio/"):
            raise rpc.InvalidParams("A voice note requires an audio MIME type.", field="mime")
        if p.spoiler:
            raise rpc.InvalidParams("Voice notes cannot use spoiler covers.", field="spoiler")
        if samples is not None and any(type(sample) is not int or not 0 <= sample <= 31 for sample in samples):
            raise rpc.InvalidParams(field="waveform")
        attributes.append(tl.DocumentAttributeAudio(duration=duration, voice=True,
                          waveform=utils.encode_waveform(bytes(samples)) if samples is not None else None))
    ttl = getattr(p, "ttl_seconds", None)
    if ttl is not None and (type(ttl) is not int or not 0 <= ttl < 2**31):
        raise rpc.InvalidParams(field="ttl_seconds")
    info = os.fstat(stream.fileno())
    original = fingerprint(info, strict_source)
    if info.st_size != size or original != fingerprint(before, strict_source):
        raise rpc.InvalidParams("The selected file changed before upload.", field="path")
    return Upload(stream, size, filename, kind, mime, attributes, p.spoiler, p.as_file or kind == "document",
                  ttl, original, strict_source, round_video)


async def caption(client, text, entities):
    text = text or ""
    if len(text) > 1024:
        raise rpc.InvalidParams("Captions must contain at most 1024 characters.", field="caption")
    # Explicit TL entities bypass all Markdown/HTML parsing (parse_mode=None).
    return text, await entities_to_tl(client, text, entities)


def reply_header(p):
    topic = identifier(p.topic_id, "topic_id") if p.topic_id is not None else None
    reply = identifier(p.reply_to.message_id, "reply_to.message_id") if p.reply_to is not None else topic
    return tl.InputReplyToMessage(reply_to_msg_id=reply, top_msg_id=topic) if reply else None


async def upload_media(account, client, spec, *, offset=0, total=None, current=None):
    async def progress(done, _):
        if current is not None:
            current()
        await account.progress(offset + int(done), total or spec.size, direction="upload")
        if current is not None:
            current()
    # Pass a validated, held descriptor; Telethon never reopens a mutable path,
    # treats it as a URL, or infers a different user-visible filename.
    # A held descriptor's .name is an integer. Give Telethon a transport extension
    # explicitly instead of asking its convenience inference to inspect that name.
    # Documents retain the caller's exact display name in their TL attribute.
    transport_name = spec.filename
    if spec.kind == "photo" and Path(transport_name).suffix.lower() not in (".jpg", ".jpeg", ".png"):
        transport_name += ".jpg"
    elif spec.kind in ("video", "video_note") and Path(transport_name).suffix.lower() != ".mp4":
        transport_name += ".mp4"
    elif not Path(transport_name).suffix:
        transport_name += ".bin"
    handle = await client.upload_file(spec.stream, file_size=spec.size, file_name=transport_name,
                                      progress_callback=progress)
    info = os.fstat(spec.stream.fileno())
    if fingerprint(info, spec.strict_source) != spec.fingerprint:
        raise rpc.InvalidParams("The selected file changed during upload.", field="path")
    if isinstance(handle, (tl.InputFile, tl.InputFileBig)):
        if spec.kind == "photo":
            return tl.InputMediaUploadedPhoto(handle, spoiler=spec.spoiler, ttl_seconds=spec.ttl)
        return tl.InputMediaUploadedDocument(handle, mime_type=spec.mime, attributes=spec.attributes,
                     force_file=spec.force_file, spoiler=spec.spoiler, ttl_seconds=spec.ttl)
    raise rpc.Internal("Telegram did not return an upload handle.")


async def confirmations(client, peer, chat_id, response, random_ids):
    if isinstance(response, tl.UpdateShortSentMessage) and len(random_ids) == 1:
        ids = {random_ids[0]: response.id}
    else:
        ids = {u.random_id: u.id for u in getattr(response, "updates", []) if isinstance(u, tl.UpdateMessageID)}
    messages = {}
    for update in getattr(response, "updates", []):
        if isinstance(update, (tl.UpdateNewMessage, tl.UpdateNewChannelMessage)):
            item = message(update.message)
            if item is not None and item.chat_id == chat_id:
                messages[int(item.id)] = item
    result = []
    for random_id in random_ids:
        mid = ids.get(random_id)
        if mid is None:
            raise rpc.Internal("Telegram accepted the media without a matching message confirmation.")
        item = messages.get(mid)
        if item is None:
            _, item = await fetch(client, peer, chat_id, mid)
        if item is None:
            raise rpc.Internal("Telegram did not return the sent media message.")
        result.append(item)
    return result


def native_media_id(media):
    if isinstance(media, tl.MessageMediaPhoto) and isinstance(media.photo, tl.Photo):
        return "photo", media.photo.id
    if isinstance(media, tl.MessageMediaDocument) and isinstance(media.document, tl.Document):
        return "document", media.document.id
    return None


async def store_media(client, peer, uploaded, spec):
    stored = await client(functions.messages.UploadMediaRequest(peer=peer, media=uploaded))
    if spec.kind == "photo" and isinstance(stored, tl.MessageMediaPhoto) and isinstance(stored.photo, tl.Photo):
        return tl.InputMediaPhoto(utils.get_input_photo(stored.photo), spoiler=spec.spoiler), stored
    if spec.kind != "photo" and isinstance(stored, tl.MessageMediaDocument) and isinstance(stored.document, tl.Document):
        return tl.InputMediaDocument(utils.get_input_document(stored.document), spoiler=spec.spoiler), stored
    raise rpc.Internal("Telegram did not return the uploaded media.")


def album_confirmations(p, response, inputs, expected_media):
    failure = "Telegram did not return the exact native album confirmation."
    expected_ids = {item.random_id for item in inputs}
    if len(expected_ids) != len(inputs):
        raise rpc.Internal(failure)
    ids, received, group_members = {}, {}, {}
    updates = getattr(response, "updates", [])
    for update in updates:
        if isinstance(update, tl.UpdateMessageID) and update.random_id in expected_ids:
            if update.random_id in ids or not 0 < update.id < 2**31:
                raise rpc.Internal(failure)
            ids[update.random_id] = update.id
    if len(ids) != len(inputs) or len(set(ids.values())) != len(inputs):
        raise rpc.Internal(failure)
    mapped_ids = set(ids.values())
    for update in updates:
        if isinstance(update, (tl.UpdateNewMessage, tl.UpdateNewChannelMessage)):
            item = message(update.message)
            if item is None or item.chat_id != p.chat_id:
                continue
            if item.grouped_id is not None:
                group_members.setdefault(item.grouped_id, set()).add(update.message.id)
            if update.message.id in mapped_ids:
                if update.message.id in received:
                    raise rpc.Internal(failure)
                received[update.message.id] = item, native_media_id(update.message.media)
    result = []
    reply_id = p.reply_to.message_id if p.reply_to else p.topic_id
    for sent, media_id in zip(inputs, expected_media, strict=True):
        pair = received.get(ids[sent.random_id])
        if pair is None:
            raise rpc.Internal(failure)
        item, observed_media = pair
        if (item.direction != "out" or item.topic_id != p.topic_id or item.text != sent.message
                or item.grouped_id is None or item.grouped_id == "0" or media_id != observed_media
                or item.reply_to and (item.reply_to.message_id != reply_id or item.reply_to.chat_id not in (None, p.chat_id))
                or p.reply_to and item.reply_to is None
                or result and item.grouped_id != result[0].grouped_id):
            raise rpc.Internal(failure)
        result.append(item)
    if group_members[result[0].grouped_id] != mapped_ids:
        raise rpc.Internal(failure)
    return result


def exact_round_document(media, spec):
    if not isinstance(media, tl.MessageMediaDocument) or not isinstance(media.document, tl.Document):
        return False
    document = media.document
    video = [attribute for attribute in document.attributes if isinstance(attribute, tl.DocumentAttributeVideo)]
    if (len(video) != 1 or type(document.id) is not int or not document.id or document.mime_type != "video/mp4" or document.size != spec.size
            or media.spoiler or media.voice or media.ttl_seconds
            or any(isinstance(attribute, (tl.DocumentAttributeAnimated, tl.DocumentAttributeAudio))
                   for attribute in document.attributes)):
        return False
    attribute = video[0]
    duration = attribute.duration
    return (attribute.round_message is True and not attribute.nosound and (attribute.w, attribute.h) == (spec.round_video.width, spec.round_video.height)
            and attribute.video_codec in (None, "h264") and type(duration) in (float, int) and isfinite(duration)
            and 0 < duration <= MAX_ROUND_VIDEO_SECONDS and ceil(duration) == spec.round_video.duration_seconds
            and (duration == spec.round_video.duration_seconds or abs(duration * 1000 - spec.round_video.duration_ms) <= 1))


def short_round_document(media, spec):
    """Report partial evidence from the original short response only."""
    if exact_round_document(media, spec):
        return True, media.document.id
    if (not isinstance(media, tl.MessageMediaDocument) or media.spoiler or media.voice or media.ttl_seconds
            or media.alt_documents is not None or media.video_cover is not None or media.video_timestamp is not None
            or media.nopremium or media.video and media.round is not True):
        return False, None
    document = media.document
    if document is None and media.round is True:
        return True, None
    if isinstance(document, tl.DocumentEmpty) and type(document.id) is int and document.id > 0:
        return True, document.id
    return False, None


async def original_round_result(client, peer, params, request, response, spec, current):
    current()
    error = "Telegram did not confirm the original video note."
    raw, item = None, None
    short_document_id = None
    if isinstance(response, tl.UpdateShortSentMessage):
        if response.out is not True:
            raise rpc.Internal(error)
        message_id = response.id
        if response.media is not None:
            consistent, short_document_id = short_round_document(response.media, spec)
            if not consistent:
                raise rpc.Internal(error)
    else:
        updates = getattr(response, "updates", [])
        ids = [row.id for row in updates if isinstance(row, tl.UpdateMessageID) and row.random_id == request.random_id]
        if len(ids) != 1:
            raise rpc.Internal(error)
        message_id = ids[0]
        candidates = [row.message for row in updates
                      if isinstance(row, (tl.UpdateNewMessage, tl.UpdateNewChannelMessage))
                      and row.message.id == message_id]
        if len(candidates) > 1:
            raise rpc.Internal(error)
        if candidates:
            raw = candidates[0]
            item = message(raw)
    if type(message_id) is not int or not 0 < message_id < 2**31:
        raise rpc.Internal(error)
    if raw is None:
        raw, item = await fetch(client, peer, params.chat_id, message_id)
        current()
    if (item is None or item.id != str(message_id) or item.chat_id != params.chat_id or item.topic_id != params.topic_id
            or item.direction != "out" or item.grouped_id is not None or item.text or item.entities
            or getattr(raw, "from_scheduled", False) or not exact_round_document(raw.media, spec)
            or short_document_id is not None and raw.media.document.id != short_document_id
            or item.media is None or item.media.kind != "video_note"):
        raise rpc.Internal(error)
    expected_reply = params.reply_to.message_id if params.reply_to else params.topic_id
    if ((params.reply_to and item.reply_to is None)
            or item.reply_to and (item.reply_to.message_id != expected_reply
                                  or item.reply_to.chat_id not in (None, params.chat_id))):
        raise rpc.Internal(error)
    return replace(item, media=replace(item.media, duration=spec.round_video.duration_seconds))


async def send_round_file(account, client, p, current, send_final):
    current()
    reply = reply_header(p)
    with local_file(p.path) as (stream, size, filename):
        spec = specification(stream, size, filename, p, allow_round=True)
        if send_final is None:
            writer = round_video_transport.Writer(client, current)
            current = writer.check
            send_final = writer.send
        peer = await resolve_chat(client, p.chat_id)
        current()
        await account.progress(0, size, direction="upload", force=True)
        current()
        media = await upload_media(account, client, spec, current=current)
        current()
        request = functions.messages.SendMediaRequest(peer=peer, media=media, message="", reply_to=reply, silent=p.silent)

        def check_file():
            if fingerprint(os.fstat(spec.stream.fileno()), True) != spec.fingerprint:
                raise rpc.InvalidParams("The selected file changed during upload.", field="path")

        try:
            received = await send_final(request, check_file)
            result = await original_round_result(client, peer, p, request, received, spec, current)
            await account.progress(size, size, direction="upload", force=True)
            current()
        except (Exception, asyncio.CancelledError):
            raise rpc.NetworkError("The original video note may have been sent. Check the conversation.",
                                   outcome="unknown", retry_safe=False) from None
        return dto.MessageResult(message=result)


async def send_file(account, client, p, *, current=None, send_final=None):
    if p.kind == "video_note":
        if current is None:
            raise rpc.Unavailable("The original video note sender is unavailable.")
        return await send_round_file(account, client, p, current, send_final)
    text, entities = await caption(client, p.caption, p.entities)
    reply = reply_header(p)
    with local_file(p.path) as (stream, size, filename):
        spec = specification(stream, size, filename, p)
        peer = await resolve_chat(client, p.chat_id)
        await account.progress(0, size, direction="upload", force=True)
        media = await upload_media(account, client, spec)
        request = functions.messages.SendMediaRequest(peer=peer, media=media, message=text, entities=entities,
                                                      reply_to=reply, silent=p.silent)
        response = await client(request)
        result = await confirmations(client, peer, p.chat_id, response, [request.random_id])
        await account.progress(size, size, direction="upload", force=True)
    return dto.MessageResult(message=result[0])


def check_scheduled_media(media, projected, spec):
    if projected is None or projected.kind != spec.kind or media.ttl_seconds is not None:
        raise scheduled.fail()
    if spec.kind == "photo":
        if getattr(media, "live_photo", False) or getattr(media, "video", None) is not None:
            raise scheduled.fail()
    elif (media.round or media.voice or spec.kind != "video" and media.video
            or projected.filename != spec.filename or projected.mime != spec.mime or projected.bytes != spec.size):
        raise scheduled.fail()


def check_source(spec):
    if fingerprint(os.fstat(spec.stream.fileno()), spec.strict_source) != spec.fingerprint:
        raise rpc.InvalidParams("The selected file changed during upload.", field="path")


async def stage_scheduled_media(account, client, peer, spec, current, *, offset=0, total=None):
    current()
    check_source(spec)
    uploaded = await upload_media(account, client, spec, offset=offset, total=total, current=current)
    current()
    # UploadMedia installs a concrete media identity without enqueuing a
    # message. The delayed send and its original receipt must both use it.
    media, stored = await store_media(client, peer, uploaded, spec)
    current()
    check_source(spec)
    check_scheduled_media(stored, media_info(stored), spec)
    expected = native_media_id(stored)
    if expected is None or type(expected[1]) is not int or expected[1] == 0:
        raise scheduled.fail()
    return media, expected


def confirm_scheduled_media(raw, result, input_media, expected, spec):
    if (raw.invert_media or raw.offline or native_media_id(raw.media) != expected
            or bool(raw.media.spoiler) != bool(input_media.spoiler)):
        raise scheduled.fail()
    check_scheduled_media(raw.media, result.media, spec)


async def send_scheduled_file(account, client, p, current):
    when = scheduled.date_for_write(p.schedule_at)
    if (p.kind in ("voice", "video_note") or p.ttl_seconds is not None
            or p.reply_to is not None and (p.reply_to.quote_text is not None or p.reply_to.quote_offset is not None)):
        raise rpc.NotSupported("Telegram can schedule ordinary attachments with unquoted replies.",
                               capability=scheduled_create.FILE_CAPABILITY)
    reply = reply_header(p)
    writer = round_video_transport.Writer(client, current)
    original_data = account.data

    def check_current():
        writer.check()
        scheduled.date_for_write(when)

    with local_file(p.path) as (stream, size, filename):
        spec = specification(stream, size, filename, p, strict_source=True)
        text, entities = await caption(client, p.caption, p.entities)
        check_current()
        peer = await resolve_chat(client, p.chat_id)
        check_current()
        if not scheduled.exact_peer(peer, p.chat_id):
            raise scheduled.fail()
        await account.progress(0, size, direction="upload", force=True)
        media, expected = await stage_scheduled_media(account, client, peer, spec, check_current)

        def check_input():
            check_current()
            check_source(spec)

        check_input()
        request = functions.messages.SendMediaRequest(
            peer=peer, media=media, message=text, entities=entities, reply_to=reply, silent=p.silent, schedule_date=when)
        scheduled.changed(account)
        try:
            response = await writer.send_scheduled_file(request, check_input)
            raw, result = scheduled_create.confirmed_message(response, p, request)
            confirm_scheduled_media(raw, result, media, expected, spec)
            await account.progress(size, size, direction="upload", force=True)
            writer.check()
        except (Exception, asyncio.CancelledError):
            raise scheduled.unknown() from None
        finally:
            if account.data is original_data:
                scheduled.changed(account)
    return dto.MessageResult(message=result)


async def prepare_album(client, p, stack, *, strict_source=False):
    if not 2 <= len(p.items) <= 10:
        raise rpc.InvalidParams("Select between two and ten album files.", field="items")
    prepared = []
    # Validate/open every item before the first upload or send operation.
    for index, item in enumerate(p.items):
        text, entities = item.caption, item.entities
        if index == 0:
            if p.caption is not None:
                if text is not None:
                    raise rpc.InvalidParams("Use one caption for the first album item.", field="caption")
                text = p.caption
            if p.entities is not None:
                if entities is not None:
                    raise rpc.InvalidParams("Use one entity list for the first album item.", field="entities")
                entities = p.entities
        text, entities = await caption(client, text, entities)
        stream, size, filename = stack.enter_context(local_file(item.path))
        if item.kind in ("voice", "video_note"):
            raise rpc.NotSupported("Voice and video notes cannot be sent in albums.", capability="send.album")
        spec = specification(stream, size, filename, item, strict_source=strict_source)
        prepared.append((spec, text, entities))
    kinds = {spec.kind for spec, _, _ in prepared}
    if "document" in kinds and len(kinds) != 1:
        raise rpc.NotSupported("Photo and video albums cannot contain documents.", capability="send.album")
    return prepared


async def stage_album(account, client, peer, prepared, total, *, current=None):
    inputs, expected_media, offset = [], [], 0
    for spec, text, entities in prepared:
        if current is None:
            uploaded = await upload_media(account, client, spec, offset=offset, total=total)
            media, stored = await store_media(client, peer, uploaded, spec)
            expected = native_media_id(stored)
        else:
            media, expected = await stage_scheduled_media(account, client, peer, spec, current, offset=offset, total=total)
        inputs.append(tl.InputSingleMedia(media=media, message=text, entities=entities))
        expected_media.append(expected)
        offset += spec.size
    if len({item.random_id for item in inputs}) != len(inputs):
        raise rpc.Internal("Telegram album members do not have distinct request IDs.")
    return inputs, expected_media


async def send_album(account, client, p):
    if p.schedule_at is not None:
        raise rpc.NotSupported("Scheduled Telegram albums require an original sender.",
                               capability=scheduled_create.ALBUM_CAPABILITY)
    reply = reply_header(p)
    with ExitStack() as stack:
        prepared = await prepare_album(client, p, stack)
        peer = await resolve_chat(client, p.chat_id)
        total = sum(spec.size for spec, _, _ in prepared)
        await account.progress(0, total, direction="upload", force=True)
        inputs, expected_media = await stage_album(account, client, peer, prepared, total)
        request = functions.messages.SendMultiMediaRequest(peer=peer, multi_media=inputs, reply_to=reply, silent=p.silent)
        response = await client(request)
        result = album_confirmations(p, response, inputs, expected_media)
        await account.progress(total, total, direction="upload", force=True)
    return dto.MessagesResult(messages=result)


async def send_scheduled_album(account, client, p, current):
    when = scheduled.date_for_write(p.schedule_at)
    if p.reply_to is not None and (p.reply_to.quote_text is not None or p.reply_to.quote_offset is not None):
        raise rpc.NotSupported("Scheduled Telegram albums support unquoted replies.",
                               capability=scheduled_create.ALBUM_CAPABILITY)
    reply = reply_header(p)
    writer = round_video_transport.Writer(client, current)
    original_data = account.data

    def check_current():
        writer.check()
        scheduled.date_for_write(when)

    with ExitStack() as stack:
        prepared = await prepare_album(client, p, stack, strict_source=True)

        def check_inputs():
            check_current()
            for spec, _, _ in prepared:
                check_source(spec)

        check_inputs()
        peer = await resolve_chat(client, p.chat_id)
        check_inputs()
        if not scheduled.exact_peer(peer, p.chat_id):
            raise scheduled.fail()
        total = sum(spec.size for spec, _, _ in prepared)
        await account.progress(0, total, direction="upload", force=True)
        inputs, expected_media = await stage_album(account, client, peer, prepared, total, current=check_current)
        check_inputs()
        request = functions.messages.SendMultiMediaRequest(
            peer=peer, multi_media=inputs, reply_to=reply, silent=p.silent, schedule_date=when)
        scheduled.changed(account)
        try:
            response = await writer.send_scheduled_album(request, check_inputs)
            confirmed = scheduled_create.confirmed_album(response, p, request)
            for (raw, result), sent, expected, (spec, _, _) in zip(confirmed, inputs, expected_media, prepared, strict=True):
                confirm_scheduled_media(raw, result, sent.media, expected, spec)
            await account.progress(total, total, direction="upload", force=True)
            writer.check()
        except (Exception, asyncio.CancelledError):
            raise scheduled.unknown() from None
        finally:
            if account.data is original_data:
                scheduled.changed(account)
    return dto.MessagesResult(messages=[item for _, item in confirmed])
