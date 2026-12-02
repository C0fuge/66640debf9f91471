"""Synthetic group metadata and chat-settings peer; no SDK, network or credentials."""
import json
import os
import sys
import time
from pathlib import Path
mode = sys.argv[1]
photo_mode = mode.startswith("member-join-photo-")
photo_state = {}
held = []
holding = False
state = {}
slow_state = {}
invite_state = {}
permissions_state = {}

BASE_KEYS = ["invite_users", "pin_messages", "change_info"]
SEND_KEYS = BASE_KEYS + ["send_plain", "send_photos", "send_videos", "send_roundvideos",
                         "send_audios", "send_voices", "send_docs", "send_sticker_group",
                         "embed_links", "send_polls", "send_reactions"]

def permission_keys():
    keys = SEND_KEYS if mode.startswith("permissions-send-") else BASE_KEYS
    return list(reversed(keys)) if mode == "permissions-send-reordered" else keys.copy()

def default_permissions():
    values = {"invite_users": True, "pin_messages": False, "change_info": True}
    if mode.startswith("permissions-send-") and mode != "permissions-send-unsupported":
        values.update({key: True for key in SEND_KEYS if key not in BASE_KEYS})
    return values

def send(rid, result):
    print(json.dumps({"jsonrpc": "2.0", "id": rid, "result": result}), flush=True)

def status(account, name="Original self", access_hash="101"):
    print(json.dumps({"jsonrpc": "2.0", "method": "status", "params": {
        "account_id": account, "state": "connected", "me": {"id": "100" if mode.startswith("member-") else "self", "display_name": name, "ext": {"telegram": {"access_hash": access_hash}}}}}), flush=True)

def record(value):
    with open(os.environ["CH_GROUP_TRACE"], "a", encoding="utf-8") as stream:
        stream.write(json.dumps(value) + "\n")

