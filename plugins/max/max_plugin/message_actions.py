"""MAX-native reactions, polls, single-message forwarding and message pins."""
from __future__ import annotations

from contact_hub_sdk import Forbidden, NotFound, NotSupported, PluginError, types as T

from . import groups, mapping

# The modern typed-chat methods are present in the pinned first-party client,
# while the pinned transport deliberately accepts integer opcodes it does not name.
PIN_CHANGE = 242
MAX_POLL_OPTIONS = 10


def reaction_rows(info):
    if not isinstance(info, dict):
        raise PluginError("MAX returned invalid reaction data")
    mine = info.get("yourReaction")
    rows = info.get("counters", [])
    if not isinstance(rows, list) or len(rows) > 256 or mine is not None and not emoji(mine):
        raise PluginError("MAX returned invalid reaction data")
    seen = set()
    result = []
    for row in rows:
        name, count = (row.get("reaction"), row.get("count")) if isinstance(row, dict) else (None, None)
        if not emoji(name) or name in seen or type(count) is not int or not 0 <= count < 2**31:
            raise PluginError("MAX returned an invalid reaction counter")
        seen.add(name)
        result.append(T.Reaction(key=T.ReactionKey(emoji=name), count=count, mine=name == mine))
    if mine is not None and (mine not in seen or not any(r.mine and r.count > 0 for r in result)):
        raise PluginError("MAX returned conflicting viewer reaction data")
    return result


def emoji(value):
    return isinstance(value, str) and 1 <= len(value.encode()) <= 64 and any(ord(c) >= 0x2000 for c in value) and all(ord(c) >= 32 for c in value)


async def reactions_for(adapter, invoke, check, chat_id, message_id):
    from pymax.api.response import require_payload_dict
    from pymax.protocol import Opcode

    response = await invoke(Opcode.MSG_GET_REACTIONS, {"chatId": chat_id, "messageIds": [message_id]})
    check()
    rows = require_payload_dict(response).get("messagesReactions")
    if not isinstance(rows, dict) or set(rows) - {str(message_id)}:
        raise PluginError("MAX did not confirm reaction data for the requested message")
    # The first-party command-180 caller maps an absent requested entry to {}.
    return reaction_rows(rows.get(str(message_id), {}))


async def reaction_policy(adapter, invoke, check, chat_id):
    from .adapter import response_id
    from pymax.api.response import require_payload_dict
    from pymax.protocol import Opcode

    row = await adapter._one_chat(invoke, check, chat_id)
    _, chat = groups.chat_fields(row)
    settings = None
    if chat.type in {"CHAT", "CHANNEL"}:
        response = await invoke(Opcode.REACTIONS_SETTINGS_GET_BY_CHAT_ID, {"chatIds": [chat_id]})
        check()
        rows = require_payload_dict(response).get("chatReactionsSettings")
        if (not isinstance(rows, list) or len(rows) != 1 or not isinstance(rows[0], dict)
                or response_id(rows[0].get("chatId")) != chat_id or type(rows[0].get("isActive")) is not bool):
            raise PluginError("MAX did not confirm reaction settings for this chat")
        settings = rows[0]
        if settings["isActive"] is False:
            return []
    elif chat.type != "DIALOG":
        raise NotSupported("MAX reactions are unavailable in this conversation")
    response = await invoke(Opcode.ASSETS_UPDATE, {"type": "REACTION", "sync": 0})
    check()
    rows = require_payload_dict(response).get("sections")
    if not isinstance(rows, list):
        raise PluginError("MAX did not return reaction catalogue sections")
    sections = [row for row in rows if isinstance(row, dict) and row.get("type") == "REACTION" and row.get("id") == "POPULAR"]
    if len(sections) != 1 or not isinstance(sections[0].get("reactions"), list):
        raise PluginError("MAX did not return the popular reaction catalogue")
    ids = [response_id(value) for value in sections[0]["reactions"]]
    if len(ids) > 256 or len(ids) != len(set(ids)):
        raise PluginError("MAX returned an invalid reaction catalogue")
    if not ids:
        return []
    response = await invoke(Opcode.ASSETS_GET_BY_IDS, {"type": "ANIMOJI", "ids": ids})
    check()
    rows = require_payload_dict(response).get("animojis")
    if not isinstance(rows, list) or len(rows) != len(ids):
        raise PluginError("MAX did not return the selected reaction emoji")
    found = {}
    for row in rows:
        ident = response_id(row.get("id")) if isinstance(row, dict) else None
        if ident not in ids or ident in found or not emoji(row.get("emoji")):
            raise PluginError("MAX returned a conflicting reaction catalogue entry")
        found[ident] = row["emoji"]
    allowed = list(dict.fromkeys(found[ident] for ident in ids))
    if settings is not None:
        included = settings.get("included", False)
        filter = settings.get("reactionIds", [])
        if type(included) is not bool or not isinstance(filter, list) or len(filter) > 256 or any(not emoji(v) for v in filter):
            raise PluginError("MAX returned invalid reaction allow-list settings")
        allowed = [value for value in allowed if (value in filter) == included]
    return allowed


