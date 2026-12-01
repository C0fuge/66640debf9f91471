"""One original-view manual-folder upsert; no cache writes or server CAS."""
import copy
import math
from time import monotonic

from contact_hub_sdk import errors as rpc, types as dto
from telethon import functions, types as tl, utils

from .mapping import identifier
from .session import translated


def unknown(error=None):
    data = {"reason": "outcome_unknown", "outcome": "unknown", "retry_safe": False}
    message = "The folder action outcome is unknown. Refresh before a new action."
    if isinstance(error, rpc.FloodWait):
        return rpc.PluginError(message, code=error.code, seconds=error.seconds, **data)
    if isinstance(error, (rpc.RpcTimeout, TimeoutError)):
        return rpc.RpcTimeout(message, **data)
    return rpc.NetworkError(message, **data)


def input_text(value, field, limit):
    try:
        valid = (isinstance(value, str) and value.strip() and len(value.encode("utf-16-le")) // 2 <= limit
                 and len(value.encode()) <= limit * 4)
    except UnicodeError:
        valid = False
    if not valid:
        raise rpc.InvalidParams(field=field)


def ids(values, field):
    if not isinstance(values, list) or len(values) > 128:
        raise rpc.InvalidParams(field=field)
    for value in values:
        identifier(value, field, peer=True)
    if len(set(values)) != len(values):
        raise rpc.InvalidParams(field=field)


def validate(p, method):
    if method == "folders.create":
        input_text(p.title, "title", 12)
        ids(p.chat_ids, "chat_ids")
        if not p.chat_ids:
            raise rpc.InvalidParams("Select at least one chat.", field="chat_ids")
        rules = p.rules
        if rules is not None and (type(rules) is not dto.FolderRules or rules.include_kinds
                or rules.exclude_chat_ids or rules.pinned_chat_ids
                or any(getattr(rules, key) is not False for key in ("exclude_muted", "exclude_read", "exclude_archived"))):
            raise rpc.NotSupported("Only manual folders are supported.", capability="folders.manage")
    else:
        if identifier(p.folder_id, "folder_id") < 2:
            raise rpc.NotSupported("This folder is protected.", capability="folders.manage")
    if method == "folders.rename" and p.title is not None:
        input_text(p.title, "title", 12)
    if method in ("folders.create", "folders.rename") and p.emoticon is not None:
        input_text(p.emoticon, "emoticon", 64)  # At most256 UTF-8 bytes.
    if method == "folders.rename" and p.title is None and p.emoticon is None:
        raise rpc.InvalidParams("Change the folder title or icon.")
    if method == "folders.set_chats":
        ids(p.add, "add")
        ids(p.remove, "remove")
        if not p.add and not p.remove or set(p.add) & set(p.remove):
            raise rpc.InvalidParams("Choose disjoint added and removed chats.")


def manual(raw, me):
    from .folders import CATEGORIES, peer_id
    if type(raw) is not tl.DialogFilter or raw.id < 2 or any(getattr(raw, key) for key, _ in CATEGORIES):
        raise rpc.NotSupported("This folder cannot be managed as a manual folder.", capability="folders.manage")
    if any(getattr(raw, key) for key in ("exclude_muted", "exclude_read", "exclude_archived")):
        raise rpc.NotSupported("Dynamic folders are read-only here.", capability="folders.manage")
    included = {peer_id(peer, me) for peer in raw.include_peers}
    pinned = {peer_id(peer, me) for peer in raw.pinned_peers}
    excluded = {peer_id(peer, me) for peer in raw.exclude_peers}
    if included & pinned or (included | pinned) & excluded:
        raise rpc.NotSupported("Contradictory folder references cannot be edited.", capability="folders.manage")
    return included, pinned, excluded


async def resolve(guard, value):
    from .folders import peer_id
    if value == str(guard.me):
        return copy.deepcopy(guard.self_peer)
    marked = identifier(value, "chat_ids", peer=True)
    raw_id, cls = utils.resolve_id(marked)
    peer = await guard.input_peer(cls(raw_id))
    if type(peer) is tl.InputPeerSelf:
        await guard.self_identity()
        peer = copy.deepcopy(guard.self_peer)
    if peer_id(peer, guard.me) != value:
        raise rpc.NotFound(kind="chat")
    return peer