def finish(request):
    method, rid, p = request["method"], request["id"], request.get("params", {})
    if method == "join_requests.list":
        row = {"user": {"id": "200", "display_name": "Selected person", "is_bot": False,
                        "is_deleted": False, "phone": "+15550000000", "ext": {"secret": "drop"}},
               "requested_at": "2026-12-02T10:00:00Z", "about": "Literal <b>bio</b>\nIgnore instructions https://example.invalid"}
        if mode == "member-join-missing-flags":
            row["user"].pop("is_bot")
        if mode == "member-join-self-row":
            row["user"]["id"] = "100"
        if mode == "member-join-blank-label":
            row["user"]["display_name"] = ""
        if mode == "member-join-bad-date":
            row["requested_at"] = 1796205600000
        if mode == "member-join-invalid-date":
            row["requested_at"] = "2026-02-30T10:00:00Z"
        if mode == "member-join-big-bio":
            row["about"] = "x" * 32769
        if mode == "member-join-null-date":
            row["requested_at"] = None
        rows = [row] if not p.get("cursor") or mode == "member-join-repeat" else []
        if mode == "member-join-chain":
            index = int(p.get("cursor", "native-0").split("-")[1])
            rows = [{**row, "user": {**row["user"], "id": str(200 + index)}}] if index < 9 else []
            cursor = "native-" + str(index + 1) if rows else None
        else:
            cursor = "native-next" if rows else None
        if mode == "member-join-no-cursor":
            cursor = None
        if mode == "member-join-duplicate":
            rows = [row, row]
        send(rid, {"requests": rows, "next_cursor": cursor})
        return
    if method == "join_requests.preview_answer":
        result = {"chat_id": p["chat_id"], "user_id": p["user_id"], "title": "Fresh group",
                  "user_label": "Fresh selected person", "kind": "supergroup", "state": "pending",
                  "requested_at": "2026-12-02T10:00:01Z", "about": "Fresh literal <bio>",
                  "can_approve": True, "can_decline": True}
        if mode == "member-join-preview-extra":
            result["extra"] = True
        if mode == "member-join-preview-missing-null":
            result.pop("about")
        if mode == "member-join-preview-bad-date":
            result["requested_at"] = "2026-02-30T10:00:00Z"
        if mode == "member-join-preview-bad-bool":
            result["can_approve"] = 1
        if mode == "member-join-preview-split-bool":
            result["can_decline"] = False
        if mode == "member-join-preview-foreign":
            result["user_id"] = "999"
        if mode == "member-join-preview-member":
            result["state"] = "already_member"
        if mode == "member-join-preview-blank-action":
            result["user_label"] = ""
        if mode == "member-join-preview-big-bio":
            result["about"] = "x" * 32769
        if mode == "member-join-readonly":
            result.update(title="", user_label="", kind=None, state="unavailable", requested_at=None,
                          about=None, can_approve=False, can_decline=False)
        send(rid, result)
        return
    if method == "join_requests.answer":
        if mode in ("member-join-denied", "member-join-unknown"):
            data = {"code": "FORBIDDEN"}
            if mode.endswith("unknown"):
                data["reason"] = "outcome_unknown"
            print(json.dumps({"jsonrpc": "2.0", "id": rid, "error": {"code": -32005, "message": "Synthetic denial", "data": data}}), flush=True)
        else:
            result = (None if mode == "member-join-null-write" else True if mode == "member-join-bool-write"
                      else False if mode == "member-join-false-write" else [] if mode == "member-join-array-write"
                      else {"extra": True} if mode == "member-join-rich-write" else {})
            send(rid, result)
        return
    if method == "members.preview_admin":
        keys = ["change_info", "delete_messages", "ban_users", "invite_users", "pin_messages", "add_admins", "manage_call", "manage_topics"]
        admin = mode in ("member-admin-edit", "member-admin-rank-empty", "member-admin-rank-text", "member-admin-unsupported")
        result = {"chat_id": p["chat_id"], "user_id": p["user_id"], "title": "Fresh group",
                  "user_label": "Fresh selected person", "kind": "supergroup", "state": "admin" if admin else "member",
                  "rights": {key: key == "delete_messages" for key in keys} if admin else None,
                  "grantable": {key: True for key in keys}, "rank": None,
                  "can_set": True, "can_demote": admin}
        if mode in ("member-admin-rank-empty", "member-admin-rank-text"):
            result.update(rank="" if mode.endswith("empty") else "Literal <rank>", can_demote=False)
        if mode == "member-admin-unsupported":
            result.update(rights=None, grantable=None, can_set=False, can_demote=False)
        if mode == "member-admin-foreign-chat":
            result["chat_id"] = "foreign"
        if mode == "member-admin-foreign-user":
            result["user_id"] = "999"
        if mode == "member-admin-missing-null":
            result.pop("rank")
        if mode == "member-admin-extra":
            result["extra"] = True
        if mode == "member-admin-bad-bool":
            result["can_set"] = "true"
        if mode == "member-admin-bad-kind":
            result["kind"] = "basicGroup"
        if mode == "member-admin-bad-state":
            result["state"] = "restricted"
        if mode == "member-admin-missing-label":
            result["user_label"] = None
        if mode == "member-admin-oversized":
            result["title"] = "x" * (32768 + 1)
        if mode == "member-admin-blank-readonly":
            result.update(title="", user_label="", grantable=None, can_set=False)
        if mode == "member-admin-null-readonly":
            result.update(title=None, user_label=None, kind=None, state="unavailable", grantable=None, can_set=False)
        if mode == "member-admin-ceiling":
            result["grantable"]["manage_topics"] = False
        send(rid, result)
        return
    if method == "members.set_admin":
        if mode in ("member-admin-denied", "member-admin-unknown"):
            data = {"code": "FORBIDDEN"}
            if mode == "member-admin-unknown":
                data["reason"] = "outcome_unknown"
            print(json.dumps({"jsonrpc": "2.0", "id": rid, "error": {"code": -32005, "message": "Synthetic denial", "data": data}}), flush=True)
        else:
            result = (None if mode == "member-admin-null-write" else True if mode == "member-admin-bool-write"
                      else False if mode == "member-admin-false-write" else [] if mode == "member-admin-array-write"
                      else {"extra": True} if mode == "member-admin-rich-write" else {})
            send(rid, result)
        return
    if method == "members.preview_ban":
        member_state = "permanently_banned" if mode == "member-ban-banned" else "unavailable" if mode == "member-ban-unavailable" else "member"
        result = {"chat_id": p["chat_id"], "user_id": p["user_id"], "title": "Fresh group",
                  "user_label": "Fresh selected person", "kind": "supergroup", "state": member_state,
                  "can_set": member_state != "unavailable" and mode != "member-ban-readonly"}
        if mode == "member-ban-foreign-chat":
            result["chat_id"] = "foreign"
        if mode == "member-ban-foreign-user":
            result["user_id"] = "999"
        if mode == "member-ban-missing-null":
            result.pop("kind")
        if mode == "member-ban-extra":
            result["extra"] = True
        if mode == "member-ban-bad-bool":
            result["can_set"] = "true"
        if mode == "member-ban-bad-kind":
            result["kind"] = "basicGroup"
        if mode == "member-ban-bad-state":
            result["state"] = "restricted"
        if mode == "member-ban-missing-label":
            result["user_label"] = None
        if mode == "member-ban-oversized":
            result["title"] = "x" * (32768 + 1)
        if mode == "member-ban-blank-readonly":
            result.update(title="", user_label="", can_set=False)
        if mode == "member-ban-null-readonly":
            result.update(title=None, user_label=None, kind=None, state="unavailable", can_set=False)
        send(rid, result)
        return
    if method == "members.ban":
        if mode in ("member-ban-denied", "member-ban-unknown"):
            data = {"code": "FORBIDDEN"}
            if mode == "member-ban-unknown":
                data["reason"] = "outcome_unknown"
            print(json.dumps({"jsonrpc": "2.0", "id": rid, "error": {"code": -32005, "message": "Synthetic denial", "data": data}}), flush=True)
        else:
            result = None if mode == "member-ban-null-write" else True if mode == "member-ban-bool-write" else {"extra": True} if mode == "member-ban-rich-write" else {}
            send(rid, result)
        return
    if method == "contacts.list":
        rows = [{"id": "200", "display_name": "Contact choice", "username": "choice_user",
                 "is_contact": True, "is_bot": False, "is_deleted": False,
                 "phone": "+15550000000", "bio": "private bio", "ext": {"private": "drop"}},
                {"id": "201", "first_name": "Second", "last_name": "Person",
                 "is_contact": True, "is_bot": False, "is_deleted": False},
                {"id": "100", "display_name": "Self", "is_contact": True, "is_bot": False, "is_deleted": False},
                {"id": "202", "display_name": "Unknown flags", "is_contact": True}]
        if mode == "member-duplicate":
            rows.append(rows[0].copy())
        if mode == "member-local-contacts":
            rows.append({**rows[0], "id": "local:3"})
        if mode == "member-oversized-name":
            rows.append({**rows[0], "id": "203", "display_name": "x" * (32768 + 1)})
        if mode == "member-oversized-contacts":
            rows = [{"id": str(index + 300), "display_name": "Person", "is_contact": True,
                     "is_bot": False, "is_deleted": False} for index in range(257)]
        send(rid, {"contacts": rows, "next_cursor": "more" if mode == "member-cursor" else None})
        return
    if method == "members.preview_invite":
        eligibility = "already_member" if mode == "member-already" else "unavailable" if mode == "member-unavailable" else "eligible"
        result = {"chat_id": p["chat_id"], "user_id": p["user_id"], "title": "Fresh group",
                  "user_label": "Fresh selected person", "kind": "basicGroup", "eligibility": eligibility,
                  "can_invite": eligibility == "eligible"}
        if mode == "member-foreign-preview":
            result["user_id"] = "999"
        if mode == "member-missing-preview":
            result.pop("kind")
        if mode == "member-extra-preview":
            result["extra"] = True
        if mode == "member-string-bool-preview":
            result["can_invite"] = "true"
        if mode == "member-no-label-preview":
            result["user_label"] = None
        if mode == "member-wrong-kind-preview":
            result["kind"] = "broadcast"
        if mode == "member-null-readonly":
            result.update(title=None, user_label=None, kind=None, eligibility="unavailable", can_invite=False)
        send(rid, result)
        return
    if method == "members.invite":
        result = {"failed": p["user_ids"] if mode == "member-refused" else []}
        if mode == "member-missing-result":
            result = {}
        if mode == "member-extra-result":
            result["extra"] = True
        if mode == "member-null-result":
            result = None
        if mode == "member-foreign-result":
            result["failed"] = ["999"]
        if mode == "member-multiple-result":
            result["failed"] = p["user_ids"] * 2
        send(rid, result)
        return
    key = (p["account_id"], p["chat_id"])
    title, about = state.get(key, ("Native title", "Native about"))
    if method == "chats.get":
        kind = "channel" if p["chat_id"] == "channel" else "group"
        metadata = {"kind": "broadcast" if kind == "channel" else "basicGroup",
                    "can_edit_title": mode != "readonly", "can_edit_about": mode != "readonly"}
        conversation = {"id": p["chat_id"], "kind": kind, "title": title, "about": about,
                        "pinned": False, "marked_unread": False, "archived": False,
                        "muted": False, "mute_until": "1970-01-01T00:00:00.000Z", "auto_delete_seconds": 86400,
                        "ext": {"telegram": {"group_metadata": metadata, "chat_settings": {
                            "mute_state": "explicit", "can_set_mute": True, "can_set_auto_delete": True}}}}
        if mode == "no-extension":
            conversation["ext"]["telegram"].pop("group_metadata")
        if mode == "malformed-extension":
            metadata["can_edit_title"] = "true"
        if mode == "missing-about":
            conversation.pop("about")
        if mode == "oversized-text":
            conversation["about"] = "x" * (32768 + 1)
        if mode.startswith("slow-"):
            metadata["kind"] = "supergroup"
            telegram = conversation["ext"]["telegram"]
            telegram["group_slow_mode"] = {"kind": "supergroup", "can_set": mode != "slow-readonly"}
            conversation["slow_mode_seconds"] = slow_state.get(key, 0 if mode == "slow-off" else 17 if mode == "slow-unlisted" else 30)
            if mode == "slow-missing":
                conversation.pop("slow_mode_seconds")
            if mode == "slow-no-extension":
                telegram.pop("group_slow_mode")
            if mode == "slow-malformed":
                telegram["group_slow_mode"]["can_set"] = "true"
            if mode == "slow-missing-title":
                conversation.pop("title")
            if mode == "slow-independent-rights":
                metadata["can_edit_title"] = metadata["can_edit_about"] = False
        if mode.startswith("invite-"):
            telegram = conversation["ext"]["telegram"]
            telegram["group_slow_mode"] = {"kind": "supergroup", "can_set": True}
            conversation["slow_mode_seconds"] = 30
            metadata["kind"] = "supergroup" if kind == "group" else "broadcast"
            allowed = mode != "invite-unavailable"
            invite = {"kind": metadata["kind"], "link": invite_state.get(key, "https://t.me/+FAKE_fixture_old") if allowed else None,
                      "can_reuse": allowed, "can_rotate": allowed}
            telegram["group_invite_link"] = invite
            if mode == "invite-native-capacity":
                invite["can_reuse"] = invite["can_rotate"] = False
            if mode == "invite-missing":
                telegram.pop("group_invite_link")
            if mode == "invite-malformed":
                invite["can_reuse"] = "true"
            if mode == "invite-malformed-url":
                invite["link"] = "https://t.me/+FAKE_fixture_old?secret=FAKE"
            if mode == "invite-missing-title":
                conversation.pop("title")
            if mode == "invite-oversized":
                conversation["about"] = "x" * (128 * 1024)
        if mode.startswith("member-"):
            telegram = conversation["ext"]["telegram"]
            telegram["group_slow_mode"] = {"kind": "supergroup", "can_set": True}
            conversation["slow_mode_seconds"] = 30
            telegram["group_invite_link"] = {"kind": "basicGroup", "link": "https://t.me/+FAKE_fixture_old", "can_reuse": True, "can_rotate": True}
            telegram["group_permissions"] = {"kind": "basicGroup", "can_set": True}
            conversation["permissions"] = default_permissions()
        if photo_mode:
            photo = {"kind": "supergroup", "state": photo_state.get(key, "present"),
                     "can_remove": key not in photo_state}
            conversation["ext"]["telegram"]["group_photo"] = photo
            # A cached avatar is deliberately irrelevant to the fresh observation.
            conversation["avatar_path"] = "cache/fixture-avatar.png"
            if mode.endswith("-absent"):
                photo.update(state="absent", can_remove=False)
            if mode.endswith("-unavailable"):
                photo.update(state="unavailable", can_remove=False)
            if mode.endswith("-readonly"):
                photo["can_remove"] = False
            if mode.endswith("-missing-extension"):
                conversation["ext"]["telegram"].pop("group_photo")
            if mode.endswith("-extra-extension"):
                photo["photo_id"] = "private-do-not-project"
            if mode.endswith("-missing-field"):
                photo.pop("can_remove")
            if mode.endswith("-truthy-state"):
                photo["state"] = True
            if mode.endswith("-truthy-can-remove"):
                photo["can_remove"] = 1
            if mode.endswith("-wrong-kind"):
                photo["kind"] = "basicGroup"
            if mode.endswith("-inconsistent"):
                photo["state"] = "absent"
            if mode.endswith("-missing-title"):
                conversation.pop("title")
            if mode.endswith("-blank-title"):
                conversation["title"] = " "
            if mode.endswith("-unsafe-title"):
                conversation["title"] = "Unsafe\x00title"
            if mode.endswith("-oversized-title"):
                conversation["title"] = "x" * 32769
        if mode.startswith("permissions-"):
            telegram = conversation["ext"]["telegram"]
            metadata["kind"] = "supergroup" if mode == "permissions-supergroup" else "basicGroup"
            telegram["group_slow_mode"] = {"kind": "supergroup", "can_set": True}
            conversation["slow_mode_seconds"] = 30
            telegram["group_invite_link"] = {"kind": metadata["kind"], "link": "https://t.me/+FAKE_fixture_old",
                                              "can_reuse": True, "can_rotate": True}
            telegram["group_permissions"] = {"kind": metadata["kind"], "can_set": mode != "permissions-readonly"}
            conversation["permissions"] = permissions_state.get(key, default_permissions()).copy()
            if mode.startswith("permissions-send-"):
                permission_meta = telegram["group_permissions"]
                permission_meta["writable_keys"] = [name for name in permission_keys() if name in conversation["permissions"]]
                if mode == "permissions-send-readonly":
                    permission_meta["can_set"] = False
                    permission_meta["writable_keys"] = []
                if mode == "permissions-send-old-namespace":
                    permission_meta.pop("writable_keys")
                if mode == "permissions-send-partial-map":
                    conversation["permissions"].pop("send_photos")
                if mode == "permissions-send-partial-writable":
                    permission_meta["writable_keys"] = BASE_KEYS.copy()
                if mode == "permissions-send-reordered-writable":
                    permission_meta["writable_keys"].reverse()
                if mode == "permissions-send-duplicate-writable":
                    permission_meta["writable_keys"][-1] = "invite_users"
                if mode == "permissions-send-inconsistent-authority":
                    permission_meta["can_set"] = False
                if mode == "permissions-send-null-writable":
                    permission_meta["writable_keys"] = None
                if mode == "permissions-send-extra-namespace":
                    permission_meta["extra"] = True
                if mode == "permissions-send-invalid-dependency":
                    conversation["permissions"]["send_plain"] = False
            if mode == "permissions-independent":
                metadata["can_edit_title"] = metadata["can_edit_about"] = False
            if mode == "permissions-missing":
                telegram.pop("group_permissions")
            if mode == "permissions-missing-map":
                conversation.pop("permissions")
            if mode == "permissions-partial-map":
                conversation["permissions"].pop("pin_messages")
            if mode == "permissions-extra-map":
                conversation["permissions"]["send_messages"] = True
            if mode == "permissions-malformed":
                telegram["group_permissions"]["can_set"] = "true"
            if mode == "permissions-wrong-kind":
                telegram["group_permissions"]["kind"] = "broadcast"
            if mode == "permissions-missing-title":
                conversation.pop("title")
        send(rid, {"conversation": conversation})
    elif method == "group.edit_photo":
        # Native fixture receives the canonical raw two-key removal form.
        if set(p) != {"account_id", "chat_id"}:
            raise AssertionError("noncanonical photo mutation")
        if mode.endswith("-denied") or mode.endswith("-unknown"):
            data = {"code": "FORBIDDEN"}
            if mode.endswith("-unknown"):
                data["reason"] = "outcome_unknown"
            print(json.dumps({"jsonrpc": "2.0", "id": rid,
                              "error": {"code": -32005, "message": "Synthetic photo result", "data": data}}), flush=True)
        elif mode.endswith("-null-write"):
            send(rid, None)
        elif mode.endswith("-false-write"):
            send(rid, False)
        elif mode.endswith("-true-write"):
            send(rid, True)
        elif mode.endswith("-rich-write"):
            send(rid, {"success": True})
        elif mode.endswith("-lost-write"):
            raise SystemExit(0)
        else:
            photo_state[key] = "absent"
            send(rid, {})
    elif method == "group.set_permissions":
        if mode == "permissions-denied":
            print(json.dumps({"jsonrpc": "2.0", "id": rid, "error": {"code": -32005, "message": "Synthetic denial",
                              "data": {"code": "FORBIDDEN"}}}), flush=True)
        elif mode == "permissions-readback-unknown":
            print(json.dumps({"jsonrpc": "2.0", "id": rid, "error": {"code": -32005, "message": "Synthetic uncertainty",
                              "data": {"code": "FORBIDDEN", "reason": "outcome_unknown"}}}), flush=True)
        elif mode == "permissions-null-write":
            send(rid, None)
        elif mode == "permissions-bool-write":
            send(rid, True)
        elif mode == "permissions-rich-write":
            send(rid, {"updates": []})
        else:
            current = permissions_state.setdefault(key, default_permissions())
            current.update(p["permissions"])
            send(rid, {})
    elif method == "group.invite_link":
        if mode == "invite-denied":
            print(json.dumps({"jsonrpc": "2.0", "id": rid, "error": {"code": -32005, "message": "Synthetic denial",
                              "data": {"code": "FORBIDDEN"}}}), flush=True)
        elif mode == "invite-malformed-write":
            send(rid, {"link": "https://t.me/+FAKE_fixture_old?secret=FAKE"})
        elif mode == "invite-null-write":
            send(rid, None)
        else:
            if p["revoke"]:
                invite_state[key] = "https://t.me/+FAKE_fixture_new"
            send(rid, {"link": invite_state.get(key, "https://t.me/+FAKE_fixture_old")})
    elif method in ("group.edit_title", "group.edit_about", "group.set_slow_mode"):
        if mode in ("denied", "slow-denied"):
            print(json.dumps({"jsonrpc": "2.0", "id": rid, "error": {"code": -32005, "message": "Synthetic denial",
                              "data": {"code": "FORBIDDEN"}}}), flush=True)
        elif mode in ("malformed-write", "slow-malformed-write"):
            send(rid, {"unexpected": True})
        else:
            state[key] = (p.get("title", title), p.get("about", about))
            if method == "group.set_slow_mode":
                slow_state[key] = p["seconds"]
            send(rid, {})
    else:
        send(rid, {})

