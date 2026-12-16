import os
import stat
import sys
from pathlib import Path

import pytest
from contact_hub_sdk.testing import FakeCore, schema_check

ROOT = Path(__file__).resolve().parents[1]
VALIDATE = schema_check(ROOT.parents[1] / "schemas")
CONFIG = {"api_id": 1}
SECRETS = {"api_hash": "fedcba98765432100123456789abcdef"}


@pytest.fixture
def core(tmp_path, request):
    # The fixture provides the client factory directly. Production exposes no
    # environment switch that can silently replace a real account with a stub.
    bootstrap = """
import os, sys
def no_network(event, args):
    if event == 'socket.connect':
        raise AssertionError('Network is disabled in Telegram tests.')
sys.addaudithook(no_network)
os.umask(0o077)
sys.path.insert(0, 'tests')
from stub import Stub
from telegram_plugin.plugin import TelegramPlugin
plugin = TelegramPlugin(factory=Stub)
if sys.argv[1] == 'legacy':
    plugin.api_version = '1.0.0'
    plugin.capabilities = {k: v for k, v in plugin.capabilities.items() if k != 'chat.get'}
elif sys.argv[1] == 'empty-object':
    plugin.capabilities = {**plugin.capabilities, 'chat.get': {}}
elif sys.argv[1] == 'without-archive':
    plugin.capabilities = {**plugin.capabilities, 'chat.archive': False}
elif sys.argv[1] == 'without-mentions':
    plugin.capabilities = {k: v for k, v in plugin.capabilities.items() if k != 'mentions.unread'}
elif sys.argv[1] == 'without-scheduled':
    plugin.capabilities = {k: v for k, v in plugin.capabilities.items() if k not in ('scheduled', 'scheduled.edit')}
elif sys.argv[1] == 'without-topics':
    plugin.capabilities = {k: v for k, v in plugin.capabilities.items() if k != 'topics'}
elif sys.argv[1] == 'without-topic-management':
    plugin.capabilities = {k: v for k, v in plugin.capabilities.items() if k not in ('topics.manage', 'topics.pin')}
elif sys.argv[1] == 'without-members':
    plugin.capabilities = {k: v for k, v in plugin.capabilities.items() if k != 'members'}
elif sys.argv[1] == 'without-media-search':
    plugin.capabilities = {k: v for k, v in plugin.capabilities.items() if k != 'media.search'}
elif sys.argv[1] == 'without-pins':
    plugin.capabilities = {k: v for k, v in plugin.capabilities.items() if k != 'pins.list'}
elif sys.argv[1] == 'without-profile-reads':
    plugin.capabilities = {k: v for k, v in plugin.capabilities.items() if k not in ('profile', 'contacts.info')}
elif sys.argv[1] == 'without-user-lists':
    plugin.capabilities = {k: v for k, v in plugin.capabilities.items() if k not in ('common_chats', 'blocked')}
elif sys.argv[1] == 'without-bot-replies':
    plugin.capabilities = {k: v for k, v in plugin.capabilities.items() if k not in ('bots.commands','replies.list')}
elif sys.argv[1] == 'without-message-extras':
    plugin.capabilities = {k: v for k, v in plugin.capabilities.items() if k not in ('seen_by','translate')}
elif sys.argv[1] == 'without-sessions':
    plugin.capabilities = {k: v for k, v in plugin.capabilities.items() if k != 'sessions'}
elif sys.argv[1] == 'without-contact-edit':
    plugin.capabilities = {k: v for k, v in plugin.capabilities.items() if k not in ('lookup.username', 'lookup.phone', 'contacts.edit')}
elif sys.argv[1] == 'fixed-contact-clock':
    from telegram_plugin import contact_edit
    contact_edit.monotonic = lambda: 100.0
elif sys.argv[1] == 'source-close':
    from contextlib import contextmanager
    from contact_hub_sdk import plugin as sdk_plugin, types as dto
    from telegram_plugin import uploads
    held = []
    original_file = uploads.local_file
    @contextmanager
    def tracked_file(path):
        with original_file(path) as opened:
            held.append(opened[0])
            yield opened
    uploads.local_file = tracked_file
    original_wire = sdk_plugin.to_wire
    def checked_wire(result):
        if isinstance(result, dto.MessageResult) and result.message.media is not None:
            assert held and all(source.closed for source in held), 'response preceded source closure'
        return original_wire(result)
    sdk_plugin.to_wire = checked_wire
plugin.run()
"""
    with FakeCore([sys.executable, "-c", bootstrap, getattr(request, "param", "default")], plugin_dir=ROOT, tmp=tmp_path,
                  env={**os.environ, "HOME": str(tmp_path / "home")}, check=VALIDATE) as harness:
        yield harness


def start(core, mode=1, name="a"):
    core.start(name, {"api_id": mode}, SECRETS)
    return core.event("status", account_id=name, state="auth_required" if mode == 2 else "connected")


def test_ghost_status_capability_requires_a_core_that_understands_its_limit(core):
    assert "ghost_mode" not in core.initialize(api_version="1.16.0")["capabilities"]
    start(core)
    error = core.error("ghost.apply", {"account_id": "a", "enabled": True})
    assert error["data"]["code"] == "NOT_SUPPORTED"


def test_ghost_reports_offline_and_suppresses_activity_in_the_original_account(core):
    assert core.initialize()["capabilities"]["ghost_mode"] == {"presence": "best_effort"}
    start(core, mode=250)
    start(core, name="b")
    assert core.call("ghost.apply", {"account_id": "a", "enabled": True}) == {}
    for method, params in (
        ("read.send_receipt", {"max_message_id": "1"}),
        ("typing.send", {"action": "typing"}),
    ):
        assert core.call(method, {"account_id": "a", "chat_id": "17", **params}) == {}
        assert core.call(method, {"account_id": "b", "chat_id": "17", **params}) == {}
    assert core.error("reactions.read", {"account_id": "a", "chat_id": "17"})["data"]["code"] == "NOT_SUPPORTED"
    assert core.call("ghost.apply", {"account_id": "a", "enabled": False}) == {}


def test_ghost_negative_status_acknowledgment_keeps_the_account_connected(core):
    core.start("a", {"api_id": 251}, SECRETS, ghost=True)
    event = core.event("status", account_id="a", state="connected")
    assert event["detail"] == "Telegram did not confirm the requested offline status."
    error = core.error("ghost.apply", {"account_id": "a", "enabled": True})
    assert error["data"]["code"] == "UNAVAILABLE"
    assert core.call("ghost.apply", {"account_id": "a", "enabled": False}) == {}


def test_ghost_start_does_not_publish_connected_after_the_offline_rpc_loses_transport(core):
    core.start("a", {"api_id": 252}, SECRETS, ghost=True)
    core.event("status", account_id="a", state="unavailable")
    states = [event["params"]["state"] for event in core.all_events if event["method"] == "status"]
    assert "connected" not in states[:states.index("unavailable")]
    connected = core.event("status", account_id="a", state="connected")
    assert "detail" not in connected


def test_wire_and_snapshot(core):
    VALIDATE(core.manifest, "manifest.json")
    caps = core.initialize()["capabilities"]
    assert "auth.interactive" in caps and caps["edit"] is True
    start(core)
    assert core.event("conversations.synced")["chat_ids"] == ["17"]
    assert core.event("contacts.upsert")["contacts"][0]["display_name"] == "Sample"
    assert core.event("messages.upsert")["messages"][0]["id"] == "10"
    assert len(core.call("contacts.list", {"account_id": "a"})["contacts"]) == 1
    core.call("chats.sync", {"account_id": "a", "include_archived": False})
    assert sum(e["method"] == "conversations.synced" for e in core.all_events) == 2
    assert core.shutdown() == 0


def test_isolated_sessions_and_stop(core):
    start(core, name="first")
    start(core, name="second")
    for name in ["first", "second"]:
        directory = core.tmp / "accounts" / name / "state"
        assert stat.S_IMODE(directory.stat().st_mode) == 0o700
        path = directory / "telegram.session"
        assert path.read_bytes().startswith(b"SQLite format 3")
        assert stat.S_IMODE(path.stat().st_mode) == 0o600
    shared = core.start_params("third", CONFIG, SECRETS, state_dir=str(directory))
    assert core.error("account.start", shared)["data"]["field"] == "state_dir"
    core.stop("first")
    assert core.event("status", account_id="first", state="disconnected")
    assert core.call("messages.fetch_recent", {"account_id": "second", "chat_id": "17", "limit": 1})["messages"]
    start(core, name="first")
    assert core.shutdown() == 0


def test_invalid_settings(core):
    core.initialize()
    for settings, secrets, field in [({}, SECRETS, "api_id"), (CONFIG, {}, "api_hash"),
                                     ({**CONFIG, "api_hash": "invalid"}, SECRETS, "api_hash"),
                                     ({**CONFIG, "api_hash": None}, SECRETS, "api_hash"),
                                     ({**CONFIG, "proxy_username": 123}, SECRETS, "proxy_username"),
                                     ({**CONFIG, "proxy_host": "auth@host"}, SECRETS, "proxy_host")]:
        assert core.error("account.start", core.start_params("a", settings, secrets))["data"]["field"] == field
    assert SECRETS["api_hash"] not in core.stderr_text
    assert core.shutdown() == 0


def test_auth(core):
    start(core, mode=2)
    a = {"account_id": "a"}
    core.call("auth.begin", {**a, "method": "phone_code"})

    def submit(kind, value, error=False):
        step = core.event("auth.step")["step"]
        assert step["kind"] == kind and bool(step.get("error")) == error
        core.call("auth.submit", {**a, "flow": "sign_in", "step_id": step["step_id"], "value": value})

    submit("phone", "invalid-phone")
    submit("phone", "+19995550000", True)
    submit("code", "00000")
    submit("code", "55881", True)
    submit("password", "wrong-password")
    submit("password", "unique-fixture-password", True)
    assert core.event("auth.step")["step"]["kind"] == "done"
    core.event("status", state="connected")
    assert core.shutdown() == 0
    assert all(value not in core.stderr_text for value in [SECRETS["api_hash"], "+19995550000", "55881", "unique-fixture-password"])


