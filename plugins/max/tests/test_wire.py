import json
import time

import pytest

from max_plugin.state import PrivateState

A = {"account_id": "max"}


def sign_in(core, account="max", mode="phone_code"):
    a = {"account_id": account}
    core.call("auth.begin", {**a, "method": mode})
    kinds = ["phone", "code", "password"] if mode == "phone_code" else ["qr", "password"]
    for kind in kinds:
        step = core.event("auth.step", account_id=account)["step"]
        assert step["kind"] == kind
        if kind != "qr":
            core.call("auth.submit", {**a, "flow": "sign_in", "step_id": step["step_id"],
                                       "value": "synthetic"})
    core.event("status", account_id=account, state="connected")
    core.event("auth.step", lambda p: p["step"]["kind"] == "done", account_id=account)


def test_global_ghost_preference_does_not_prevent_max_account_start(core_factory):
    core = core_factory()
    core.start(ghost=True)
    assert "ghost_mode" not in core.capabilities
    core.event("status", state="auth_required")
    sign_in(core)
    core.stop()


@pytest.mark.parametrize("auto_answer", [True, False])
def test_max_read_receipt_waits_for_exact_inbox_delivery(core_factory, auto_answer):
    core = core_factory()
    core.start()
    sign_in(core)
    core.auto_answer = auto_answer
    params = {**A, "chat_id": "10", "max_message_id": "20"}
    rid = core.send_request("read.send_receipt", params)
    expected = {**params, "unread_count": 2}
    assert core.event("read.inbox") == expected
    if not auto_answer:
        echo = core.request("read.inbox")
        assert echo["params"] == expected
        assert core.call("ping") == {}
        assert all(json.loads(frame).get("id") != rid for frame in core.raw)
        core.answer(echo)
    assert core.response(rid)["result"] == {}
    core.auto_answer = True
    core.stop()


def test_live_max_typing_uses_exact_chat_and_never_replays_startup_activity(core_factory):
    from datetime import UTC, datetime, timedelta

    core = core_factory("typing-events")
    core.start()
    sign_in(core)
    assert not [event for event in core.all_events if event["method"] == "presence"]
    before = datetime.now(UTC)
    core.call("messages.fetch_recent", {**A, "chat_id": "10", "limit": 1})
    incoming = core.event("presence")
    expires = datetime.fromisoformat(incoming.pop("expires_at"))
    assert incoming == {"account_id": "max", "user_id": "2", "chat_id": "10", "action": "typing", "live": True}
    assert before + timedelta(seconds=5) < expires <= datetime.now(UTC) + timedelta(seconds=6)
    assert len([event for event in core.all_events if event["method"] == "presence"]) == 1
    core.stop()


def reviewed_leave_params(core):
    scope = {**A, "chat_id": "-10"}
    read_id = core.send_request("chats.get", scope)
    conversation = core.response(read_id)["result"]["conversation"]
    assert conversation["title"] == "Reviewed MAX group"
    assert "telegram" not in conversation["ext"]
    metadata = conversation["ext"]["max"]["chat_leave"]
    assert metadata == {"version": 1, "can_leave": True, "kind": "basicGroup",
                        "peer_label": "Reviewed MAX group", "proof_id": metadata["proof_id"],
                        "read_id": read_id}
    return {**scope, "delete": False,
            "review": {"proof_id": metadata["proof_id"], "read_id": read_id}}