async def set_reaction(adapter, chat_id, message_id, selected, dispatch):
    from pymax.api.response import require_payload_dict
    from pymax.protocol import Opcode

    invoke, me, check = adapter._session()
    raw = await adapter._one_message(invoke, check, chat_id, message_id)
    if raw is None:
        raise NotFound(kind="message")
    if selected is not None and selected not in await reaction_policy(adapter, invoke, check, chat_id):
        raise Forbidden("MAX does not allow this reaction in the requested chat")
    params = {"chatId": chat_id, "messageId": message_id}
    opcode = Opcode.MSG_CANCEL_REACTION
    if selected is not None:
        params["reaction"] = {"reactionType": "EMOJI", "id": selected}
        opcode = Opcode.MSG_REACTION
    dispatch()
    reply = await invoke(opcode, params)
    check()
    ack = require_payload_dict(reply)
    rows = (reaction_rows(ack["reactionInfo"]) if "reactionInfo" in ack
            else await reactions_for(adapter, invoke, check, chat_id, message_id))
    if [r.key.emoji for r in rows if r.mine] != ([] if selected is None else [selected]):
        raise PluginError("MAX did not confirm the requested viewer reaction")
    result = mapping.message(raw, me, chat_id)
    result.reactions = rows
    return result


def poll_attachment(message):
    if len(message.attaches) == 1 and message.attaches[0].type == "POLL":
        poll = message.attaches[0]
        if poll.version in {1, 2}:
            return poll
    return None


def project_poll(poll, state=None):
    if state is None:
        state = poll.state
    if not 2 <= len(poll.answers) <= 128:
        raise PluginError("MAX returned an invalid poll")
    ids = set()
    options = []
    counters = {}
    for row in state.result or []:
        if type(row.answer_id) is not int or row.answer_id in counters or row.vote_count < 0:
            raise PluginError("MAX returned an invalid poll result")
        counters[row.answer_id] = row
    for answer in poll.answers:
        ident = answer.answer_id
        if type(ident) is not int or not 0 <= ident <= 127 or ident in ids or not answer.text:
            raise PluginError("MAX did not return distinct named poll choices")
        ids.add(ident)
        row = counters.get(ident)
        options.append(T.PollOption(id=str(ident), text=answer.text, votes=row.vote_count if row else 0,
                                    chosen=bool(row.options & 1) if row else False))
    if any(ident not in ids for ident in counters) or state.total < 0:
        raise PluginError("MAX returned a result for another poll")
    return T.Poll(id=str(poll.poll_id), question=poll.title, options=options, total_voters=state.total,
                  anonymous=bool(poll.settings & 1), multiple=bool(poll.settings & 2),
                  closed=bool(poll.settings & 8), quiz=bool(poll.settings & 16))


def pull_sent(payload, chat_id):
    from .adapter import response_id

    if "message" not in payload:
        return payload
    if response_id(payload.get("chatId")) != chat_id or payload.get("postId") is not None:
        raise PluginError("MAX acknowledgment identifies another conversation")
    return payload["message"]


async def forward(adapter, from_chat, to_chat, mid, dispatch):
    from .adapter import native_message, response_id
    from pymax.api.response import require_payload_dict
    from pymax.protocol import Opcode

    invoke, me, check = adapter._session()
    original = await adapter._one_message(invoke, check, from_chat, mid)
    if original is None or original.type != "USER":
        raise NotFound(kind="message")
    cid = adapter._next_cid()
    request = {"chatId": to_chat, "notify": True, "message": {
        "cid": cid, "attaches": [], "link": {"type": "FORWARD", "chatId": from_chat, "messageId": mid}}}
    dispatch()
    reply = await invoke(Opcode.MSG_SEND, request)
    check()
    row = pull_sent(require_payload_dict(reply), to_chat)
    raw = native_message(row, to_chat)
    link = row.get("link")
    source = link.get("message") if isinstance(link, dict) else None
    if (raw.sender != me or raw.type != "USER" or raw.status == "REMOVED" or raw.cid not in {None, cid}
            or not isinstance(link, dict) or link.get("type") != "FORWARD" or response_id(link.get("chatId")) != from_chat
            or not isinstance(source, dict) or response_id(source.get("id")) != mid):
        raise PluginError("MAX did not confirm the requested message forward")
    if source.get("chatId") is not None and response_id(source["chatId"]) != from_chat:
        raise PluginError("MAX forward source conversation is inconsistent")
    return mapping.message(raw, me, to_chat)