def config_values(value, required):
    # Validate a finite pinned JSON tree before serializing it. No arbitrary
    # recursive JSON conversion and no fallback quota pretending to be observed.
    if type(value) is not tl.help.AppConfig or type(value.config) is not tl.JsonObject:
        raise rpc.NotSupported("Current folder limits are unavailable.", capability="folders.manage")
    stack, nodes, size = [(value.config, 0)], 0, 0
    while stack:
        raw, depth = stack.pop()
        nodes += 1
        if depth > 8 or nodes > 4096:
            raise rpc.NotSupported("Folder configuration exceeds the local bound.", capability="folders.manage")
        if type(raw) is tl.JsonObject:
            if not isinstance(raw.value, list) or len(raw.value) > 4096:
                raise rpc.NotSupported(capability="folders.manage")
            for item in raw.value:
                if type(item) is not tl.JsonObjectValue or not isinstance(item.key, str):
                    raise rpc.NotSupported(capability="folders.manage")
                size += len(item.key.encode())
                stack.append((item.value, depth + 1))
        elif type(raw) is tl.JsonArray:
            if not isinstance(raw.value, list) or len(raw.value) > 4096:
                raise rpc.NotSupported(capability="folders.manage")
            stack.extend((item, depth + 1) for item in raw.value)
        elif type(raw) is tl.JsonString:
            if not isinstance(raw.value, str):
                raise rpc.NotSupported(capability="folders.manage")
            size += len(raw.value.encode())
        elif type(raw) is tl.JsonNumber:
            if type(raw.value) not in (int, float) or not math.isfinite(raw.value):
                raise rpc.NotSupported(capability="folders.manage")
        elif type(raw) is tl.JsonBool:
            if type(raw.value) is not bool:
                raise rpc.NotSupported(capability="folders.manage")
        elif type(raw) is not tl.JsonNull:
            raise rpc.NotSupported(capability="folders.manage")
        if size > 1024 * 1024:
            raise rpc.NotSupported(capability="folders.manage")
    if len(bytes(value)) > 1024 * 1024:
        raise rpc.NotSupported(capability="folders.manage")
    found = {}
    for item in value.config.value:
        if item.key in required:
            if item.key in found or type(item.value) is not tl.JsonNumber:
                raise rpc.NotSupported("Current folder limits are invalid.", capability="folders.manage")
            number = item.value.value
            if number <= 0 or number >= 2**31 or number != int(number):
                raise rpc.NotSupported("Current folder limits are invalid.", capability="folders.manage")
            found[item.key] = int(number)
    if set(found) != set(required):
        raise rpc.NotSupported("Current folder limits were not observed.", capability="folders.manage")
    return found


async def growth(guard, original, count, creating):
    suffix = "premium" if guard.premium else "default"
    members = "dialog_filters_chats_limit_" + suffix
    filters = "dialog_filters_limit_" + suffix
    keys = [members, filters] if creating else [members]
    config = await guard.call(functions.help.GetAppConfigRequest(hash=0))
    limits = config_values(config, keys)
    if count > limits[members] or creating and sum(type(row) is not tl.DialogFilterDefault for row in original.filters) >= limits[filters]:
        raise rpc.InvalidParams("The current folder limit would be exceeded.", field="chat_ids")