@pytest.mark.parametrize("scenario", ["normal", "leave-changed", "leave-unconfirmed"])
def test_reviewed_max_leave_validates_original_membership_and_final_departure(core_factory, tmp_path, scenario):
    core = core_factory(scenario)
    core.initialize(api_version="1.17.0")
    assert core.capabilities["chat.leave"] == {"review_profile": 2, "delete": False,
                                             "kinds": ["basicGroup", "broadcast"]}
    core.start()
    sign_in(core)
    assert core.error("chats.leave", {**A, "chat_id": "-10"})["data"]["code"] == "UNAVAILABLE"
    params = reviewed_leave_params(core)
    if scenario == "normal":
        assert core.call("chats.leave", params) == {"chat_leave": {"version": 1, **params["review"]}}
    elif scenario == "leave-changed":
        assert core.error("chats.leave", params)["data"]["code"] == "UNAVAILABLE"
    else:
        assert core.error("chats.leave", params)["data"] == {"code": "NETWORK", "outcome": "unknown",
                                                          "retry_safe": False}
    assert core.error("chats.leave", params)["data"]["code"] == "UNAVAILABLE"
    identity = tmp_path / "accounts" / "max" / "state" / "identity.json"
    observed = json.loads(identity.read_text(encoding="utf-8"))
    assert observed.get("leave_writes", 0) == int(scenario != "leave-changed")
    assert observed["leave_reads"] == (2 if scenario == "leave-changed" else 3)


def test_max_reviewed_leave_loses_authority_at_next_account_admission(core_factory):
    core = core_factory()
    core.initialize(api_version="1.17.0")
    core.start()
    sign_in(core)
    first = reviewed_leave_params(core)
    core.call("profile.get", A)
    assert core.error("chats.leave", first)["data"]["code"] == "UNAVAILABLE"
    second = reviewed_leave_params(core)
    assert core.call("ping") == {}
    assert core.call("chats.leave", second) == {"chat_leave": {"version": 1, **second["review"]}}


@pytest.mark.parametrize("scenario", ["create-active", "create-changed", "create-ack-mismatch",
                                      "create-read-mismatch"])
def test_reviewed_max_creation_requires_original_contact_and_exact_membership(core_factory, tmp_path, scenario):
    core = core_factory(scenario)
    core.initialize(api_version="1.18.0")
    assert core.capabilities["group.create"] == {"kinds": ["group"], "review_profile": 2}
    assert core.capabilities["group.create.preview"] is True
    assert "contacts.list" not in core.capabilities
    core.start()
    sign_in(core)
    title = "Reviewed MAX group"
    params = {**A, "title": title, "kind": "group", "user_ids": ["2"]}
    assert core.error("group.create", params)["data"]["code"] == "UNAVAILABLE"
    preview = core.send_request("group.preview_create", {**A, "title": title, "user_id": "2"})
    assert core.response(preview)["result"] == {"title": title, "user_id": "2", "user_label": "Peer",
                                               "kind": "basicGroup", "can_create": True, "auto_delete_seconds": 0}
    final = {**params, "x-max-create-review-id": preview}
    if scenario == "create-changed":
        assert core.error("group.create", final)["data"]["code"] == "UNAVAILABLE"
    elif scenario == "create-ack-mismatch":
        assert core.error("group.create", final)["data"] == {"code": "NETWORK", "outcome": "unknown",
                                                            "retry_safe": False}
    else:
        assert core.call("group.create", final) == {"chat_id": "-10"}
        request = {**A, "chat_id": "-10", "x-max-created-group-member": "2"}
        if scenario == "create-active":
            result = core.call("chats.get", request)["conversation"]
            assert result["ext"]["max"]["group_create_members"] == ["1", "2"]
            assert result["title"] == title and result["kind"] == "group" and result["member_count"] == 2
        else:
            assert core.error("chats.get", request)["data"]["code"] != "NETWORK"
    assert core.error("group.create", final)["data"]["code"] == "UNAVAILABLE"
    observed = json.loads((tmp_path / "accounts/max/state/identity.json").read_text(encoding="utf-8"))
    assert observed["create_reads"] == 2
    assert observed.get("create_writes", 0) == int(scenario != "create-changed")
    assert observed.get("create_gets", 0) == int(scenario in {"create-active", "create-read-mismatch"})