async def create_poll(adapter, chat_id, params, reply_to, dispatch):
    from .adapter import native_message, validate_reply_ack
    from pymax.api.response import require_payload_dict
    from pymax.protocol import Opcode

    invoke, me, check = adapter._session()
    flags = int(params.anonymous is not False) | (2 if params.multiple else 0) | 4
    poll = {"_type": "POLL", "title": params.question, "answers": [{"text": text} for text in params.options], "settings": flags}
    cid = adapter._next_cid()
    item = {"cid": cid, "attaches": [poll]}
    if reply_to is not None:
        item["link"] = {"type": "REPLY", "messageId": reply_to}
    dispatch()
    reply = await invoke(Opcode.MSG_SEND, {"chatId": chat_id, "notify": True, "message": item})
    check()
    row = pull_sent(require_payload_dict(reply), chat_id)
    if reply_to is not None:
        validate_reply_ack(row, chat_id, reply_to, me, cid)
    raw = native_message(row, chat_id)
    att = poll_attachment(raw)
    if (raw.sender != me or raw.type != "USER" or raw.status == "REMOVED" or raw.cid not in {None, cid}
            or att is None or att.title != params.question or int(att.settings) & 31 != flags
            or [a.text for a in att.answers] != params.options):
        raise PluginError("MAX did not confirm the requested poll")
    return mapping.message(raw, me, chat_id)


async def vote_poll(adapter, chat_id, mid, option_ids, dispatch):
    from pymax.api.response import require_payload_dict
    from pymax.protocol import Opcode
    from pymax.types.domain.attachments.poll import PollState

    invoke, me, check = adapter._session()
    raw = await adapter._one_message(invoke, check, chat_id, mid)
    poll = poll_attachment(raw) if raw is not None else None
    if poll is None:
        raise NotFound(kind="poll")
    current = project_poll(poll)
    if (current.closed or (not current.multiple and len(option_ids) > 1)
            or not set(option_ids).issubset({option.id for option in current.options})
            or (not poll.settings & 4 and any(option.chosen for option in current.options))):
        raise Forbidden("MAX cannot submit the selected vote")
    dispatch()
    reply = await invoke(Opcode.SEND_VOTE, {"chatId": chat_id, "messageId": mid, "pollId": poll.poll_id,
                                           "answersIds": [int(value) for value in option_ids]})
    check()
    data = require_payload_dict(reply).get("state")
    result = mapping.message(raw, me, chat_id)
    result.poll = project_poll(poll, PollState.model_validate(poll_state(data)))
    if {row.id for row in result.poll.options if row.chosen} != set(option_ids):
        raise PluginError("MAX did not confirm the selected poll vote")
    return result


async def close_poll(adapter, chat_id, mid, dispatch):
    from .adapter import native_message
    from pymax.api.response import require_payload_dict
    from pymax.protocol import Opcode

    invoke, me, check = adapter._session()
    raw = await adapter._one_message(invoke, check, chat_id, mid)
    poll = poll_attachment(raw) if raw is not None else None
    if poll is None:
        raise NotFound(kind="poll")
    if raw.sender != me or raw.type != "USER" or poll.settings & 8 or poll.settings & 16:
        raise Forbidden("MAX can close an active ordinary poll owned by this account")
    dispatch()
    reply = await invoke(Opcode.MSG_EDIT, {"chatId": chat_id, "messageId": mid, "attachments": [{
        "_type": "POLL", "pollId": poll.poll_id, "title": poll.title, "settings": int(poll.settings) | 8,
        "answers": [{"text": answer.text} for answer in poll.answers],
    }]})
    check()
    result = native_message(require_payload_dict(reply).get("message"), chat_id)
    changed = poll_attachment(result)
    if (result.id != mid or result.sender != me or result.status == "REMOVED" or result.time != raw.time
            or changed is None or changed.poll_id != poll.poll_id or changed.title != poll.title
            or int(changed.settings) != (int(poll.settings) | 8)
            or [(a.answer_id, a.text) for a in changed.answers] != [(a.answer_id, a.text) for a in poll.answers]):
        raise PluginError("MAX did not confirm closure of the requested poll")
    return mapping.message(result, me, chat_id)


