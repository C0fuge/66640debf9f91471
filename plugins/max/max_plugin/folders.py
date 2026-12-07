"""MAX folder order, dynamic membership evidence and exact manual writes."""
from __future__ import annotations

import hashlib
import json
import re
import uuid

from contact_hub_sdk import InvalidParams, NotFound, NotSupported, PluginError, types as T

BUILTIN = {"all.chat.folder", "chat.channel.folder"}
MAX_FOLDERS = 128
RULE_CATEGORIES = {"contacts": 8, "non_contacts": 9, "groups": 3, "channels": 2, "bots": 10}
RULE_STATES = {"exclude_read": 0, "exclude_muted": 11}
EDITABLE_FILTERS = frozenset((*RULE_CATEGORIES.values(), *RULE_STATES.values()))
WRITABLE_FIELDS = {"id", "title", "include", "exclude", "favorites", "filters", "options", "emoji"}


def folder_id(value):
    return isinstance(value, str) and bool(re.fullmatch(r"[A-Za-z0-9._-]{1,128}", value))


def manual_id(value):
    if not isinstance(value, str) or len(value) != 36:
        return False
    try:
        parsed = uuid.UUID(value)
    except ValueError:
        return False
    return parsed.version == 4 and str(parsed) == value


def ids(raw):
    from .adapter import response_id

    if not isinstance(raw, list) or len(raw) > 4096:
        raise PluginError("MAX returned an invalid folder membership list")
    result = [response_id(value) for value in raw]
    if len(set(result)) != len(result):
        raise PluginError("MAX returned duplicate folder members")
    return result


def records(rows):
    if not isinstance(rows, list) or len(rows) > MAX_FOLDERS:
        raise PluginError("MAX returned an invalid folder list")
    result = {}
    for native in rows:
        if not isinstance(native, dict) or not folder_id(native.get("id")) or native["id"] in result:
            raise PluginError("MAX returned a conflicting folder identity")
        title = native.get("title")
        if not isinstance(title, str) or len(title.encode()) > 4096 or "\0" in title:
            raise PluginError("MAX returned an invalid folder title")
        result[native["id"]] = native
    return result


def supported(raw):
    return (raw["id"] not in BUILTIN and raw.get("filters", []) == [] and raw.get("exclude", []) == []
            and not raw.get("filterSubjects") and not raw.get("widgets"))


def manual(raw):
    return (supported(raw) and manual_id(raw["id"]) and raw.get("options", []) == []
            and not raw.get("elements") and raw.get("sourceId") in {None, 0})


def dynamic_filters(raw):
    # Native Web folder predicates use these filter IDs in separate category
    # and state masks. Organization subjects and widgets have their own models.
    filters = raw.get("filters")
    if (raw["id"] in BUILTIN or raw.get("exclude", []) != [] or raw.get("filterSubjects")
            or raw.get("widgets") or raw.get("options", []) != []
            or not isinstance(filters, list) or not 1 <= len(filters) <= 15
            or any(type(value) is not int or not 0 <= value <= 14 for value in filters)
            or len(set(filters)) != len(filters)):
        return None
    return sorted(filters)


def rules_definition(raw):
    filters = [] if raw.get("filters", []) == [] else dynamic_filters(raw)
    source = raw.get("sourceId")
    if (filters is None or any(value not in EDITABLE_FILTERS for value in filters)
            or not manual_id(raw["id"]) or source is not None and (type(source) is not int or source != 0)
            or any(raw.get(field) not in (None, []) for field in ("widgets", "elements"))
            or raw.get("filterSubjects") not in (None, {})
            or raw.get("options", []) != [] or raw.get("exclude", []) != []
            or raw.keys() - (WRITABLE_FIELDS | {"elements", "sourceId", "widgets", "filterSubjects", "updateTime"})):
        return None
    updated = raw.get("updateTime", 0)
    if type(updated) is not int or not 0 <= updated < 2**63:
        return None
    emoji = raw.get("emoji")
    if emoji is not None and (not isinstance(emoji, str) or len(emoji.encode()) > 256):
        return None
    return {"id": raw["id"], "title": raw["title"], "include": ids(raw.get("include", [])),
            "favorites": ids(raw.get("favorites", [])), "filters": filters, "options": [], "emoji": emoji}