def test_auth_cancel_and_qr_2fa(core):
    start(core, mode=2)
    a = {"account_id": "a"}
    core.call("auth.begin", {**a, "method": "phone_code"})
    old = core.event("auth.step")["step"]["step_id"]
    core.call("auth.cancel", {**a, "flow": "sign_in"})
    core.call("auth.submit", {**a, "flow": "sign_in", "step_id": old, "value": "late-value"})
    core.call("auth.begin", {**a, "method": "qr"})
    qr = core.event("auth.step")["step"]
    assert qr["kind"] == "qr" and qr["data"].startswith("tg://login?")
    password = core.event("auth.step")["step"]
    assert password["kind"] == "password"
    core.call("auth.submit", {**a, "flow": "sign_in", "step_id": password["step_id"], "value": "unique-fixture-password"})
    core.event("status", state="connected")
    assert core.shutdown() == 0
    assert "synthetic-qr" not in core.stderr_text


@pytest.mark.parametrize("mode,reconnecting", [(3, False), (5, True)])
def test_recovery(core, mode, reconnecting):
    core.start("a", {"api_id": mode}, SECRETS)
    if reconnecting:
        core.event("status", state="connected")
    core.event("status", state="unavailable", reconnecting=reconnecting)
    assert core.call("ping") == {}
    core.event("status", state="connecting", reconnecting=reconnecting)
    core.event("status", state="connected")
    assert core.shutdown() == 0
    assert "synthetic-private-error" not in core.stderr_text


def test_failed_sync(core):
    core.start("a", {"api_id": 4}, SECRETS)
    assert core.event("status", state="error")["detail"] == "Telegram operation failed."
    assert not any(e["params"].get("state") == "connected" for e in core.all_events)
    assert core.shutdown() == 0
    assert "synthetic-private-error" not in core.stderr_text


def test_history(core):
    start(core)
    p = {"account_id": "a", "chat_id": "17", "limit": 3}
    def ids(page):
        return [int(m["id"]) for m in page["messages"]]
    page = core.call("messages.fetch_recent", p)
    assert ids(page) == [10, 9, 8]
    next_page = core.call("messages.fetch_recent", {**p, "cursor": page["next_cursor"]})
    assert ids(next_page) == [7, 6, 5]
    for bad in ["broken", "9" * 10000]:
        assert core.error("messages.fetch_recent", {**p, "cursor": bad}, check=False)["data"]["code"] == "INVALID_PARAMS"
    assert core.error("messages.fetch_recent", {**p, "topic_id": "42", "cursor": page["next_cursor"]})["data"]["field"] == "cursor"
    around = core.call("history.around", {**p, "at": "2025-01-01T00:00:05Z"})
    assert ids(around) == [6, 5, 4]
    assert ids(core.call("messages.fetch_recent", {**p, "cursor": around["older_cursor"]})) == [3, 2, 1]
    gap = {**p, "after_message_id": "6", "before_message_id": "10", "limit": 2}
    forward = core.call("history.fill_gap", {**gap, "cursor": around["newer_cursor"]})
    assert ids(forward) == [7, 8]
    end = core.call("history.fill_gap", {**gap, "cursor": forward["next_cursor"]})
    assert ids(end) == [9] and not end.get("next_cursor")
    assert core.error("history.fill_gap", {**gap, "before_message_id": "6"})["data"]["field"] == "before_message_id"
    assert ids(core.call("history.around", {**p, "at": "2000-01-01T00:00:00Z"})) == [3, 2, 1]
    assert ids(core.call("history.around", {**p, "at": "2050-01-01T00:00:00Z"})) == [10, 9, 8]
    assert core.shutdown() == 0


def test_send(core):
    start(core)
    p = {"account_id": "a", "chat_id": "17", "text": "😀x", "client_id": "fixture-key",
         "entities": [{"type": "bold", "offset": 2, "length": 1}]}
    sent = core.call("messages.send", p)["message"]
    assert sent["ext"]["telegram"]["client_id"] == "fixture-key"
    assert sent["entities"] == p["entities"]
    echo = core.event("messages.upsert", where=lambda e: e["messages"][0].get("ext") is not None)
    assert echo["messages"][0] == sent
    assert core.call("messages.send", p)["message"]["id"] == sent["id"]
    empty_key = core.call("messages.send", {**p, "client_id": ""})["message"]
    assert empty_key["ext"]["telegram"]["client_id"] == ""
    assert core.call("messages.send", {**p, "client_id": "another"})["message"]["id"] != sent["id"]
    assert core.error("messages.send", {**p, "entities": [{"type": "bold", "offset": 1, "length": 1}]})["data"]["field"] == "entities"
    stale = core.error("messages.send", {**p, "schedule_at": "2025-04-03T12:00:00Z"})["data"]
    assert stale["code"] == "INVALID_PARAMS" and stale["field"] == "schedule_at"
    assert core.error("messages.send", {**p, "text": "wait"})["data"] == {"code": "FLOOD_WAIT", "seconds": 23}
    error = core.error("messages.send", {**p, "text": "explode"})
    assert error["data"]["code"] == "NETWORK"
    assert "synthetic-private-error" not in str(error) + core.stderr_text
    assert core.shutdown() == 0


def test_basic_reply_requires_observed_relation_before_correlation(core):
    start(core)
    p = {"account_id": "a", "chat_id": "17", "text": "literal", "client_id": "reply-ok",
         "reply_to": {"message_id": "7"}}
    sent = core.call("messages.send", p)["message"]
    assert sent["reply_to"]["message_id"] == "7"
    echo = core.event("messages.upsert", where=lambda e: e["messages"][0].get("ext") is not None)
    assert echo["messages"][0] == sent
    for text in ("reply-wrong", "reply-read-flood"):
        key = "key-" + text
        err = core.error("messages.send", {**p, "text": text, "client_id": key})
        assert err["data"] == {"code": "NETWORK", "outcome": "unknown", "retry_safe": False}
        assert not any(message.get("ext", {}).get("telegram", {}).get("client_id") == key
                       for event in core.all_events if event["method"] == "messages.upsert"
                       for message in event["params"]["messages"])
    assert core.shutdown() == 0


def test_eof_during_sign_in(core):
    start(core, mode=2)
    core.call("auth.begin", {"account_id": "a", "method": "phone_code"})
    core.event("auth.step")
    core.close_stdin()
    assert core.wait_exit(timeout=5) == 0


def test_message_actions(core):
    start(core)
    p = {"account_id": "a", "chat_id": "17", "message_id": "4"}
    assert core.call("messages.get", p)["message"]["text"] == "Row 4"
    edited = core.call("messages.edit", {**p, "text": "😀new", "entities": [{"type": "bold", "offset": 2, "length": 3}],
                                           "no_webpage": True})["message"]
    assert edited["text"] == "😀new" and edited["edited"]
    assert core.call("messages.edit", {**p, "text": "😀new", "entities": edited["entities"]})["message"]["id"] == "4"
    assert core.error("messages.edit", {**p, "path": "/synthetic/file"})["data"]["code"] == "NOT_SUPPORTED"
    core.call("messages.pin", {**p, "silent": True, "for_me_only": True})
    core.call("messages.unpin", p)
    core.call("messages.unpin", {"account_id": "a", "chat_id": "17"})
    forwarded = core.call("messages.forward", {"account_id": "a", "from_chat_id": "17", "to_chat_id": "18",
                                                "message_ids": ["4", "5"], "drop_author": True,
                                                "drop_captions": True, "silent": True})
    assert len(forwarded["messages"]) == 2
    assert all(m["chat_id"] == "18" for m in forwarded["messages"])
    core.call("messages.delete", {"account_id": "a", "chat_id": "17", "message_ids": ["4"], "revoke": False})
    assert not core.call("messages.get", p).get("message")
    # An ID from another DM must not be edited, deleted, forwarded or pinned.
    wrong = {**p, "message_id": "99"}
    for method, params in [("messages.get", wrong), ("messages.edit", {**wrong, "text": "x"}),
                           ("messages.pin", wrong), ("messages.unpin", wrong),
                           ("messages.delete", {"account_id": "a", "chat_id": "17", "message_ids": ["5", "99"], "revoke": True}),
                           ("messages.forward", {"account_id": "a", "from_chat_id": "17", "to_chat_id": "18", "message_ids": ["99"]})]:
        assert core.error(method, params)["data"]["code"] == "NOT_FOUND"
    assert core.call("messages.get", {**p, "message_id": "5"})["message"]
    assert core.shutdown() == 0


def test_activity_and_drafts(core):
    start(core)
    p = {"account_id": "a", "chat_id": "17"}
    core.call("read.send_receipt", {**p, "max_message_id": "10"})
    core.call("read.send_receipt", {**p, "chat_id": "-1000000000008", "topic_id": "4", "max_message_id": "10"})
    core.call("typing.send", {**p, "action": "typing"})
    core.call("typing.send", {**p, "action": "cancel"})
    assert core.error("typing.send", {**p, "action": "speaking"})["data"]["code"] == "NOT_SUPPORTED"
    core.call("drafts.save", {**p, "draft": {"text": "😀note", "reply_to": "4",
                                            "entities": [{"type": "italic", "offset": 2, "length": 4}]}})
    core.call("drafts.save", {**p, "draft": {"text": "", "reply_to": "4"}})
    assert core.error("drafts.save", {**p, "topic_id": "4", "draft": {"text": "x"}})["data"]["code"] == "NOT_SUPPORTED"
    assert core.shutdown() == 0