def test_reviewed_max_creation_rejects_duplicate_original_id_and_consumes_review(core_factory, tmp_path):
    core = core_factory("create-active")
    core.initialize(api_version="1.18.0")
    core.start()
    sign_in(core)
    title = "Reviewed MAX group"
    preview = core.send_request("group.preview_create", {**A, "title": title, "user_id": "2"})
    assert core.response(preview)["result"]["can_create"] is True
    final = {**A, "kind": "group", "title": title, "user_ids": ["2"], "x-max-create-review-id": preview}
    envelope = json.dumps({"jsonrpc": "2.0", "id": 1001, "method": "group.create", "params": final})
    marker = f'"x-max-create-review-id": {preview}'
    core.send((envelope.replace(marker, f"{marker}, {marker}") + "\n").encode())
    assert core.response(1001)["error"]["data"]["code"] == "UNAVAILABLE"
    assert core.error("group.create", final)["data"]["code"] == "UNAVAILABLE"
    observed = json.loads((tmp_path / "accounts/max/state/identity.json").read_text(encoding="utf-8"))
    assert observed["create_reads"] == 1
    assert "create_writes" not in observed


@pytest.mark.parametrize("scenario", ["join-active", "join-pending", "join-changed", "join-foreign"])
def test_max_reviewed_join_preserves_native_target_and_approval_status(core_factory, tmp_path, scenario):
    core = core_factory(scenario)
    core.initialize(api_version="1.17.0")
    assert core.capabilities["group.join_by_link"] == {"review_profile": 2}
    assert core.capabilities["group.join_by_link.preview"] is True
    core.start()
    sign_in(core)
    params = {**A, "link": "https://max.ru/join/Synthetic"}
    assert core.error("group.join_by_link", params)["data"]["code"] == "UNAVAILABLE"
    assert core.call("group.preview_join_by_link", params) == {
        "chat_id": "-10", "title": "Reviewed MAX channel", "about": "Observed preview text",
        "kind": "broadcast", "state": "eligible", "can_join": True,
    }
    if scenario == "join-changed":
        assert core.error("group.join_by_link", params)["data"]["code"] == "UNAVAILABLE"
    elif scenario == "join-foreign":
        assert core.error("group.join_by_link", params)["data"] == {"code": "NETWORK", "outcome": "unknown",
                                                                   "retry_safe": False}
    else:
        assert core.call("group.join_by_link", params) == {"chat_id": "-10", "pending": scenario == "join-pending"}
    assert core.error("group.join_by_link", params)["data"]["code"] == "UNAVAILABLE"
    if scenario == "join-active":
        target = core.call("chats.get", {**A, "chat_id": "-10"})["conversation"]
        assert target["ext"]["max"]["group_join_member"] == "1"
    identity = tmp_path / "accounts" / "max" / "state" / "identity.json"
    observed = json.loads(identity.read_text(encoding="utf-8"))
    assert observed.get("join_writes", 0) == int(scenario != "join-changed")
    assert observed["join_reads"] == 2