def rules_proof(raw, definition):
    payload = json.dumps([raw.get("updateTime", 0), definition], sort_keys=True, separators=(",", ":"))
    return hashlib.sha256(payload.encode()).hexdigest()


def requested_filters(raw):
    if not isinstance(raw, dict) or raw.keys() != {"include_kinds", *RULE_STATES}:
        raise InvalidParams("Select the supported MAX folder rules", field="rules")
    kinds = raw["include_kinds"]
    if (not isinstance(kinds, list) or len(kinds) > len(RULE_CATEGORIES)
            or any(not isinstance(kind, str) or kind not in RULE_CATEGORIES for kind in kinds)
            or len(set(kinds)) != len(kinds) or any(type(raw[key]) is not bool for key in RULE_STATES)):
        raise InvalidParams("Select the supported MAX folder rules", field="rules")
    return sorted([RULE_CATEGORIES[kind] for kind in kinds] + [value for key, value in RULE_STATES.items() if raw[key]])


def project(raw, position=None):
    include, favorite = ids(raw.get("include", [])), ids(raw.get("favorites", []))
    filters = dynamic_filters(raw)
    explicit = supported(raw) and set(favorite).issubset(include)
    is_supported = explicit or filters is not None
    may_edit = explicit and manual(raw)
    emoticon = raw.get("emoji")
    if emoticon is not None and (not isinstance(emoticon, str) or len(emoticon.encode()) > 256):
        raise PluginError("MAX returned an invalid folder emoji")
    rules = T.FolderRules(pinned_chat_ids=[str(value) for value in favorite]) if is_supported and favorite else None
    evidence = {"manual": may_edit, "membership_supported": is_supported}
    if filters is not None:
        evidence["filters"] = filters
    editable = rules_definition(raw) if is_supported else None
    if editable is not None:
        evidence["rules_review"] = {"proof": rules_proof(raw, editable),
                                   "rules": {"includeKinds": [kind for kind, value in RULE_CATEGORIES.items()
                                                              if value in editable["filters"]],
                                             "excludeRead": RULE_STATES["exclude_read"] in editable["filters"],
                                             "excludeMuted": RULE_STATES["exclude_muted"] in editable["filters"]}}
    return T.Folder(id=raw["id"], title=raw["title"], kind="custom", matching="generic", position=position,
                    emoticon=emoticon, chat_ids=[str(value) for value in include] if is_supported else None,
                    is_shared=False if may_edit else None, rules=rules,
                    ext={"max": evidence})


async def order(invoke, check):
    from pymax.api.response import require_payload_dict
    from pymax.protocol import Opcode

    response = await invoke(Opcode.FOLDERS_GET, {"folderSync": 0})
    check()
    payload = require_payload_dict(response)
    return payload, ordered_ids(payload)


def ordered_ids(payload):
    marker, ordered = payload.get("folderSync"), payload.get("foldersOrder")
    if (type(marker) is not int or marker < 0 or not isinstance(ordered, list) or len(ordered) > MAX_FOLDERS
            or any(not folder_id(value) for value in ordered) or len(set(ordered)) != len(ordered)):
        raise PluginError("MAX did not confirm the requested folder order")
    return ordered


async def fetch(invoke, check, requested):
    from pymax.api.response import require_payload_dict
    from pymax.protocol import Opcode

    response = await invoke(Opcode.FOLDERS_GET_BY_ID, {"folderIds": requested})
    check()
    rows = records(require_payload_dict(response).get("folders"))
    if rows.keys() - set(requested):
        raise PluginError("MAX returned another folder")
    return rows