def test_media_downloads_and_avatars(core):
    start(core)
    p = {"account_id": "a", "chat_id": "17", "message_id": "100", "what": "full", "priority": 3}
    info = core.call("messages.get", {k: v for k, v in p.items() if k not in ("what", "priority")})["message"]["media"]
    assert info["kind"] == "document" and info["filename"] == "../../remote.bin"
    result = core.call("media.download", p)
    path = Path(result["path"])
    assert path.is_relative_to(core.tmp / "accounts" / "a" / "cache") and path.read_bytes() == b"fixture"
    progress = core.event("transfer.progress", where=lambda e: e.get("done_bytes") == 7)
    assert progress["request_id"] is not None and progress["direction"] == "download"
    assert core.event("media.ready")["path"] == result["path"]
    thumb = core.call("media.download", {**p, "message_id": "101", "what": "thumb"})
    assert thumb["mime"] == "image/jpeg" and Path(thumb["path"]).read_bytes() == b"img"
    avatar = core.call("avatars.download", {"account_id": "a", "kind": "user", "id": "17", "size": "small"})
    assert Path(avatar["path"]).read_bytes() == b"avatar"
    assert core.event("avatar.ready")["path"] == avatar["path"]
    assert not core.call("avatars.download", {"account_id": "a", "kind": "user", "id": "18"}).get("path")
    assert core.shutdown() == 0


@pytest.mark.parametrize("core,api,enabled", [
    ("default", "1.18.0", False), ("default", "1.19.0-rc.1", False), ("default", "1.20.0-alpha", False),
    ("legacy", "1.19.0", False), ("default", "1.19.0+build", True),
], indirect=["core"])
def test_bounded_download_requires_stable_core_and_plugin_then_returns_receipt(core, api, enabled):
    capabilities = core.initialize(api_version=api)["capabilities"]
    assert (capabilities.get("media.download_bounded") is True) == enabled
    start(core)
    target = {"account_id": "a", "chat_id": "17", "message_id": "100", "what": "full"}
    error = core.error("media.download", {**target, "max_bytes": 6})
    assert error["data"] == {"code": "NOT_SUPPORTED", "capability": "media.download_bounded"}
    before = len(core.all_events)
    if enabled:
        result = core.call("media.download", {**target, "max_bytes": 7})
        assert result["bytes"] == 7 and Path(result["path"]).read_bytes() == b"fixture"
        assert not any(event["method"] == "media.ready" for event in core.all_events[before:])
    manual = core.call("media.download", target)
    assert Path(manual["path"]).read_bytes() == b"fixture" and core.event("media.ready")["path"] == manual["path"]


def test_file_and_album_upload_wire(core, tmp_path):
    assert "send.schedule_album" not in core.initialize(api_version="1.19.0")["capabilities"]
    start(core)
    path = tmp_path / "fixture.bin"
    path.write_bytes(b"fixture")
    p = {"account_id": "a", "chat_id": "17", "path": str(path), "caption": "**😀x**",
         "entities": [{"type": "bold", "offset": 2, "length": 3}], "filename": "custom.bin",
         "mime": "application/octet-stream", "silent": True, "as_file": True, "spoiler": True}
    result = core.call("messages.send_file", p)["message"]
    assert result["text"] == p["caption"] and result["entities"] == p["entities"]
    assert result["media"]["filename"] == "custom.bin" and result["media"]["has_spoiler"]
    assert core.event("transfer.progress", where=lambda e: e["direction"] == "upload")["request_id"] is not None
    image = tmp_path / "fixture.png"
    image.write_bytes(b"\x89PNG\r\n\x1a\nfixture")
    photo = core.call("messages.send_file", {"account_id": "a", "chat_id": "-1000000000008", "path": str(image),
                         "kind": "photo", "topic_id": "42", "reply_to": {"message_id": "7"}, "spoiler": True})["message"]
    assert photo["media"]["kind"] == "photo" and photo["topic_id"] == "42"
    album = core.call("messages.send_album", {"account_id": "a", "chat_id": "17", "caption": "Album",
              "items": [{"path": str(path), "as_file": True, "spoiler": True}, {"path": str(path), "caption": "Second"}]})["messages"]
    assert len(album) == 2 and [m["text"] for m in album] == ["Album", "Second"]
    assert album[0]["media"]["has_spoiler"] and album[0]["grouped_id"] == album[1]["grouped_id"]
    scheduled = core.error("messages.send_album", {"account_id": "a", "chat_id": "17",
                           "items": [{"path": str(path)}, {"path": str(path)}],
                           "schedule_at": "2027-01-01T00:00:00Z"})
    assert scheduled["data"]["code"] == "NOT_SUPPORTED"
    assert core.error("messages.send_file", {**p, "kind": "video_note"})["data"]["field"] == "as_file"
    assert core.error("messages.send_file", {"account_id": "a", "chat_id": "17", "path": str(path),
                    "kind": "video"})["data"]["field"] == "path"
    assert core.error("messages.send_file", {**p, "duration": 3})["data"]["field"] == "duration"
    assert core.shutdown() == 0


def test_poll_family_wire_and_account_scope(core):
    start(core)
    start(core, name="b")
    p = {"account_id": "a", "chat_id": "-1000000000008", "topic_id": "42", "reply_to": {"message_id": "7"},
         "question": "**😀Question**", "options": ["**A**", "B"], "quiz": True, "correct_option": 1,
         "anonymous": False, "multiple": False, "silent": False, "close_after_seconds": 30,
         "solution": "😀why", "solution_entities": [{"type": "bold", "offset": 2, "length": 3}]}
    created = core.call("polls.create", p)["message"]
    poll = created["poll"]
    assert poll["question"] == p["question"] and [a["text"] for a in poll["options"]] == p["options"]
    assert not poll["anonymous"] and poll["quiz"] and created["topic_id"] == "42"
    assert poll["close_at"] == "2025-01-01T00:00:30.000Z"
    target = {"account_id": "a", "chat_id": p["chat_id"], "message_id": created["id"]}
    voted = core.call("polls.vote", {**target, "option_ids": [poll["options"][1]["id"]]})["message"]["poll"]
    assert voted["options"][1]["chosen"] and voted["options"][1]["correct"]
    assert voted["solution"] == "😀why" and voted["solution_entities"] == p["solution_entities"]
    assert core.error("polls.vote", {**target, "account_id": "b", "option_ids": []})["data"]["code"] == "NOT_FOUND"
    closed = core.call("polls.close", target)["message"]["poll"]
    assert closed["closed"]
    assert core.call("polls.close", target)["message"]["poll"]["closed"]
    assert core.error("polls.vote", {**target, "option_ids": []})["data"]["code"] == "FORBIDDEN"
    assert core.error("polls.create", {**p, "schedule_at": "2027-01-01T00:00:00Z"})["data"]["code"] == "NOT_SUPPORTED"
    assert core.error("polls.create", {**p, "reply_to": {"message_id": "7", "quote_text": "Q"}})["data"]["code"] == "NOT_SUPPORTED"
    assert core.shutdown() == 0


def test_poll_retraction_and_uncertain_send_are_truthful(core):
    start(core)
    p = {"account_id": "a", "chat_id": "17", "question": "Plain", "options": ["A", "B"], "multiple": True}
    created = core.call("polls.create", p)["message"]
    target = {"account_id": "a", "chat_id": "17", "message_id": created["id"]}
    ids = [option["id"] for option in created["poll"]["options"]]
    assert all(option["chosen"] for option in core.call("polls.vote", {**target, "option_ids": ids})["message"]["poll"]["options"])
    assert all(not option["chosen"] for option in core.call("polls.vote", {**target, "option_ids": []})["message"]["poll"]["options"])
    error = core.error("polls.create", {**p, "question": "explode-poll"})
    assert error["data"]["code"] == "NETWORK"
    assert "synthetic-private-poll-error" not in str(error) + core.stderr_text
    assert core.shutdown() == 0


def test_messages_get_hydrates_sparse_personal_poll_results(core):
    start(core, mode=6)
    created = core.call("polls.create", {"account_id": "a", "chat_id": "17", "question": "Personal results", "options": ["A", "B"]})["message"]
    p = {"account_id": "a", "chat_id": "17", "message_id": created["id"]}
    core.call("polls.vote", {**p, "option_ids": [created["poll"]["options"][0]["id"]]})
    read = core.call("messages.get", p)["message"]["poll"]
    assert [value["chosen"] for value in read["options"]] == [True, False]
    assert read["total_voters"] == 1
    assert core.shutdown() == 0


def test_ordinary_reactions_wire_snapshot_paging_and_account_isolation(core):
    caps = core.initialize()["capabilities"]
    assert caps["reactions.set"]["max"] == 100 and caps["reactions.custom"] and caps["reactions.who"]
    assert caps["reactions.unread"] is True
    assert caps["paid.react"] is True and caps["reactions.effects"] is True
    start(core, mode=7)
    start(core, name="b")
    available = core.call("reactions.available", {"account_id": "a", "chat_id": "17"})
    assert available == {"reactions": [{"emoji": "❤️"}, {"emoji": "👍"}], "allow_custom": False, "max_per_message": 1}
    p = {"account_id": "a", "chat_id": "17", "message_id": "4"}
    selected = core.call("reactions.set", {**p, "reactions": [{"emoji": "❤️"}], "big": True})["message"]
    assert selected["reactions"] == [{"key": {"emoji": "❤️"}, "count": 1, "mine": True}]
    assert core.call("messages.get", p)["message"]["reactions"] == selected["reactions"], "get hydrates the stub's minimal view"
    assert "reactions" not in core.call("messages.get", {**p, "account_id": "b"})["message"]
    custom = core.call("reactions.set", {**p, "reactions": [{"custom_emoji_id": "9007199254740993"}]})["message"]
    assert custom["reactions"][0]["key"] == {"custom_emoji_id": "9007199254740993"}
    assert core.call("reactions.set", {**p, "reactions": []})["message"]["reactions"] == []
    first = core.call("reactions.who", {**p, "limit": 2})
    assert first["reactors"][0]["user_id"] == "17" and first["reactors"][0]["name"] == "Sample"
    assert first["next_cursor"], "a short page with a server continuation is not exhausted"
    assert core.error("reactions.who", {**p, "account_id": "b", "limit": 2, "cursor": first["next_cursor"]})["data"]["field"] == "cursor"
    assert core.call("reactions.who", {**p, "limit": 2, "cursor": first["next_cursor"]}) == {"reactors": []}
    assert core.error("reactions.set", {**p, "reactions": [{"paid": True}]})["data"]["code"] == "NOT_SUPPORTED"
    assert core.error("reactions.set", {**p, "message_id": "99", "reactions": []})["data"]["code"] == "NOT_FOUND"
    error = core.error("reactions.set", {**p, "reactions": [{"emoji": "explode-reaction"}]})
    assert error["data"]["code"] == "NETWORK"
    assert "synthetic-private-reaction-error" not in str(error) + core.stderr_text
    assert core.shutdown() == 0


