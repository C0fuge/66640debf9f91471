"""MAX folder order and exact read-merge-write for manual folder definitions."""
from __future__ import annotations

import re
import uuid

from contact_hub_sdk import InvalidParams, NotFound, NotSupported, PluginError, types as T

BUILTIN = {"all.chat.folder", "chat.channel.folder"}
MAX_FOLDERS = 128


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


def project(raw, position=None):
    include, favorite = ids(raw.get("include", [])), ids(raw.get("favorites", []))
    is_supported = supported(raw) and set(favorite).issubset(include)
    may_edit = is_supported and manual(raw)
    emoticon = raw.get("emoji")
    if emoticon is not None and (not isinstance(emoticon, str) or len(emoticon.encode()) > 256):
        raise PluginError("MAX returned an invalid folder emoji")
    rules = T.FolderRules(pinned_chat_ids=[str(value) for value in favorite]) if is_supported and favorite else None
    return T.Folder(id=raw["id"], title=raw["title"], kind="custom", matching="generic", position=position,
                    emoticon=emoticon, chat_ids=[str(value) for value in include] if is_supported else None,
                    is_shared=False if may_edit else None, rules=rules,
                    ext={"max": {"manual": may_edit, "membership_supported": is_supported}})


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