def test_auth_order_accounts_events_send_and_pagination(core_factory, tmp_path):
    core = core_factory()
    core.initialize(api_version="1.16.0")
    core.start()
    assert core.capabilities == {"auth.interactive": True, "delete": True, "delete.for_me": True,
                                 "edit": True, "send.entities": {"types": []}, "profile": True, "contacts.info": True,
                                 "messages.get": True, "media.download": True, "avatars": True, "send.as_file": True,
                                 "send.file": {"max_bytes": 2 * 1024**3, "mp4_video": True, "source_release": "on_success"},
                                 "read_receipts": True, "profile.edit": True, "profile.photos": True, "privacy": True,
                                 "lookup.phone": True, "contacts.edit": True,
                                 "chat.get": True, "chat.flags": True, "chat.mute": True, "folders": True, "folders.matching": True,
                                 "folders.manage": True, "folders.edit": True, "folders.rules": True,
                                 "group.edit": True,
                                 "group.permissions": {"keys": ["invite_users", "pin_messages", "change_info"]},
                                 "group.create": {"kinds": ["group"]}, "group.join_by_link": True,
                                 "group.invite_link": True, "chat.leave": True, "members": True,
                                 "members.search": True, "forward": True, "pin": True, "unpin": True, "pins.list": True,
                                 "reactions.set": {"max": 1}, "polls.vote": True, "polls.close": True,
                                 "polls.create": {"quiz": False, "multiple": True, "anonymous": True, "max_options": 10}}
    core.event("status", state="auth_required")
    frames = [json.loads(line) for line in core.raw]
    start_reply = next(i for i, frame in enumerate(frames) if "result" in frame and frame["result"] == {})
    first_status = next(i for i, frame in enumerate(frames) if frame.get("method") == "status")
    assert first_status > start_reply
    assert core.call("ping") == {}
    sign_in(core)
    core.event("contacts.upsert")
    core.event("conversations.upsert")
    assert core.event("messages.upsert")["live"] is False
    assert core.error("auth.begin", {**A, "method": "phone_code"})["data"]["code"] == "INVALID_PARAMS"
    assert core.call("auth.cancel", {**A, "flow": "sign_in"}) == {}
    sent = core.call("messages.send", {**A, "chat_id": "10", "text": "**literal**", "entities": [], "client_id": "send-1"})
    assert sent["message"]["text"] == "**literal**"
    assert sent["message"]["ext"]["max"] == {
        "message_type": "USER", "has_attachments": False, "client_id": "send-1"}
    emitted = core.event("messages.upsert", lambda p: p["messages"][0]["id"] == sent["message"]["id"])
    assert emitted["messages"][0] == sent["message"]
    assert emitted["live"] is False
    replay = core.call("messages.send", {**A, "chat_id": "10", "text": "**literal**", "client_id": "send-1"})
    assert replay == sent
    err = core.error("messages.send", {**A, "chat_id": "10", "text": "different", "client_id": "send-1"})
    assert err["data"]["code"] == "INVALID_PARAMS"
    for optional in ({"silent": False}, {"entities": [{"type": "bold", "offset": 0, "length": 1}]}, {"topic_id": "1"}, {"no_webpage": False}):
        assert core.error("messages.send", {**A, "chat_id": "10", "text": "x", **optional})["data"]["code"] == "NOT_SUPPORTED"
    core.call("messages.send", {**A, "chat_id": "10", "text": "live"})
    assert core.event("messages.upsert", lambda p: p["messages"][0]["id"] == "200")["live"] is True
    core.event("messages.deleted", chat_id="10")
    core.event("conversations.upsert", lambda p: p["conversations"][0].get("title") == "Updated")
    page = core.call("messages.fetch_recent", {**A, "chat_id": "10", "limit": 3})
    assert [m["id"] for m in page["messages"]] == ["22", "21", "20"]
    assert core.error("messages.fetch_recent", {**A, "chat_id": "10", "limit": 3,
                                                "cursor": page["next_cursor"]})["data"]["code"] == "NOT_SUPPORTED"
    assert core.error("messages.fetch_recent", {**A, "chat_id": "99", "limit": 3,
                                                "cursor": page["next_cursor"]})["data"]["code"] == "INVALID_PARAMS"
    empty = core.call("messages.fetch_recent", {**A, "chat_id": "99", "limit": 3})
    assert empty["messages"] == [] and empty["next_cursor"]
    assert core.error("history.fill_gap", {**A, "chat_id": "10", "after_message_id": "1", "limit": 3})["data"]["code"] == "NOT_SUPPORTED"
    core.start("max#2")
    core.event("status", account_id="max#2", state="auth_required")
    sign_in(core, "max#2", "qr")
    first = json.loads((tmp_path / "accounts/max/state/identity.json").read_text())
    second = json.loads((tmp_path / "accounts/max_2/state/identity.json").read_text())
    assert first["device_id"] != second["device_id"]
    assert core.error("messages.fetch_recent", {"account_id": "max#2", "chat_id": "10", "limit": 3,
                                                "cursor": page["next_cursor"]})["data"]["code"] == "INVALID_PARAMS"
    core.stop()
    assert core.error("messages.send", {**A, "chat_id": "10", "text": "x"})["data"]["code"] == "UNKNOWN_ACCOUNT"
    assert core.shutdown() == 0