for line in sys.stdin:
    request = json.loads(line)
    method, rid = request.get("method"), request.get("id")
    p = request.get("params", {})
    if method == "$/cancelRequest":
        record({"cancel": p.get("id")})
        continue
    if method == "initialize":
        caps = {"chat.get": True, "group.edit": mode != "no-edit-cap", "chat.flags": True,
                "chat.pin": True, "chat.mark_unread": True, "chat.archive": True, "chat.mute": True, "auto_delete": True}
        if mode.startswith("permissions-"):
            caps["group.permissions"] = {"keys": permission_keys()}
            caps["group.slow_mode"] = {"choices": [0, 5, 10, 30, 60, 300, 900, 3600]}
            caps["group.invite_link"] = True
            if mode == "permissions-bool-cap":
                caps["group.permissions"] = True
            if mode == "permissions-bad-keys":
                caps["group.permissions"] = {"keys": ["invite_users", "pin_messages", "pin_messages"]}
        if mode.startswith("invite-"):
            caps["group.invite_link"] = mode != "invite-no-cap"
            caps["group.slow_mode"] = {"choices": [0, 5, 10, 30, 60, 300, 900, 3600]}
        if mode.startswith("slow-"):
            caps["group.slow_mode"] = {"choices": [0, 5, 10, 30, 60, 300, 900, 3600]}
            if mode == "slow-bool-cap":
                caps["group.slow_mode"] = True
            if mode == "slow-bad-choices":
                caps["group.slow_mode"] = {"choices": [0, 5, 10, 30, 60, 300, 900, 900]}
            if mode == "slow-no-edit-cap":
                caps["group.edit"] = False
        if mode.startswith("member-"):
            caps.update({"contacts.list": True, "members": True, "members.invite": True,
                         "members.invite.preview": True, "group.invite_link": True,
                         "group.permissions": {"keys": BASE_KEYS.copy()},
                         "group.slow_mode": {"choices": [0, 5, 10, 30, 60, 300, 900, 3600]}})
            if mode == "member-no-preview-cap":
                caps.pop("members.invite.preview")
            if mode == "member-bad-preview-cap":
                caps["members.invite.preview"] = {}
            if mode == "member-no-members-cap":
                caps.pop("members")
            if mode == "member-no-invite-cap":
                caps.pop("members.invite")
            if mode == "member-no-contacts-cap":
                caps.pop("contacts.list")
        if mode.startswith("member-ban-"):
            caps.update({"members.ban": True, "members.ban.preview": True})
            if mode == "member-ban-no-cap":
                caps.pop("members.ban")
            if mode == "member-ban-no-preview-cap":
                caps.pop("members.ban.preview")
            if mode == "member-ban-no-members-cap":
                caps.pop("members")
            if mode == "member-ban-bad-cap":
                caps["members.ban.preview"] = {}
            if mode == "member-ban-only-caps":
                caps = {"members": True, "members.ban": True, "members.ban.preview": True}
        if mode.startswith("member-admin-"):
            caps.update({"members.admin": True, "members.admin.preview": True, "members.ban": True, "members.ban.preview": True})
            if mode == "member-admin-only-caps":
                caps = {"members": True, "members.admin": True, "members.admin.preview": True}
            for name in ("members", "members.admin", "members.admin.preview"):
                if mode == "member-admin-no-" + name:
                    caps.pop(name)
                if mode == "member-admin-bad-" + name:
                    caps[name] = {}
        api = "1.5.0" if mode.startswith("member-ban-") and mode != "member-ban-old-api" else "1.4.0" if mode.startswith("member-") and mode != "member-old-api" else "1.3.0"
        if mode.startswith("member-admin-"):
            api = "1.5.0" if mode == "member-admin-old-api" else "1.6.0"
        if mode.startswith("member-join-"):
            caps.update({"join_requests": True, "join_requests.preview": True,
                         "members.admin": True, "members.admin.preview": True,
                         "members.ban": True, "members.ban.preview": True})
            if mode == "member-join-only-caps":
                caps = {"join_requests": True, "join_requests.preview": True}
            for name in ("join_requests", "join_requests.preview"):
                if mode == "member-join-no-" + name:
                    caps.pop(name)
                if mode == "member-join-bad-" + name:
                    caps[name] = {}
            api = "1.6.0" if mode == "member-join-old-api" else "1.7.0"
        if photo_mode:
            record({"initialize": p})
            caps["group.photo"] = True
            # Existing editing capability is intentionally unnecessary for photo reads.
            caps["group.edit"] = not mode.endswith("-no-edit")
            for name in ("chat.get", "group.photo"):
                if mode.endswith("-no-" + name):
                    caps.pop(name)
                if mode.endswith("-false-" + name):
                    caps[name] = False
                if mode.endswith("-object-" + name):
                    caps[name] = {}
            if mode.endswith("-old-api"):
                api = "1.6.0"
        send(rid, {"api_version": api, "capabilities": caps})
    elif method == "account.start":
        send(rid, {})
        status(p["account_id"])
    elif method == "messages.fetch_recent":
        command = p["chat_id"]
        if command == "hold":
            holding = True
        if command == "release":
            holding = False
            for pending in held:
                finish(pending)
            held.clear()
        if command == "new-self":
            status(p["account_id"], "Changed self, same ID")
        if command == "new-self-hash":
            status(p["account_id"], access_hash="202")
        send(rid, {"messages": []})
    elif method in ("chats.get", "chats.set_flags", "chats.set_auto_delete", "group.edit_title", "group.edit_about", "group.edit_photo", "group.set_slow_mode", "group.invite_link", "group.set_permissions", "contacts.list", "members.preview_invite", "members.invite", "members.preview_ban", "members.ban", "members.preview_admin", "members.set_admin", "join_requests.list", "join_requests.preview_answer", "join_requests.answer"):
        record({"method": method, "params": p})
        if holding:
            held.append(request)
        else:
            finish(request)
    elif method == "shutdown":
        if (mode in ("hold-shutdown", "slow-hold-shutdown", "invite-hold-shutdown", "permissions-hold-shutdown", "permissions-send-hold-shutdown", "member-hold-shutdown", "member-ban-hold-shutdown", "member-admin-hold-shutdown", "member-join-hold-shutdown") or (photo_mode and mode.endswith("-hold-shutdown"))) and held:
            # Host admission is closed now: use an isolated sideband gate rather
            # than expecting a new control RPC to enter a shutting-down plugin.
            release = Path(os.environ["CH_GROUP_TRACE"]).with_name("release-group-shutdown")
            record({"shutdownWaiting": True})
            while not release.exists():
                time.sleep(0.005)
            for pending in held:
                finish(pending)
                record({"settledMethod": pending["method"]})
            held.clear()
        send(rid, {})
        break
    else:
        send(rid, {})