def test_unread_reactions_wire_oldest_batch_topic_read_and_account_isolation(core):
    start(core)
    start(core, name="b")
    p = {"account_id": "a", "chat_id": "17"}
    assert core.call("reactions.list_unread", {**p, "limit": 2}) == {"message_ids": ["2", "5"]}
    assert core.call("reactions.read", p) == {}, "positive server acknowledgements must be finished before success"
    assert core.call("reactions.list_unread", {**p, "limit": 3}) == {"message_ids": []}
    assert core.call("reactions.list_unread", {**p, "account_id": "b", "limit": 3}) == {"message_ids": ["2", "5", "9"]}
    topic = {"account_id": "a", "chat_id": "-1000000000008", "topic_id": "42"}
    assert core.call("reactions.list_unread", {**topic, "topic_id": None, "limit": 3}) == {"message_ids": ["11", "41", "45"]}
    assert core.call("reactions.list_unread", {**topic, "limit": 2}) == {"message_ids": ["41", "45"]}
    assert core.call("reactions.read", topic) == {}
    assert core.call("reactions.list_unread", {**topic, "limit": 2}) == {"message_ids": []}
    assert core.call("reactions.list_unread", {**topic, "topic_id": "1", "limit": 2}) == {"message_ids": ["11"]}, "reading topic42 must not clear General"
    assert core.call("reactions.read", {**topic, "topic_id": None}) == {}
    assert core.call("reactions.list_unread", {**topic, "topic_id": None, "limit": 3}) == {"message_ids": []}
    bot = {"account_id": "a", "chat_id": "18", "topic_id": "7"}
    assert core.call("reactions.list_unread", {**bot, "limit": 2}) == {"message_ids": ["70", "72"]}
    assert core.call("reactions.read", bot) == {}
    assert core.call("reactions.list_unread", {**bot, "limit": 2}) == {"message_ids": []}
    assert core.error("reactions.read", {**p, "topic_id": "42"})["data"]["field"] == "topic_id"
    assert core.shutdown() == 0


def test_unread_read_network_error_stays_unknown_and_redacted(core):
    start(core, mode=8)
    p = {"account_id": "a", "chat_id": "17"}
    error = core.error("reactions.read", p)
    assert error["data"] == {"code": "NETWORK", "outcome": "unknown", "retry_safe": False}
    assert core.call("reactions.list_unread", {**p, "limit": 2}) == {"message_ids": ["2", "5"]}
    assert "synthetic-private-unread-error" not in str(error) + core.stderr_text
    assert core.shutdown() == 0


def test_cancelling_dispatched_unread_write_preserves_unknown_through_sdk_wire(core):
    start(core, mode=9)
    p = {"account_id": "a", "chat_id": "17"}
    request_id = core.send_request("reactions.read", p)
    assert core.call("ping") == {}, "the later ping runs after the read handler has reached its client await"
    core.cancel(request_id)
    response = core.response(request_id)
    assert response["error"]["data"] == {"code": "NETWORK", "outcome": "unknown", "retry_safe": False}
    assert core.call("reactions.list_unread", {**p, "limit": 2}) == {"message_ids": ["2", "5"]}
    assert core.shutdown() == 0


def test_dialog_flags_capabilities_scope_and_sparse_ack(core):
    caps = core.initialize()["capabilities"]
    assert all(caps[key] is True for key in ("chat.flags", "chat.pin", "chat.mark_unread", "chat.archive"))
    assert caps["chat.mute"] is True and caps["auto_delete"] is True
    start(core)
    start(core, name="b")
    p = {"account_id": "a", "chat_id": "17"}
    method = "chats.set_flags"
    start_events = len(core.all_events)
    for field, value, cap in [("muted", False, "chat.mute"),
                              ("mute_until", "2027-01-01T00:00:00Z", "chat.mute")]:
        error = core.error(method, {**p, "chat_id": "invalid", "pinned": True, field: value})
        assert error["data"]["code"] == "INVALID_PARAMS" and error["data"]["field"] == "chat_id"
    assert core.call(method, {**p, "archived": None, "marked_unread": None}) == {}
    assert core.error(method, {**p, "chat_id": "017"})["data"]["field"] == "chat_id"
    assert len(core.all_events) == start_events

    for pin, mark in [(True, True), (False, True), (True, False), (False, False)]:
        assert core.call(method, {**p, "pinned": pin, "marked_unread": mark}) == {}
        event = core.all_events[-1]
        assert event["method"] == "conversations.upsert" and "id" in event
        assert event["params"]["conversations"] == [{"id": "17", "kind": "dm", "pinned": pin, "marked_unread": mark}]
    assert core.call(method, {**p, "pinned": True}) == {}
    assert len(core.all_events) == start_events + 5
    for owner, expected in [("a", True), ("b", False)]:
        before = len(core.all_events)
        assert core.call("chats.sync", {"account_id": owner}) == {}
        conversation = next(e["params"]["conversations"][0] for e in core.all_events[before:]
                            if e["method"] == "conversations.upsert")
        assert conversation["pinned"] is expected and conversation["marked_unread"] is False
        assert conversation["read_inbox_max_id"] == "2" and conversation["title"] == "Sample"


def test_dialog_flags_partial_refusal_and_lost_ack(core):
    start(core, mode=10)
    method = "chats.set_flags"
    params = {"account_id": "a", "chat_id": "17", "pinned": True, "marked_unread": True}
    before = len(core.all_events)
    error = core.error(method, params)
    assert error["data"] == {"code": "NETWORK", "reason": "outcome_unknown", "outcome": "unknown", "retry_safe": False}
    assert len(core.all_events) == before + 1
    assert core.all_events[-1]["params"]["conversations"] == [
        {"id": "17", "kind": "dm", "pinned": True, "marked_unread": False}]
    core.auto_answer = False
    for desired, cancel in [(False, True), (True, False)]:
        rid = core.send_request(method, {**params, "pinned": desired, "marked_unread": None})
        event = core.request("conversations.upsert")
        assert event["params"]["conversations"] == [{"id": "17", "kind": "dm", "pinned": desired}]
        if cancel:
            core.cancel(rid)
        else:
            core.answer(event, error={"code": -32007, "message": "Timed out", "data": {"code": "TIMEOUT"}})
        data = core.response(rid)["error"]["data"]
        assert data["outcome"] == "unknown" and data["retry_safe"] is False
        if cancel:
            # Caller cancellation leaves the actual worker awaiting this ACK;
            # its original account admission must remain held until it settles.
            assert core.error(method, {**params, "marked_unread": None})["data"]["code"] == "UNAVAILABLE"
            core.answer(event)
            core.call("ping")
    core.auto_answer = True


@pytest.mark.parametrize("core", ["default", "empty-object"], indirect=True)
def test_chat_get_observes_the_selected_account_without_events(core):
    result = core.initialize()
    assert result["api_version"] == "1.20.0" and result["capabilities"]["chat.get"] in (True, {})
    start(core, name="a")
    start(core, name="b")
    core.call("chats.set_flags", {"account_id": "a", "chat_id": "17", "marked_unread": True})
    before = len(core.all_events)
    for account, marked in [("a", True), ("b", False)]:
        assert core.call("chats.get", {"account_id": account, "chat_id": "17"}) == {"conversation": {
            "id": "17", "kind": "dm", "pinned": False, "marked_unread": marked, "archived": False,
            "auto_delete_seconds": 0, "ext": {"telegram": {"chat_settings": {
                "mute_state": "inherited", "can_set_mute": True, "can_set_auto_delete": False}}}}}
    for owner, chat, code in [("missing", "17", "UNKNOWN_ACCOUNT"), ("a", "017", "INVALID_PARAMS"),
                              ("a", "99", "NOT_FOUND")]:
        assert core.error("chats.get", {"account_id": owner, "chat_id": chat})["data"]["code"] == code
    assert len(core.all_events) == before


def test_timed_notification_mute_and_explicit_zero_unmute_through_wire(core):
    caps = core.initialize()["capabilities"]
    assert caps["chat.mute"] is True and caps["auto_delete"] is True
    start(core)
    p = {"account_id": "a", "chat_id": "17"}
    for fields, expected in [({"muted": True, "mute_until": "2030-01-01T00:00:00Z"},
                              (True, "2030-01-01T00:00:00.000Z")), ({"muted": False},
                              (False, "1970-01-01T00:00:00.000Z"))]:
        assert core.call("chats.set_flags", {**p, **fields}) == {}
        result = core.call("chats.get", p)["conversation"]
        assert (result["muted"], result["mute_until"]) == expected
        assert result["ext"]["telegram"]["chat_settings"] == {
            "mute_state": "explicit", "can_set_mute": True, "can_set_auto_delete": False}
    before = len(core.all_events)
    assert core.error("chats.set_auto_delete", {**p, "seconds": 0})["data"]["code"] == "FORBIDDEN"
    assert len(core.all_events) == before


@pytest.mark.parametrize("core", ["legacy"], indirect=True)
def test_legacy_telegram_capability_gate_precedes_account_lookup(core):
    result = core.initialize()
    assert result["api_version"] == "1.0.0" and "chat.get" not in result["capabilities"]
    error = core.error("chats.get", {"account_id": "missing", "chat_id": "17"})
    assert error["data"] == {"code": "NOT_SUPPORTED", "capability": "chat.get"}


