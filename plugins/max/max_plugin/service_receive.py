"""Keep valid chat previews and capture service numbers before PyMax coerces them."""
from dataclasses import dataclass

_FIELD = "_ch_observed_service_numbers"
_NO_PARENT = object()
_REJECTED_SCOPE = object()


@dataclass(frozen=True)
class _Numbers:
    message_id: str
    chat_id: str
    attachment: str
    sender: int | None
    duration: int | None
    contacts: tuple[int, ...] | None


def _user_id(value):
    return type(value) is int and 0 < value < 2**63


def _message_id(value):
    if type(value) is int and -(2**63) <= value < 2**63:
        return str(value)
    if type(value) is str and 0 < len(value) <= 20:
        try:
            if _message_id(int(value)) == value:
                return value
        except ValueError:
            pass
    return None


def _chat_id(value):
    value = _message_id(value)
    return value if value != "0" else None


def _agrees(row, chat):
    return all(row.get(field) is None or _chat_id(row[field]) == chat for field in ("chatId", "chat_id"))


def capture(payload, *, parent_chat=_NO_PARENT):
    if type(payload) is not dict:
        return payload
    # The pinned Message before-validator replaces the inner chat and post
    # with outer values. Inspect both original scopes before that happens.
    nested = payload.get("message")
    wrapped = type(nested) is dict
    row = nested if wrapped else payload
    parts = row.get("attaches")
    if type(parts) is not list or len(parts) != 1 or type(parts[0]) is not dict:
        return payload
    part = parts[0]
    kind = part.get("_type", part.get("type"))
    if kind not in ("CALL", "CONTROL"):
        return payload
    outer = _chat_id(payload.get("chatId", None if wrapped else payload.get("chat_id")))
    chat = outer if parent_chat is _NO_PARENT else _chat_id(parent_chat)
    post_scoped = any(item.get(field) is not None for item in (payload, row) for field in ("postId", "post_id"))
    if (post_scoped or chat is None or not _agrees(payload, chat)
            or wrapped and (outer != chat or not _agrees(row, chat))):
        observed = _REJECTED_SCOPE
    else:
        message_id = _message_id(row.get("id"))
        if message_id is None or "type" in part:
            return payload
        sender = row.get("sender")
        duration, contacts = None, None
        if kind == "CALL":
            value = part.get("duration")
            if type(value) is int and 0 <= value < 2**31:
                duration = value
            values = part.get("contactIds")
            if ("contact_ids" not in part and type(values) is list and len(values) <= 128
                    and all(_user_id(item) for item in values)):
                contacts = tuple(values)
        observed = _Numbers(message_id, chat, kind, sender if _user_id(sender) else None, duration, contacts)
    # CamelModel keeps the extra on this exact typed row. Untrusted wire data
    # can use the spelling but cannot synthesize our Python evidence.
    marked = {**row, _FIELD: observed}
    return {**payload, "message": marked} if wrapped else marked


def _chat(row):
    if type(row) is not dict:
        return row
    field = "lastMessage" if "lastMessage" in row else "last_message"
    last = row.get(field)
    if last is None:
        return row

    from pydantic import ValidationError
    from pymax.types.domain.message import Message

    try:
        Message.model_validate(last)
    except ValidationError:
        # An unsupported preview must not invalidate its chat or the login.
        # Keep the selected key so a shadowed alias cannot become the preview.
        return {**row, field: None}
    marked = capture(last, parent_chat=row.get("id"))
    return {**row, field: marked} if marked is not last else row


def observe(frame):
    from pymax.protocol import Command, Opcode

    payload = frame.payload
    if type(payload) is not dict:
        return
    if frame.cmd == Command.REQUEST and frame.opcode in (Opcode.NOTIF_MESSAGE, Opcode.MSG_EDIT):
        frame.payload = capture(payload)
    elif frame.cmd == Command.RESPONSE and frame.opcode in (Opcode.LOGIN, Opcode.CHATS_LIST):
        rows = payload.get("chats")
        if type(rows) is list and len(rows) <= 10_000:
            payload = {**payload, "chats": [_chat(row) for row in rows]}
        if frame.opcode == Opcode.LOGIN:
            messages = payload.get("messages")
            if type(messages) is dict and len(messages) <= 10_000:
                payload = {**payload, "messages": {chat: [capture(row, parent_chat=chat) for row in rows]
                    if type(rows) is list and len(rows) <= 10_000 else rows for chat, rows in messages.items()}}
        frame.payload = payload


def _evidence(raw):
    extras = getattr(raw, "model_extra", None)
    return extras.get(_FIELD) if type(extras) is dict else None


def rejected(raw):
    return _evidence(raw) is _REJECTED_SCOPE


def numbers(raw, attachment, chat):
    evidence = _evidence(raw)
    if (type(evidence) is not _Numbers or evidence.message_id != _message_id(raw.id)
            or evidence.chat_id != _chat_id(chat) or evidence.attachment != attachment.type):
        return None, None, None
    sender = evidence.sender
    actor = str(sender) if sender is not None and type(raw.sender) is int and raw.sender == sender else None
    if evidence.attachment != "CALL":
        return actor, None, None
    duration = attachment.duration
    seconds = evidence.duration if type(duration) is int and duration == evidence.duration else None
    targets = None
    if (evidence.contacts is not None and type(attachment.contact_ids) is list
            and tuple(attachment.contact_ids) == evidence.contacts):
        people = list(dict.fromkeys(str(person) for person in evidence.contacts if str(person) != actor))
        targets = people or None
    return actor, seconds, targets