def test_unknown_send_survives_process_restart_without_retry(core_factory, tmp_path):
    core = core_factory()
    core.start()
    core.event("status", state="auth_required")
    sign_in(core)
    confirmed = {**A, "chat_id": "10", "text": "confirmed", "client_id": "confirmed-once"}
    sent = core.call("messages.send", confirmed)
    params = {**A, "chat_id": "10", "text": "uncertain", "client_id": "never-retry"}
    error = core.error("messages.send", params)
    assert error["data"]["outcome"] == "unknown" and error["data"]["retry_safe"] is False
    assert core.shutdown() == 0
    again = core_factory()
    again.start()
    again.event("status", state="connected")
    assert again.error("messages.send", params)["data"]["outcome"] == "unknown"
    assert again.call("messages.send", confirmed) == sent
    replay_event = again.event("messages.upsert", lambda p: p["messages"][0]["id"] == sent["message"]["id"])
    assert replay_event["messages"][0] == sent["message"]
    assert replay_event["messages"][0]["ext"]["max"]["client_id"] == "confirmed-once"
    state = json.loads((tmp_path / "accounts/max/state/identity.json").read_text())
    assert state["send_count"] == 2
    assert "synthetic-private-token-do-not-log" not in core.stderr_text + again.stderr_text
    assert again.shutdown() == 0


@pytest.mark.parametrize("relation", ["valid", "missing", "wrong-id", "foreign-chat", "malformed-time"])
def test_confirmed_reply_journal_requires_observed_relation_before_reuse(core_factory, tmp_path, relation):
    core = core_factory()
    core.start()
    core.event("status", state="auth_required")
    sign_in(core)
    params = {**A, "chat_id": "10", "text": "literal", "client_id": "reply-once", "reply_to": {"message_id": "19"}}
    sent = core.call("messages.send", params)
    assert sent["message"]["reply_to"] == {"message_id": "19", "chat_id": "10"}
    assert core.shutdown() == 0
    path = tmp_path / "accounts/max/state/sends.json"
    journal = json.loads(path.read_text())
    entry = next(iter(journal.values()))
    if relation == "missing": entry["message"].pop("reply_to")
    elif relation == "wrong-id": entry["message"]["reply_to"]["message_id"] = "18"
    elif relation == "foreign-chat": entry["message"]["reply_to"]["chat_id"] = "99"
    elif relation == "malformed-time": entry["message"]["sent_at"] = "999999999999999999999-01-01T00:00:00Z"
    path.write_text(json.dumps(journal))
    again = core_factory()
    again.start()
    again.event("status", state="connected")
    if relation == "valid":
        assert again.call("messages.send", params) == sent
    else:
        assert again.error("messages.send", params)["data"] == {"code": "NETWORK", "outcome": "unknown", "retry_safe": False}
        assert not any(message.get("ext", {}).get("max", {}).get("client_id") == "reply-once"
                       for event in again.all_events if event["method"] == "messages.upsert"
                       for message in event["params"]["messages"])
    identity = json.loads((tmp_path / "accounts/max/state/identity.json").read_text())
    assert identity["send_count"] == 1
    assert again.shutdown() == 0