def test_archive_is_account_scoped_and_sparse_through_sdk_wire(core):
    start(core, name="a")
    start(core, name="b")
    p = {"account_id": "a", "chat_id": "17"}
    assert core.call("chats.set_flags", {**p, "pinned": True}) == {}
    for desired in (True, False):
        before = len(core.all_events)
        assert core.call("chats.set_flags", {**p, "archived": desired}) == {}
        events = core.all_events[before:]
        assert len(events) == 1 and events[0]["method"] == "conversations.upsert"
        assert events[0]["params"]["conversations"] == [
            {"id": "17", "kind": "dm", "archived": desired, "pinned": False}]
        assert core.call("chats.get", p)["conversation"]["archived"] is desired
        assert core.call("chats.get", {**p, "account_id": "b"})["conversation"]["archived"] is False
        before = len(core.all_events)
        assert core.call("chats.sync", {**p, "include_archived": True}) == {}
        full = next(e["params"]["conversations"][0] for e in core.all_events[before:]
                    if e["method"] == "conversations.upsert")
        assert full["archived"] is desired
        assert full["title"] == "Sample" and full["read_inbox_max_id"] == "2"
    assert core.shutdown() == 0


@pytest.mark.parametrize("core", ["without-archive"], indirect=True)
def test_archive_false_requires_the_same_capability_and_preflights_mixed_changes(core):
    assert core.initialize()["capabilities"].get("chat.archive") in (None, False)
    start(core, name="a")
    before = len(core.all_events)
    for desired in (True, False):
        error = core.error("chats.set_flags", {"account_id": "a", "chat_id": "invalid",
                                               "archived": desired, "pinned": True})
        assert error["data"] == {"code": "NOT_SUPPORTED", "capability": "chat.archive"}
    assert len(core.all_events) == before
    assert core.call("chats.get", {"account_id": "a", "chat_id": "17"})["conversation"]["pinned"] is False
    assert core.shutdown() == 0


def test_profile_reads_use_exact_user_and_self_identity_without_paths_events_or_receipts(core):
    # This high-level Stub exercises ordinary Profile DTO projection; it owns no
    # MTProtoSender receive interval. Negotiate the last API before reviewed
    # profile edits; own_profile_update_native covers the genuine API1.12 path.
    caps = core.initialize(api_version="1.11.0")["capabilities"]
    assert caps["contacts.info"] is True and caps["profile"] is True
    assert "profile.edit" not in caps
    start(core, name="a")
    start(core, mode=13, name="b")
    before = len(core.all_events)
    for account, mode in (("a", 1), ("b", 13)):
        card = core.call("contacts.info", {"account_id": account, "user_id": "17"})["profile"]
        assert card["user_id"] == "17" and card["display_name"] == "Sample"
        assert card["bio"] == f"Literal <profile> 😀 · fixture {mode}" and card["birthday"] == "--02-29"
        assert card["is_contact"] is True and card["is_premium"] is True and card["is_blocked"] is False
        assert card["status"] == {"state": "recently"} and card["common_chats_count"] == 2
        assert "avatar_path" not in card and "ext" not in card and "access_hash" not in str(card)
        own = core.call("profile.get", {"account_id": account})["profile"]
        assert own["user_id"] == "100" and own["display_name"] == "Owner" and own["is_contact"] is False
        assert own["first_name"] == "Owner" and own["bio"] == f"Literal <profile> 😀 · fixture {mode}"
        assert {"last_name", "username", "phone", "avatar_path", "ext"}.isdisjoint(own)
    large = core.call("contacts.info", {"account_id": "a", "user_id": str(2**40)})["profile"]
    assert large["user_id"] == str(2**40)
    assert core.error("contacts.info", {"account_id": "a", "user_id": "-1000000000008"})["data"]["code"] == "INVALID_PARAMS"
    assert len(core.all_events) == before, "profile reads never emit receipts, cache upserts or other events"
    assert core.shutdown() == 0


@pytest.mark.parametrize("core", ["without-profile-reads"], indirect=True)
def test_absent_profile_capabilities_refuse_before_owner_or_native_lookup(core):
    caps = core.initialize()["capabilities"]
    assert not caps.get("profile") and not caps.get("contacts.info")
    for method, capability, params in [("contacts.info", "contacts.info", {"user_id": "invalid"}),
                                        ("profile.get", "profile", {})]:
        assert core.error(method, {"account_id": "missing", **params})["data"] == {
            "code": "NOT_SUPPORTED", "capability": capability}
    assert core.shutdown() == 0


def test_pinned_pages_use_real_schema_scope_and_reject_old_run_cursor(core):
    assert core.initialize()["capabilities"]["pins.list"] is True
    start(core, name="a")
    start(core, name="b")
    p = {"account_id": "a", "chat_id": "-1000000000008", "topic_id": "42", "limit": 2}
    before = len(core.all_events)
    first = core.call("pins.list", p)
    assert [m["id"] for m in first["messages"]] == ["90", "70"]
    assert all(m["chat_id"] == p["chat_id"] and m["topic_id"] == "42" and m["is_pinned"] is True for m in first["messages"])
    second = core.call("pins.list", {**p, "cursor": first["next_cursor"]})
    assert [m["id"] for m in second["messages"]] == ["40"] and second["next_cursor"]
    assert core.call("pins.list", {**p, "cursor": second["next_cursor"]}) == {"messages": []}
    for changed in [{"account_id": "b"}, {"topic_id": "43"}]:
        assert core.error("pins.list", {**p, **changed, "cursor": first["next_cursor"]})["data"]["code"] == "INVALID_PARAMS"
    assert len(core.all_events) == before
    core.stop("a")
    start(core, name="a")
    assert core.error("pins.list", {**p, "cursor": first["next_cursor"]})["data"]["code"] == "INVALID_PARAMS"
    assert core.shutdown() == 0


@pytest.mark.parametrize("core", ["without-pins"], indirect=True)
def test_missing_pins_capability_refuses_before_account_or_cursor_lookup(core):
    assert not core.initialize()["capabilities"].get("pins.list")
    assert core.error("pins.list", {"account_id": "missing", "chat_id": "invalid", "limit": 2,
                                    "cursor": "invalid"})["data"] == {"code": "NOT_SUPPORTED", "capability": "pins.list"}
    assert core.shutdown() == 0


def test_mentions_are_scoped_oldest_bounded_and_clear_only_the_requested_topic(core):
    assert core.initialize()["capabilities"]["mentions.unread"] is True
    start(core, name="a")
    start(core, name="b")
    p = {"account_id": "a", "chat_id": "-1000000000008", "topic_id": "42"}
    before = len(core.all_events)
    assert core.call("mentions.list_unread", {**p, "limit": 1}) == {"message_ids": ["41"]}
    assert core.call("mentions.list_unread", {**p, "limit": 200}) == {"message_ids": ["41", "45"]}
    assert core.call("mentions.read", p) == {}
    assert core.call("mentions.list_unread", {**p, "limit": 2}) == {"message_ids": []}
    assert core.call("mentions.list_unread", {**p, "topic_id": "43", "limit": 2}) == {"message_ids": ["50"]}
    assert core.call("mentions.list_unread", {**p, "topic_id": "1", "limit": 2}) == {"message_ids": ["11"]}
    assert core.call("mentions.list_unread", {**p, "account_id": "b", "limit": 2}) == {"message_ids": ["41", "45"]}
    assert core.call("mentions.read", {**p, "account_id": "b", "topic_id": None}) == {}
    assert core.call("mentions.list_unread", {**p, "account_id": "b", "topic_id": None, "limit": 200}) == {"message_ids": []}
    assert core.call("mentions.list_unread", {**p, "chat_id": "-8", "topic_id": None, "limit": 200}) == {"message_ids": ["2", "5"]}
    assert core.call("mentions.read", {**p, "chat_id": "-8", "topic_id": None}) == {}
    assert len(core.all_events) == before, "mention acknowledgements never fabricate counters or message changes"
    assert core.shutdown() == 0


@pytest.mark.parametrize("core", ["without-mentions"], indirect=True)
def test_missing_mentions_capability_rejects_before_owner_or_scope_lookup(core):
    assert not core.initialize()["capabilities"].get("mentions.unread")
    for method in ("mentions.list_unread", "mentions.read"):
        p = {"account_id": "missing", "chat_id": "invalid", "limit": 2} if method.endswith("list_unread") else {
            "account_id": "missing", "chat_id": "invalid"}
        assert core.error(method, p)["data"] == {"code": "NOT_SUPPORTED", "capability": "mentions.unread"}
    assert core.shutdown() == 0


def test_mention_writes_refuse_ghost_and_unavailable_scopes_without_success(core):
    core.start("ghost", CONFIG, SECRETS, ghost=True)
    core.event("status", account_id="ghost", state="connected")
    p = {"account_id": "ghost", "chat_id": "-1000000000008"}
    assert core.error("mentions.read", p)["data"] == {"code": "NOT_SUPPORTED", "capability": "mentions.unread"}
    assert core.call("mentions.list_unread", {**p, "topic_id": "42", "limit": 2}) == {"message_ids": ["41", "45"]}
    start(core, name="a")
    assert core.error("mentions.read", {**p, "account_id": "a", "chat_id": "17"})["data"]["code"] == "NOT_SUPPORTED"
    core.stop("a")
    assert core.error("mentions.read", {**p, "account_id": "a"})["data"]["code"] == "UNKNOWN_ACCOUNT"
    assert core.shutdown() == 0