def poll_state(data):
    if not isinstance(data, dict):
        raise PluginError("MAX returned an invalid poll state")
    state = {"voterPreviewIds": [], **data}
    if isinstance(state.get("result"), list):
        state["result"] = [{"votes": [], **row} if isinstance(row, dict) else row for row in state["result"]]
    return state


def normalize_polls(row):
    attaches = row.get("attaches")
    if not isinstance(attaches, list) or not any(isinstance(a, dict) and a.get("_type") == "POLL" for a in attaches):
        return row
    normalized = []
    for att in attaches:
        if isinstance(att, dict) and att.get("_type") == "POLL" and isinstance(att.get("state"), dict):
            att = {**att, "state": poll_state(att["state"])}
        normalized.append(att)
    return {**row, "attaches": normalized}


def pin_chat(chat):
    variant = {"DIALOG": 0, "CHAT": 1, "CHANNEL": 2}.get(chat.type)
    if variant is None:
        raise NotSupported("MAX cannot address pins in this conversation")
    return {"type": variant, "primaryId": chat.id}


def matches_pin_chat(raw, expected):
    from .adapter import response_id

    return (isinstance(raw, dict) and type(raw.get("type")) is int and raw["type"] == expected["type"]
            and response_id(raw.get("primaryId")) == expected["primaryId"] and raw.get("secondaryId") is None)


async def change_pin(adapter, chat_id, mid, pin, silent, for_me, dispatch):
    from .adapter import response_id
    from pymax.api.response import require_payload_dict

    invoke, _, check = adapter._session()
    if mid is not None and await adapter._one_message(invoke, check, chat_id, mid) is None:
        raise NotFound(kind="message")
    raw = await adapter._one_chat(invoke, check, chat_id)
    _, chat = groups.chat_fields(raw)
    scope = pin_chat(chat)
    action = 0 if pin else 1 if mid is not None else 2
    request = {"chatId": scope, "action": action, "notify": not silent}
    if mid is not None:
        request["messageIds"] = [mid]
    if pin:
        request["forMe"] = for_me
    dispatch()
    response = await invoke(PIN_CHANGE, request)
    check()
    row = require_payload_dict(response).get("pinnedMessagesState")
    if (not isinstance(row, dict) or not matches_pin_chat(row.get("chatId"), scope)
            or type(row.get("lastAction")) is not int or row["lastAction"] != action):
        raise PluginError("MAX did not confirm the requested pin operation")
    if mid is None:
        if type(row.get("totalPinnedMessagesCount")) is not int or row["totalPinnedMessagesCount"] != 0:
            raise PluginError("MAX did not confirm a cleared pin list")
    else:
        ids = row.get("changedPinnedMessageIds")
        if not isinstance(ids, list) or len(ids) != 1 or response_id(ids[0]) != mid:
            raise PluginError("MAX did not confirm the requested message pin")
        if pin and (type(row.get("changedPinnedMessageType")) is not int or row["changedPinnedMessageType"] != (2 if for_me else 1)):
            raise PluginError("MAX did not confirm the requested pin scope")


async def list_pins(adapter, chat_id, limit):
    from .adapter import native_message, response_id
    from pymax.api.response import require_payload_dict

    invoke, me, check = adapter._session()
    row = await adapter._one_chat(invoke, check, chat_id)
    _, chat = groups.chat_fields(row)
    scope = pin_chat(chat)

    async def observe():
        reply = await invoke(240, {"chatIds": [scope]})
        check()
        rows = require_payload_dict(reply).get("pinnedMessagesStates")
        if not isinstance(rows, list) or len(rows) != 1 or not isinstance(rows[0], dict) or not matches_pin_chat(rows[0].get("chatId"), scope):
            raise PluginError("MAX did not confirm pin state for the requested chat")
        mark, total = rows[0].get("lastPinnedUpdateTime"), rows[0].get("totalPinnedMessagesCount")
        return (mark, total) if type(mark) is int and mark >= 0 and type(total) is int and total >= 0 else None

    before = await observe()
    reply = await invoke(241, {"chatId": scope, "backward": limit})
    check()
    rows = require_payload_dict(reply).get("pinnedMessages")
    if not isinstance(rows, list) or len(rows) > limit:
        raise PluginError("MAX did not return a bounded pinned message page")
    seen = set()
    messages = []
    for raw in rows:
        item = native_message(raw, chat_id)
        mid = response_id(raw.get("id"))
        if mid in seen or item.status == "REMOVED":
            raise PluginError("MAX returned conflicting pinned messages")
        seen.add(mid)
        message = mapping.message(item, me, chat_id)
        message.is_pinned = True
        messages.append(message)
    complete = before is not None and before[1] == len(messages) and await observe() == before
    return messages, complete