@pytest.mark.parametrize("scenario", ["reply-missing", "reply-foreign", "reply-pending"])
def test_unconfirmed_reply_never_gets_correlated_or_replayed(core_factory, tmp_path, scenario):
    core = core_factory(scenario)
    core.start()
    core.event("status", state="auth_required")
    sign_in(core)
    params = {**A, "chat_id": "10", "text": "literal", "client_id": "reply-unknown", "reply_to": {"message_id": "19"}}
    if scenario == "reply-pending":
        request = core.send_request("messages.send", params)
        core.event("conversations.upsert", lambda p: p["conversations"][0].get("title") == "Reply pending")
        core.cancel(request)
        error = core.response(request)["error"]
    else:
        error = core.error("messages.send", params)
    assert error["data"] == {"code": "NETWORK", "outcome": "unknown", "retry_safe": False}
    assert core.error("messages.send", params)["data"]["outcome"] == "unknown"
    assert not any(message.get("ext", {}).get("max", {}).get("client_id") == "reply-unknown"
                   for event in core.all_events if event["method"] == "messages.upsert"
                   for message in event["params"]["messages"])
    identity = json.loads((tmp_path / "accounts/max/state/identity.json").read_text())
    assert identity["send_count"] == 1
    assert core.shutdown() == 0


def test_slow_connection_fast_start_ping_stop_and_eof(core_factory, tmp_path):
    directory = tmp_path / "accounts/max/state"
    state = PrivateState(directory, "max")
    state.identity["mode"] = "qr"
    state.save_identity()
    state.write("session.json", {"token": "synthetic", "device_id": state.identity["device_id"]})
    state.release()
    core = core_factory("slow")
    before = time.monotonic()
    core.start()
    assert time.monotonic() - before < 2
    assert core.call("ping") == {}
    core.stop()
    core.event("status", state="disconnected")
    core.start()
    core.proc.stdin.close()
    assert core.wait_exit(5) == 0


def test_reconnect_and_cancel(core_factory, tmp_path):
    state = PrivateState(tmp_path / "accounts/max/state", "max")
    state.identity["mode"] = "qr"
    state.save_identity()
    state.write("session.json", {"token": "synthetic", "device_id": state.identity["device_id"]})
    state.release()
    core = core_factory("reconnect")
    core.start()
    core.event("status", state="unavailable")
    core.event("status", state="connected")
    assert core.shutdown() == 0
    assert "synthetic-private-token-do-not-log" not in core.stderr_text
    other = core_factory(directory=tmp_path / "fresh")
    other.start()
    other.event("status", state="auth_required")
    other.call("auth.begin", {**A, "method": "phone_code"})
    other.event("auth.step")
    other.call("auth.cancel", {**A, "flow": "sign_in"})
    other.event("status", state="auth_required")
    assert not (tmp_path / "fresh/accounts/max/state/session.json").exists()
    assert other.shutdown() == 0


def test_auth_restart_stale_submission_and_buffered_login_events(core_factory):
    core = core_factory("early-events")
    core.start()
    core.event("status", state="auth_required")
    core.call("auth.begin", {**A, "method": "phone_code"})
    old = core.event("auth.step")["step"]
    core.call("auth.begin", {**A, "method": "phone_code"})
    new = core.event("auth.step")["step"]
    assert new["step_id"] != old["step_id"]
    core.call("auth.submit", {**A, "flow": "sign_in", "step_id": old["step_id"], "value": "stale"})
    core.call("auth.submit", {**A, "flow": "sign_in", "step_id": new["step_id"], "value": "synthetic"})
    for kind in ["code", "password"]:
        step = core.event("auth.step")["step"]
        assert step["kind"] == kind
        core.call("auth.submit", {**A, "flow": "sign_in", "step_id": step["step_id"], "value": "synthetic"})
    core.event("auth.step", lambda p: p["step"]["kind"] == "done")
    messages = [frame["params"]["messages"][0]["id"] for frame in core.all_events
                if frame["method"] == "messages.upsert"]
    assert messages == ["20", "200"]
    assert core.shutdown() == 0