async def execute(guard, p):
    from .folders import MAX_FOLDERS, peer_id, project
    view = guard.state["view"]
    if view is None or view["expires"] <= monotonic() or view["me"] != guard.me:
        raise rpc.Unavailable("Read fresh folder definitions before another action.")
    original = view["raw"]
    creating = guard.method == "folders.create"
    if creating:
        if len(original.filters) >= MAX_FOLDERS:
            raise rpc.NotSupported("Too many folder definitions.", capability="folders.manage")
        occupied = {row.id for row in original.filters if type(row) is not tl.DialogFilterDefault}
        mid = 2
        while mid in occupied:
            mid += 1
        if mid >= 2**31:
            raise rpc.NotSupported(capability="folders.manage")
        resolved = [await resolve(guard, value) for value in p.chat_ids]
        target = tl.DialogFilter(mid, tl.TextWithEntities(p.title, []), [], resolved, [], emoticon=p.emoticon)
        await growth(guard, original, len(resolved), True)
    else:
        mid = int(p.folder_id)
        observed = next((row for row in original.filters if type(row) is not tl.DialogFilterDefault and row.id == mid), None)
        if observed is None:
            raise rpc.NotFound(kind="folder")
        included, pinned, excluded = manual(observed, guard.me)
        target = copy.deepcopy(observed)
        if guard.method == "folders.delete":
            target = None
        elif guard.method == "folders.rename":
            if p.title is not None:
                target.title = tl.TextWithEntities(p.title, [])
            if p.emoticon is not None:
                target.emoticon = p.emoticon
            if bytes(target) == bytes(observed):
                raise rpc.InvalidParams("Change the folder title or icon.")
        else:
            explicit = included | pinned
            if any(value not in explicit for value in p.remove) or any(value in explicit or value in excluded for value in p.add):
                raise rpc.InvalidParams("Choose original explicit references and new nonexcluded chats.")
            removed = set(p.remove)
            target.include_peers = [peer for peer in target.include_peers if peer_id(peer, guard.me) not in removed]
            target.pinned_peers = [peer for peer in target.pinned_peers if peer_id(peer, guard.me) not in removed]
            target.include_peers.extend([await resolve(guard, value) for value in p.add])
            count = len(explicit - removed) + len(p.add)
            if not count:
                raise rpc.InvalidParams("Delete the folder explicitly to remove its last chat.", field="remove")
            if p.add:
                await growth(guard, original, count, False)
    # All resolution/config awaits precede the final full-original comparison.
    await guard.self_identity()
    before, _, fingerprint = await guard.read()
    if view["expires"] <= monotonic() or fingerprint != view["fingerprint"]:
        raise rpc.Unavailable("The original folder definitions changed. Read them again.")
    candidate = copy.deepcopy(before)
    candidate.filters = [row for row in candidate.filters if type(row) is tl.DialogFilterDefault or row.id != mid]
    if target is not None:
        candidate.filters.append(target)
    project(candidate, guard.me)  # Whole result bounds before the only write.
    guard.check()
    guard.state["dispatched"] = True
    try:
        reply = await guard.call(functions.messages.UpdateDialogFilterRequest(id=mid, filter=target))
    except Exception as error:
        failure = translated(error)
        if isinstance(failure, (rpc.Forbidden, rpc.InvalidParams, rpc.NotFound, rpc.FloodWait, rpc.AuthRequired)):
            guard.state["rejected"] = True
        raise failure from None
    if reply is not True:
        raise unknown()
    guard.state["acknowledged"] = True
    await guard.self_identity()
    after, result, _ = await guard.read()
    untouched = lambda raw: [bytes(row) for row in raw.filters if type(row) is tl.DialogFilterDefault or row.id != mid]
    matches = [row for row in after.filters if type(row) is not tl.DialogFilterDefault and row.id == mid]
    if (untouched(after) != untouched(before) or bool(after.tags_enabled) != bool(before.tags_enabled)
            or (target is None and matches) or (target is not None and (len(matches) != 1 or bytes(matches[0]) != bytes(target)))):
        raise unknown()
    # Existing updates must retain target position too; creation has no promised
    # insertion position. There is deliberately no UpdateDialogFiltersOrder.
    if not creating and target is not None and [getattr(row, "id", 0) for row in before.filters] != [getattr(row, "id", 0) for row in after.filters]:
        raise unknown()
    guard.check()
    if creating:
        return dto.FoldersCreateResult(folder=next(row for row in result.folders if row.id == str(mid)))
    return dto.Empty()