async def list_folders(adapter):
    invoke, _, check = adapter._session()
    payload, ordered = await order(invoke, check)
    chats = records(payload.get("folders", []))
    complete = [name for name in ordered if name not in BUILTIN]
    if chats.keys() - set(ordered):
        raise PluginError("MAX returned conflicting folder order and definitions")
    needed = [name for name in complete if name not in chats]
    if needed:
        chats.update(await fetch(invoke, check, needed))
    if any(name not in chats for name in complete):
        raise PluginError("MAX did not return every referenced folder")
    return [project(chats[name], position) for position, name in enumerate(complete)]


async def set_rules(adapter, ident, filters, proof, dispatch):
    from pymax.api.response import require_payload_dict
    from pymax.protocol import Opcode

    invoke, _, check = adapter._session()
    before = (await fetch(invoke, check, [ident])).get(ident)
    if before is None:
        raise NotFound(kind="folder")
    definition = rules_definition(before)
    if definition is None or rules_proof(before, definition) != proof or definition["filters"] == filters:
        raise InvalidParams("MAX folder definition changed; review its current rules", field="folder_id")
    request = {key: before[key] for key in WRITABLE_FIELDS if key in before and before[key] is not None}
    request["filters"] = filters
    dispatch()
    reply = await invoke(Opcode.FOLDERS_UPDATE, request)
    check()
    received = records([require_payload_dict(reply).get("folder")])
    actual = received.get(ident)
    if actual is None or rules_definition(actual) != dict(definition, filters=filters):
        raise PluginError("MAX did not confirm the requested folder rules")


def read_definition(raw):
    if not manual(raw):
        raise NotSupported("MAX supports changing manual folders with editable native settings")
    if not set(ids(raw.get("favorites", []))).issubset(ids(raw.get("include", []))):
        raise PluginError("MAX folder contains pins outside its editable roster")
    return {name: raw[name] for name in ("id", "title", "include", "exclude", "favorites", "filters", "options", "emoji")
            if name in raw}


def same_definition(data):
    row = read_definition(data)
    for name in ("include", "exclude", "favorites"):
        row[name] = ids(row.get(name, []))
    for name in ("filters", "options"):
        row.setdefault(name, [])
    return row


async def write(adapter, ident, dispatch, *, title=None, add=None, remove=None, delete=False):
    from pymax.api.response import require_payload_dict
    from pymax.protocol import Opcode

    invoke, _, check = adapter._session()
    if ident is None:
        ident = str(uuid.uuid4())
        request = {"id": ident, "title": title, "include": add, "filters": [], "options": []}
    else:
        rows = await fetch(invoke, check, [ident])
        before = rows.get(ident)
        if before is None:
            raise NotFound(kind="folder")
        request = read_definition(before)
        if title is not None:
            request["title"] = title
        if add is not None and remove is not None:
            current = ids(request.get("include", []))
            if any(value in current for value in add) or any(value not in current for value in remove):
                raise InvalidParams("MAX folder membership changed; read it again")
            request["include"] = [value for value in current if value not in remove] + add
            if "favorites" in request:
                request["favorites"] = [value for value in ids(request["favorites"]) if value not in remove]
            if not request["include"]:
                raise InvalidParams("A manual MAX folder must retain an explicit chat")
    if delete:
        # Observe that the target belongs to the original ordered account before
        # deleting. An empty successful receipt alone cannot confirm deletion.
        _, before = await order(invoke, check)
        if ident not in before:
            raise NotFound(kind="folder")
        dispatch()
        reply = await invoke(Opcode.FOLDERS_DELETE, {"folderIds": [ident]})
        check()
        after = ordered_ids(require_payload_dict(reply))
        if after != [name for name in before if name != ident]:
            raise PluginError("MAX did not confirm deletion of the requested folder")
        return None
    dispatch()
    reply = await invoke(Opcode.FOLDERS_UPDATE, request)
    check()
    row = require_payload_dict(reply).get("folder")
    if not isinstance(row, dict) or same_definition(row) != same_definition(request):
        raise PluginError("MAX did not confirm the requested folder definition")
    return project(row)