def test_lost_and_cancelled_mention_writes_remain_unknown_through_sdk(core):
    start(core, mode=11, name="failed")
    p = {"account_id": "failed", "chat_id": "-1000000000008", "topic_id": "42"}
    error = core.error("mentions.read", p)
    assert error["data"] == {"code": "NETWORK", "outcome": "unknown", "retry_safe": False}
    assert "synthetic-private-mention-error" not in str(error) + core.stderr_text
    assert core.call("mentions.list_unread", {**p, "limit": 2}) == {"message_ids": ["41", "45"]}
    start(core, mode=12, name="cancelled")
    p["account_id"] = "cancelled"
    request = core.send_request("mentions.read", p)
    assert core.call("ping") == {}
    core.cancel(request)
    assert core.response(request)["error"]["data"] == {"code": "NETWORK", "outcome": "unknown", "retry_safe": False}
    assert core.call("mentions.list_unread", {**p, "limit": 2}) == {"message_ids": ["41", "45"]}
    assert core.shutdown() == 0


@pytest.mark.parametrize("core", ["source-close"], indirect=True)
def test_send_file_success_is_serialized_only_after_the_real_source_handle_closes(core, tmp_path):
    from contact_hub_sdk import file_source_released_on_success
    result = core.initialize()
    assert file_source_released_on_success(result["capabilities"])
    start(core)
    selected = tmp_path / "synthetic-source.bin"
    selected.write_bytes(b"fixture")
    reply = core.call("messages.send_file", {"account_id":"a", "chat_id":"17", "path":str(selected), "kind":"document"})
    assert reply["message"]["media"]["kind"] == "document"
    selected.unlink()
    assert core.call("ping") == {}
    assert core.shutdown() == 0


def test_media_search_all_explicit_kinds_schema_literal_query_and_no_receipts_or_ingest(core):
    kinds = ["photo", "video", "music", "voice", "document", "link", "gif", "round"]
    assert core.initialize()["capabilities"]["media.search"] == {"kinds": kinds}
    start(core, name="a")
    start(core, mode=13, name="b")
    p = {"account_id": "a", "chat_id": "-1000000000008", "topic_id": "42", "limit": 2,
         "kind": "photo", "query": "  literal <query> 😀  "}
    before = len(core.all_events)
    for kind in kinds:
        first = core.call("media.search", {**p, "kind": kind})
        assert [item["id"] for item in first["messages"]] == ["90", "70"]
        assert all(item["chat_id"] == p["chat_id"] and item["topic_id"] == "42" for item in first["messages"])
        if kind == "link":
            assert "media" not in first["messages"][0] and first["messages"][0]["entities"][0]["type"] == "url"
        else:
            expected = "video_note" if kind == "round" else kind
            assert first["messages"][0]["media"]["kind"] == expected
            assert p["query"] in first["messages"][0]["text"]
        second = core.call("media.search", {**p, "kind": kind, "cursor": first["next_cursor"]})
        assert [item["id"] for item in second["messages"]] == ["40"] and second["next_cursor"]
        assert core.call("media.search", {**p, "kind": kind, "cursor": second["next_cursor"]}) == {"messages": []}
        assert not {"avatar_path", "path", "ext"}.intersection(first["messages"][0])
    assert len(core.all_events) == before, "searches do not ingest, download, mark read, or emit events"
    other = core.call("media.search", {**p, "account_id": "b"})
    assert "fixture 13" in other["messages"][0]["text"]
    assert core.shutdown() == 0


def test_media_search_wire_cursor_exact_query_scope_account_and_stop_start(core):
    core.initialize();start(core)
    p = {"account_id": "a", "chat_id": "17", "kind": "photo", "limit": 2}
    first = core.call("media.search", p)
    for changed in ({"chat_id": "18"}, {"kind": "gif"}, {"query": ""}, {"query": "literal"}):
        assert core.error("media.search", {**p, **changed, "cursor": first["next_cursor"]})["data"]["code"] == "INVALID_PARAMS"
    start(core, name="b")
    assert core.error("media.search", {**p, "account_id": "b", "cursor": first["next_cursor"]})["data"]["code"] == "INVALID_PARAMS"
    core.stop("a");start(core)
    assert core.error("media.search", {**p, "cursor": first["next_cursor"]})["data"]["code"] == "INVALID_PARAMS"
    assert core.shutdown() == 0


@pytest.mark.parametrize("core", ["without-media-search"], indirect=True)
def test_media_search_absent_capability_refuses_before_account_or_native_lookup(core):
    assert not core.initialize()["capabilities"].get("media.search")
    assert core.error("media.search", {"account_id": "missing", "chat_id": "invalid", "kind": "photo",
                                      "limit": 1, "cursor": "invalid"})["data"] == {"code": "NOT_SUPPORTED", "capability": "media.search"}
    assert core.shutdown() == 0


@pytest.mark.parametrize("mode,code", [(14, "NETWORK"), (16, "INTERNAL")])
def test_media_search_failed_or_foreign_wire_response_never_leaks_or_returns_partial_success(core, mode, code):
    core.initialize();start(core, mode=mode)
    before = len(core.all_events)
    error = core.error("media.search", {"account_id": "a", "chat_id": "17", "kind": "photo", "limit": 2})
    assert error["data"]["code"] == code and error["data"].get("outcome") != "unknown"
    assert "synthetic-private-media-search-marker" not in str(error)
    assert len(core.all_events) == before
    assert core.shutdown() == 0


def test_media_search_sdk_cancel_has_no_write_outcome_or_search_events(core):
    core.initialize();start(core, mode=15)
    before = len(core.all_events)
    request = core.send_request("media.search", {"account_id": "a", "chat_id": "17", "kind": "photo", "limit": 2})
    assert core.call("ping") == {}, "the search has reached its held native await"
    core.cancel(request)
    error = core.response(request)["error"]
    assert error["data"]["code"] == "CANCELLED" and error["data"].get("outcome") != "unknown"
    assert len(core.all_events) == before
    assert core.shutdown() == 0


def test_member_reads_project_frozen_roles_cursors_and_actual_basic_roster_without_events(core):
    caps = core.initialize()["capabilities"]
    assert caps["members"] is True and not caps.get("members.search")
    assert caps["members.ban"] is True and caps["members.ban.preview"] is True
    assert caps["members.admin"] is True and caps["members.admin.preview"] is True
    start(core, name="a");start(core, mode=13, name="b")
    p = {"account_id": "a", "chat_id": "-1000000000008", "limit": 2}
    before = len(core.all_events)
    first = core.call("members.list", p)
    assert [item["role"] for item in first["members"]] == ["owner", "member"]
    assert first["total"] == 500 and first["next_cursor"]
    assert all("fixture 1" in item["user"]["display_name"] for item in first["members"])
    second = core.call("members.list", {**p, "cursor": first["next_cursor"]})
    assert [item["user"]["id"] for item in second["members"]] == ["3"] and second["next_cursor"]
    assert core.call("members.list", {**p, "cursor": second["next_cursor"]}) == {"members": [], "total": 500}
    for kind,roles in (("admins", ["owner", "admin"]), ("banned", ["banned"]), ("restricted", ["restricted"]), ("bots", ["member"])):
        page = core.call("members.list", {**p, "filter": kind})
        assert [item["role"] for item in page["members"]] == roles
        if kind in ("banned", "restricted"):
            assert all("joined_at" not in item and "invited_by" not in item for item in page["members"])
    basic = core.call("members.list", {**p, "chat_id": "-8"})
    assert basic["total"] == 3 and basic["next_cursor"]
    end = core.call("members.list", {**p, "chat_id": "-8", "cursor": basic["next_cursor"]})
    assert [item["user"]["id"] for item in end["members"]] == ["3"] and "next_cursor" not in end
    other = core.call("members.list", {**p, "account_id": "b"})
    assert "fixture 13" in other["members"][0]["user"]["display_name"]
    for page in (first, second, basic, other):
        assert all(secret not in str(page) for secret in ("access_hash", "avatar_path", "profile_photo", "admin_rights"))
    for query in ("", "literal"):
        error = core.error("members.list", {**p, "query": query})
        assert error["data"] == {"code": "NOT_SUPPORTED", "capability": "members.search"}
    assert len(core.all_events) == before
    assert core.shutdown() == 0


def test_member_wire_cursor_cannot_cross_filter_account_chat_or_actual_stop_start(core):
    core.initialize();start(core)
    p = {"account_id": "a", "chat_id": "-1000000000008", "limit": 2}
    first = core.call("members.list", p)
    for changed in ({"chat_id": "-8"}, {"filter": "all"}, {"filter": "admins"}):
        assert core.error("members.list", {**p, **changed, "cursor": first["next_cursor"]})["data"]["code"] == "INVALID_PARAMS"
    start(core, name="b")
    assert core.error("members.list", {**p, "account_id": "b", "cursor": first["next_cursor"]})["data"]["code"] == "INVALID_PARAMS"
    core.stop("a");start(core)
    assert core.error("members.list", {**p, "cursor": first["next_cursor"]})["data"]["code"] == "INVALID_PARAMS"
    assert core.shutdown() == 0


@pytest.mark.parametrize("core", ["without-members"], indirect=True)
def test_absent_member_capability_refuses_before_account_or_native_lookup(core):
    assert not core.initialize()["capabilities"].get("members")
    assert core.error("members.list", {"account_id": "missing", "chat_id": "invalid", "limit": 2})["data"] == {
        "code": "NOT_SUPPORTED", "capability": "members"}
    assert core.shutdown() == 0


@pytest.mark.parametrize("mode,chat,code", [(20, "-8", "FORBIDDEN"), (21, "-1000000000008", "FORBIDDEN"),
                                           (23, "-1000000000008", "NOT_SUPPORTED")])
def test_inaccessible_or_non_user_member_wire_records_are_errors_not_empty_success(core, mode, chat, code):
    core.initialize();start(core, mode=mode)
    before = len(core.all_events)
    error = core.error("members.list", {"account_id": "a", "chat_id": chat, "limit": 2})
    assert error["data"]["code"] == code and error["data"].get("outcome") != "unknown"
    assert len(core.all_events) == before
    assert core.shutdown() == 0