def test_opaque_client_id_empty_unicode_and_absent_are_distinct(core_factory, tmp_path):
    core = core_factory()
    core.start()
    core.event("status", state="auth_required")
    sign_in(core)
    params = {**A, "chat_id": "10", "text": "opaque ID"}
    empty = core.call("messages.send", {**params, "client_id": ""})
    assert empty["message"]["ext"]["max"]["client_id"] == ""
    emitted = core.event("messages.upsert", lambda p: p["messages"][0]["id"] == empty["message"]["id"])
    assert emitted["messages"][0] == empty["message"]
    assert core.call("messages.send", {**params, "client_id": ""}) == empty
    # An omitted/null ID has no journal key, and must not alias the empty ID.
    absent = core.call("messages.send", params)
    null = core.call("messages.send", {**params, "client_id": None})
    assert len({empty["message"]["id"], absent["message"]["id"], null["message"]["id"]}) == 3
    assert "client_id" not in absent["message"]["ext"]["max"]
    assert "client_id" not in null["message"]["ext"]["max"]
    opaque = "雪🙂" * 300
    unicode_sent = core.call("messages.send", {**params, "client_id": opaque})
    assert core.call("messages.send", {**params, "client_id": opaque}) == unicode_sent
    assert core.shutdown() == 0
    # The UTF-8 hash and empty-string key survive the process restart.
    again = core_factory()
    again.start()
    again.event("status", state="connected")
    assert again.call("messages.send", {**params, "client_id": ""}) == empty
    replay_event = again.event("messages.upsert", lambda p: p["messages"][0]["id"] == empty["message"]["id"])
    assert replay_event["messages"][0]["ext"]["max"]["client_id"] == ""
    assert again.call("messages.send", {**params, "client_id": opaque}) == unicode_sent
    assert unicode_sent["message"]["ext"]["max"]["client_id"] == opaque
    journal = json.loads((tmp_path / "accounts/max/state/sends.json").read_text())
    assert {row["message"]["ext"]["max"]["client_id"] for row in journal.values()} == {"", opaque}
    state = json.loads((tmp_path / "accounts/max/state/identity.json").read_text())
    assert state["send_count"] == 4
    assert again.shutdown() == 0


def test_snapshot_buffer_overflow_is_fatal_even_when_dispatcher_swallows_errors(core_factory, tmp_path):
    store = PrivateState(tmp_path / "accounts/max/state", "max")
    store.identity["mode"] = "qr"
    store.save_identity()
    store.write("session.json", {"token": "synthetic", "device_id": store.identity["device_id"]})
    store.release()
    core = core_factory("overflow-events")
    core.start()
    error = core.event("status", state="error")
    assert "event buffer overflow" in error["detail"]
    assert not any(event["method"] == "status" and event["params"]["state"] == "connected"
                   for event in core.all_events)
    assert not any(event["method"] == "messages.upsert" for event in core.all_events)
    identity = json.loads((tmp_path / "accounts/max/state/identity.json").read_text())
    assert identity["close_count"] == 1
    assert core.error("messages.send", {**A, "chat_id": "10", "text": "must not send"})["data"]["code"] == "UNAVAILABLE"
    assert core.shutdown() == 0


def test_event_overflow_cancels_owned_pending_discovery(core_factory, tmp_path):
    store = PrivateState(tmp_path / "accounts/max/state", "max")
    store.identity["mode"] = "qr"
    store.save_identity()
    store.write("session.json", {"token": "synthetic", "device_id": store.identity["device_id"]})
    store.release()
    core = core_factory("overflow-pending-discovery")
    core.start()
    core.event("status", state="error")
    identity = json.loads((tmp_path / "accounts/max/state/identity.json").read_text())
    assert identity["snapshot_cancelled"] is True and identity["close_count"] == 1
    assert not any(event["method"] == "status" and event["params"]["state"] == "connected"
                   for event in core.all_events)
    assert core.call("ping") == {}
    assert core.shutdown() == 0