def test_member_read_sdk_cancellation_has_no_unknown_write_outcome_or_events(core):
    core.initialize();start(core, mode=22)
    before = len(core.all_events)
    request = core.send_request("members.list", {"account_id": "a", "chat_id": "-1000000000008", "limit": 2})
    assert core.call("ping") == {}
    core.cancel(request)
    assert core.response(request)["error"]["data"] == {"code": "CANCELLED"}
    assert len(core.all_events) == before
    assert core.shutdown() == 0


def test_topics_list_schema_native_order_short_continuation_no_complete_or_upsert(core):
    assert core.initialize()["capabilities"]["topics"] is True
    start(core); start(core, mode=13, name="b")
    p = {"account_id":"a", "chat_id":"-1000000000008", "limit":2}
    before = len(core.all_events)
    first = core.call("topics.list", p)
    assert [item["id"] for item in first["topics"]] == ["50", "1"]
    assert first["topics"][0]["pinned"] is True and first["topics"][1]["is_general"] is True
    assert all(item["chat_id"] == p["chat_id"] and item["unread_count"] == 0 for item in first["topics"])
    assert "complete" not in first and all("read_inbox_max_id" not in item for item in first["topics"])
    second = core.call("topics.list", {**p, "cursor":first["next_cursor"]})
    assert [item["id"] for item in second["topics"]] == ["60"] and second["next_cursor"]
    assert core.call("topics.list", {**p, "cursor":second["next_cursor"]}) == {"topics":[]}
    assert len(core.all_events) == before, "topic pages emit no topic/message/upsert/complete/read/write event"
    other = core.call("topics.list", {**p, "account_id":"b"})
    assert "fixture 13" in other["topics"][0]["title"]
    assert core.error("topics.list", {**p, "account_id":"b", "cursor":first["next_cursor"]})["data"]["code"] == "INVALID_PARAMS"
    core.stop("a"); start(core)
    assert core.error("topics.list", {**p, "cursor":first["next_cursor"]})["data"]["code"] == "INVALID_PARAMS"
    assert core.shutdown() == 0


@pytest.mark.parametrize("core", ["without-topics"], indirect=True)
def test_missing_topics_capability_refuses_before_account_or_native_lookup(core):
    assert not core.initialize()["capabilities"].get("topics")
    error = core.error("topics.list", {"account_id":"missing", "chat_id":"invalid"})
    assert error["data"] == {"code":"NOT_SUPPORTED", "capability":"topics"}
    assert core.shutdown() == 0


@pytest.mark.parametrize("mode,code", [(17,"FORBIDDEN"),(18,"NETWORK"),(19,"INTERNAL"),(21,"INTERNAL")])
def test_topics_list_permission_transport_and_partial_foreign_pages_never_return_success(core, mode, code):
    core.initialize(); start(core, mode=mode)
    before = len(core.all_events)
    error = core.error("topics.list", {"account_id":"a", "chat_id":"-1000000000008"})
    assert error["data"]["code"] == code and error["data"].get("outcome") != "unknown"
    assert "synthetic-private" not in str(error)
    assert len(core.all_events) == before
    assert core.shutdown() == 0


def test_topics_list_sdk_cancel_has_no_write_outcome_or_partial_events(core):
    core.initialize(); start(core, mode=20)
    before = len(core.all_events)
    request = core.send_request("topics.list", {"account_id":"a", "chat_id":"-1000000000008"})
    assert core.call("ping") == {}
    core.cancel(request)
    error = core.response(request)["error"]
    assert error["data"]["code"] == "CANCELLED" and error["data"].get("outcome") != "unknown"
    assert len(core.all_events) == before
    assert core.shutdown() == 0


def test_topic_management_actual_sdk_schema_create_edit_close_pin_and_general_hide(core):
    caps = core.initialize()["capabilities"]
    assert caps["topics.manage"] is True and caps["topics.pin"] is True and caps["topics"] is True
    start(core,mode=31)
    p = {"account_id":"a","chat_id":"-1000000000008"}
    before = len(core.all_events)
    created = core.call("topics.create",{**p,"title":"Literal <new> 😀","icon_color":0x6FB9F0})["topic"]
    assert created["id"] == "500" and created["title"] == "Literal <new> 😀" and created["chat_id"] == p["chat_id"]
    assert (created["unread_count"],created["unread_mentions"],created["unread_reactions"]) == (7,2,1)
    assert all(created[name] is False for name in ("is_general","closed","hidden","pinned"))
    assert len(core.all_events) == before and "draft" not in created and "ext" not in created
    for method,change in [("topics.edit",{"title":"Renamed <literal> 😀"}),
                           ("topics.edit",{"closed":True}),("topics.edit",{"closed":False}),
                           ("topics.pin",{"pinned":True}),("topics.pin",{"pinned":False})]:
        assert core.call(method,{**p,"topic_id":"500",**change}) == {}
        event = core.all_events[-1]
        assert event["method"] == "topics.upsert" and "id" in event
        assert event["params"]["complete"] is False and event["params"]["topics"][0]["id"] == "500"
        assert all(event["params"]["topics"][0][field] == desired for field,desired in change.items())
        assert "draft" not in event["params"]["topics"][0] and "ext" not in event["params"]["topics"][0]
    for hidden in (True,False):
        assert core.call("topics.edit",{**p,"topic_id":"1","hidden":hidden}) == {}
        assert core.all_events[-1]["params"]["topics"][0]["hidden"] is hidden
    other = core.call("topics.create",{**p,"title":"Literal <new> 😀","icon_color":0x6FB9F0})["topic"]
    assert other["id"] == "501", "a fresh explicit create is not title-based deduplication"
    assert core.shutdown() == 0


@pytest.mark.parametrize("acknowledgement", [{},{"future":"extension"},{"accepted":False},False,None,[]])
def test_topic_noop_empty_attests_the_actual_validated_sdk_ack_even_without_a_cache_change(core,acknowledgement):
    core.initialize();start(core,mode=31);core.auto_answer = False
    request = core.send_request("topics.edit",{"account_id":"a","chat_id":"-1000000000008","topic_id":"50","title":"Before"})
    event = core.request("topics.upsert")
    assert event["params"]["topics"][0]["title"] == "Before" and event["params"]["complete"] is False
    # FakeCore.answer intentionally defaults falsey results to{}. Send the real
    # NDJSON shape so SDK validation, semaphore and native attestation are tested.
    core.send({"jsonrpc":"2.0","id":event["id"],"result":acknowledgement})
    result = core.response(request)
    # Frozen Empty accepts object extensions; their unknown fields do not
    # acquire negative-ACK semantics. Actual RPC errors remain rejection.
    if isinstance(acknowledgement,dict):
        assert result["result"] == {}
    else:
        assert result["error"]["data"]["reason"] == "outcome_unknown"
        assert result["error"]["data"]["retry_safe"] is False
    core.auto_answer = True
    assert core.call("topics.pin",{"account_id":"a","chat_id":"-1000000000008","topic_id":"50","pinned":False}) == {}
    assert core.shutdown() == 0


def test_topic_noop_rejected_or_lost_ack_is_never_an_empty_success(core):
    core.initialize();start(core,mode=31);core.auto_answer = False
    params = {"account_id":"a","chat_id":"-1000000000008","topic_id":"50","title":"Before"}
    for cancel in (False,True):
        request = core.send_request("topics.edit",params)
        event = core.request("topics.upsert")
        if cancel:
            core.cancel(request)
        else:
            core.answer(event,error={"code":-32007,"message":"Synthetic timeout","data":{"code":"TIMEOUT"}})
        error = core.response(request)["error"]["data"]
        assert error["reason"] == "outcome_unknown" and error["retry_safe"] is False
        if cancel:
            # Its owned worker remains held in the actual metadata ACK after
            # caller cancellation; settle it before another action/shutdown.
            core.answer(event)
            core.call("ping")
    core.auto_answer = True
    assert core.shutdown() == 0


def test_unidentified_created_topic_is_unknown_without_automatic_retry_or_fabricated_result(core):
    core.initialize();start(core,mode=32)
    p = {"account_id":"a","chat_id":"-1000000000008"}
    error = core.error("topics.create",{**p,"title":"Created but unidentified","icon_color":0x6FB9F0})["data"]
    assert error["reason"] == "outcome_unknown" and error["retry_safe"] is False
    actual = core.call("topics.list",p)["topics"]
    assert [value["id"] for value in actual if value["title"] == "Created but unidentified"] == ["500"]
    assert not [event for event in core.all_events if event["method"] in ("topics.upsert","message.edited","messages.upsert")
                and event["params"].get("chat_id") == p["chat_id"]]
    assert core.shutdown() == 0


@pytest.mark.parametrize("core", ["without-topic-management"],indirect=True)
def test_missing_exact_management_capabilities_reject_before_account_or_native_lookup(core):
    caps = core.initialize()["capabilities"]
    assert caps["topics"] is True and not caps.get("topics.manage") and not caps.get("topics.pin")
    for method,params,cap in [("topics.create",{"title":"New"},"topics.manage"),
        ("topics.edit",{"topic_id":"50","title":"New"},"topics.manage"),
        ("topics.pin",{"topic_id":"50","pinned":True},"topics.pin")]:
        error = core.error(method,{"account_id":"missing","chat_id":"invalid",**params})["data"]
        assert error == {"code":"NOT_SUPPORTED","capability":cap}
    assert core.shutdown() == 0


def test_user_lists_actual_sdk_schema_common_prefix_block_cursor_set_confirmed_and_no_events(core):
    caps=core.initialize()["capabilities"];assert caps["common_chats"] is True and caps["blocked"] is True
    start(core,mode=40);start(core,mode=40,name="b")
    before=len(core.all_events)
    common=core.call("contacts.common_chats",{"account_id":"a","user_id":"9007199254740993","limit":1})
    assert common=={"conversations":[{"id":"-7","kind":"group","title":"Literal <common> 😀"}]}
    p={"account_id":"a","limit":2}
    first=core.call("blocked.list",p);assert [row["id"] for row in first["contacts"]]==["17","18"] and first["next_cursor"]
    second=core.call("blocked.list",{**p,"cursor":first["next_cursor"]})
    assert [row["id"] for row in second["contacts"]]==["19",str(2**40)] and second["next_cursor"]
    assert core.call("blocked.list",{**p,"cursor":second["next_cursor"]})=={"contacts":[]}
    assert core.error("blocked.list",{**p,"account_id":"b","cursor":first["next_cursor"]})["data"]["code"]=="INVALID_PARAMS"
    for value in (True,True,False,False):
        assert core.call("blocked.set",{"account_id":"a","user_id":"20","blocked":value})=={}
        assert core.call("contacts.info",{"account_id":"a","user_id":"20"})["profile"]["is_blocked"] is value
    assert core.error("blocked.list",{**p,"cursor":first["next_cursor"]})["data"]["code"]=="INVALID_PARAMS"
    assert len(core.all_events)==before,"reads/setters do not synthesize contacts/conversations/profile/cache ACKs"
    def metadata_keys(value):
        if isinstance(value, dict):
            return set(value).union(*(metadata_keys(item) for item in value.values()))
        if isinstance(value, list):
            return set().union(*(metadata_keys(item) for item in value))
        return set()
    # Check actual metadata keys, not substrings of legitimate next_cursor or names.
    assert {"access_hash","avatar_path","profile_photo","ext"}.isdisjoint(metadata_keys(first))
    assert core.shutdown() == 0


@pytest.mark.parametrize("mode,method,params,code,unknown",[
    (41,"blocked.set",{"user_id":"20","blocked":True},"NETWORK",True),
    (42,"blocked.list",{"limit":2},"NOT_SUPPORTED",False),
    (43,"blocked.set",{"user_id":"20","blocked":True},"FORBIDDEN",False),
    (40,"blocked.set",{"user_id":"100","blocked":True},"INVALID_PARAMS",False),
])
def test_user_list_wire_unknown_mutation_and_unrepresentable_peer_never_fake_success(core,mode,method,params,code,unknown):
    core.initialize();start(core,mode=mode);before=len(core.all_events)
    error=core.error(method,{"account_id":"a",**params})["data"]
    assert error["code"]==code and (error.get("reason")=="outcome_unknown") is unknown
    if unknown:
        assert error["retry_safe"] is False
        assert core.call("contacts.info",{"account_id":"a","user_id":"20"})["profile"]["is_blocked"] is True
    assert len(core.all_events)==before
    assert core.shutdown() == 0


def test_user_list_wire_stop_drains_cancelled_native_read_and_invalidates_same_client_run_cursor(core):
    core.initialize();start(core,mode=40)
    p={"account_id":"a","limit":2};token=core.call("blocked.list",p)["next_cursor"]
    core.stop("a");start(core,mode=44)
    assert core.error("blocked.list",{**p,"cursor":token})["data"]["code"]=="INVALID_PARAMS"
    request=core.send_request("blocked.list",p);assert core.call("ping")=={}
    core.cancel(request);error=core.response(request)["error"]["data"]
    assert error=={"code":"CANCELLED"}
    core.stop("a")  # Actual held transport settles only on its original disconnect.
    assert core.shutdown() == 0


@pytest.mark.parametrize("core",["without-user-lists"],indirect=True)
def test_exact_user_list_caps_gate_before_account_identity_or_native_lookup(core):
    caps=core.initialize()["capabilities"];assert not caps.get("common_chats") and not caps.get("blocked")
    for method,params,cap in [("contacts.common_chats",{"user_id":"invalid"},"common_chats"),
        ("blocked.list",{},"blocked"),("blocked.set",{"user_id":"invalid","blocked":True},"blocked")]:
        assert core.error(method,{"account_id":"missing",**params})["data"]=={"code":"NOT_SUPPORTED","capability":cap}
    assert core.shutdown() == 0


@pytest.mark.parametrize("core",["fixed-contact-clock"],indirect=True)
def test_contact_lookup_and_bounded_edit_actual_sdk_wire_preserve_literals_and_have_no_cache_events(core):
    caps=core.initialize()["capabilities"]
    assert all(caps[key] is True for key in ("lookup.username","lookup.phone","contacts.edit"))
    start(core,mode=50);before=len(core.all_events)
    assert core.call("contacts.list",{"account_id":"a"})=={"contacts":[]}
    alias=core.call("lookup.username",{"account_id":"a","username":"@alias"})
    assert alias["contact"]["id"]=="17" and alias["contact"]["username"]=="primary" and "conversation" not in alias
    public=core.call("lookup.username",{"account_id":"a","username":"mutual"})["conversation"]
    assert public["id"]=="-1000000000008" and public["title"]=="Literal <public> 😀" and public["is_forum"] is True
    assert not any(field in public for field in ("archived","unread_count","pinned","draft","can_post"))
    assert core.call("lookup.phone",{"account_id":"a","phone":"+19995550000"})["contact"]["id"]=="17"
    cooldown=core.error("lookup.phone",{"account_id":"a","phone":"+19995551111"})["data"]
    assert cooldown["code"]=="FLOOD_WAIT" and cooldown["seconds"]==3
    p={"account_id":"a","user_id":"17"}
    assert core.call("contacts.set",{**p,"add":True,"first_name":" Literal <local name> 😀 "})=={}
    profile=core.call("contacts.info",p)["profile"]
    assert profile["is_contact"] is True and profile["first_name"]==" Literal <local name> 😀 " and profile["last_name"]=="Name"
    assert core.call("contacts.set",{**p,"add":True,"last_name":"Preserved rest"})=={}
    profile=core.call("contacts.info",p)["profile"]
    assert profile["first_name"]==" Literal <local name> 😀 " and profile["last_name"]=="Preserved rest" and profile["phone"]=="19995550000"
    assert core.call("contacts.set",{**p,"add":False})=={} and core.call("contacts.info",p)["profile"]["is_contact"] is False
    assert core.call("contacts.list",{"account_id":"a"})=={"contacts":[]}
    assert len(core.all_events)==before,"lookup/edit do not invent contact/conversation ACK or native-state receipts"
    assert all(secret not in str(alias) for secret in ("access_hash","avatar_path","ext","profile_photo"))
    core.stop("a");start(core,mode=50)
    # The SDK created a NEW Account object, but the plugin still owns its prior
    # negative rate evidence. A deterministic fixture clock excludes wall time.
    assert core.error("lookup.phone",{"account_id":"a","phone":"+19995550000"})["data"]["seconds"]==3
    assert core.shutdown() == 0


@pytest.mark.parametrize("core",["fixed-contact-clock"],indirect=True)
@pytest.mark.parametrize("mode",[51,52])
def test_phone_lookup_private_or_undiscoverable_never_imports_a_contact_or_fabricates_input_phone(core,mode):
    core.initialize();start(core,mode=mode);before=len(core.all_events)
    result=core.call("lookup.phone",{"account_id":"a","phone":"+19995559999"})
    if mode==51:assert result["contact"]["id"]=="17" and "phone" not in result["contact"]
    else:
        assert result=={}
        assert core.call("lookup.username",{"account_id":"a","username":"unoccupied"})=={}
    assert len(core.all_events)==before and core.call("contacts.info",{"account_id":"a","user_id":"17"})["profile"]["is_contact"] is False
    assert core.shutdown() == 0


@pytest.mark.parametrize("mode,code,unknown",[(53,"FORBIDDEN",False),(54,"NETWORK",True),(56,"NOT_SUPPORTED",False)])
def test_contact_set_actual_wire_refusal_unknown_ack_and_unknown_existing_field_are_honest(core,mode,code,unknown):
    core.initialize();start(core,mode=mode);before=len(core.all_events)
    error=core.error("contacts.set",{"account_id":"a","user_id":"17","add":True,"first_name":"Changed"})["data"]
    assert error["code"]==code and (error.get("reason")=="outcome_unknown") is unknown
    if unknown:
        assert error["retry_safe"] is False
        assert core.call("contacts.info",{"account_id":"a","user_id":"17"})["profile"]["is_contact"] is True
    assert len(core.all_events)==before and core.shutdown()==0


def test_contact_lookup_native_read_cancellation_settles_on_original_disconnect_and_stop_drains(core):
    core.initialize();start(core,mode=55);before=len(core.all_events)
    request=core.send_request("lookup.phone",{"account_id":"a","phone":"+19995550000"});assert core.call("ping")=={}
    core.cancel(request);assert core.response(request)["error"]["data"]=={"code":"CANCELLED"}
    core.stop("a");assert len([event for event in core.all_events[before:] if event["method"]!="status"])==0
    assert core.shutdown()==0


@pytest.mark.parametrize("core",["without-contact-edit"],indirect=True)
def test_contact_lookup_edit_capabilities_gate_before_account_or_native_input_lookup(core):
    caps=core.initialize()["capabilities"]
    for method,params,cap in [("lookup.username",{"username":"alias"},"lookup.username"),
        ("lookup.phone",{"phone":"invalid"},"lookup.phone"),("contacts.set",{"user_id":"invalid","add":True},"contacts.edit")]:
        assert not caps.get(cap)
        assert core.error(method,{"account_id":"missing",**params})["data"]=={"code":"NOT_SUPPORTED","capability":cap}
    assert core.shutdown()==0


def test_round_video_requires_an_original_sender_on_the_registered_wire(core, tmp_path):
    assert core.initialize()["capabilities"]["send.video_note"] is True
    start(core)
    fixture = Path(__file__).resolve().parents[3] / "sdk/python/tests/fixtures/webkitgtk-round-video.mp4"
    source = tmp_path / "round.mp4"
    source.write_bytes(fixture.read_bytes())
    intent = {"account_id": "a", "chat_id": "17", "path": str(source), "kind": "video_note",
              "mime": "video/mp4", "duration": 1}
    assert core.error("messages.send_file", intent)["data"] == {"code": "UNAVAILABLE"}
    assert core.shutdown() == 0
