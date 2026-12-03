"""API1.4 strict preview shape and explicit required nulls on actual SDK transport."""

import json
import sys
from pathlib import Path

import pytest

from conftest import SCHEMAS, validate
from contact_hub_sdk import API_VERSION, DecodeError, from_wire, to_wire, types as T
from contact_hub_sdk.capabilities import CAPABILITY_KEYS, PARAMS_OF
from contact_hub_sdk.registry import METHODS
from contact_hub_sdk.testing import FakeCore, schema_check

HERE = Path(__file__).resolve().parent
PARAMS = {"account_id": "echo#1", "chat_id": "group", "user_id": "42"}
RESULT = {"chat_id": "group", "user_id": "42", "title": None, "user_label": None,
          "kind": None, "eligibility": "unavailable", "can_invite": False}
REF = "methods/groups.json#/$defs/members.preview_invite."


def test_preview_is_one_optional_registry_entry_and_boolean_capability():
    info = METHODS["members.preview_invite"]
    assert API_VERSION == "1.11.0"
    assert (info.direction, info.capability, info.timeout_seconds) == ("core_to_plugin", "members.invite.preview", 60)
    assert (info.params, info.result) == (T.MembersPreviewInviteParams, T.MembersPreviewInviteResult)
    assert len([m for m in METHODS.values() if m.direction == "core_to_plugin"]) == 127
    assert len([m for m in METHODS.values() if m.direction == "plugin_to_core"]) == 3
    assert "members.invite.preview" in CAPABILITY_KEYS and "members.invite.preview" not in PARAMS_OF
    for flag in (True, False):
        validate({"members.invite.preview": flag}, "capabilities.json#/$defs/Capabilities")
    for flag in ({}, {"enabled": True}, 1, None):
        with pytest.raises(AssertionError):
            validate({"members.invite.preview": flag}, "capabilities.json#/$defs/Capabilities")
    # The frozen mutation keeps its independent array/failed-user contract.
    invite = METHODS["members.invite"]
    assert invite.capability == "members.invite" and invite.params is T.MembersInviteParams
    assert to_wire(T.MembersInviteParams(account_id="a", chat_id="c", user_ids=["42"]))["user_ids"] == ["42"]
    assert to_wire(T.MembersInviteResult(failed=["42"])) == {"failed": ["42"]}


@pytest.mark.parametrize("raw", [RESULT, {**RESULT, "title": "Group", "user_label": "Person", "kind": "basicGroup",
                                      "eligibility": "eligible", "can_invite": True},
                                {**RESULT, "kind": "supergroup", "eligibility": "already_member"}])
def test_exact_required_null_roundtrip_and_repeated_encoding(raw):
    value = from_wire(T.MembersPreviewInviteResult, raw)
    for _ in range(3):
        value = to_wire(value)
        assert json.loads(json.dumps(value)) == raw
        validate(value, REF + "result")
    assert to_wire({"title": None, "user_label": None, "kind": None, "kept": False}) == {"kept": False}
    assert to_wire(T.Folder(id="f", title="F", is_shared=None))["is_shared"] is None
    assert from_wire(T.Folder, {"id": "f", "title": "F"}).is_shared is False
    assert to_wire(T.Conversation(id="c", kind="dm", pinned=None)) == {"id": "c", "kind": "dm"}


@pytest.mark.parametrize("cls,raw,suffix", [(T.MembersPreviewInviteParams, PARAMS, "params"),
                                         (T.MembersPreviewInviteResult, RESULT, "result")])
def test_new_shapes_reject_every_missing_or_unknown_field(cls, raw, suffix):
    for name in raw:
        missing = {key: value for key, value in raw.items() if key != name}
        with pytest.raises(DecodeError):
            from_wire(cls, missing)
        with pytest.raises(AssertionError):
            validate(missing, REF + suffix)
    for extra in (None, False, [], {}):
        with pytest.raises(DecodeError):
            from_wire(cls, {**raw, "extra": extra})
        with pytest.raises(AssertionError):
            validate({**raw, "extra": extra}, REF + suffix)


@pytest.mark.parametrize("key,bad", [("kind", "channel"), ("kind", False), ("eligibility", "future"),
                                    ("eligibility", None), ("can_invite", 0), ("can_invite", None),
                                    ("title", {}), ("user_label", 42)])
def test_new_result_literals_and_scalars_reject_malformed_values(key, bad):
    raw = {**RESULT, key: bad}
    with pytest.raises(DecodeError):
        from_wire(T.MembersPreviewInviteResult, raw)
    with pytest.raises(DecodeError):
        to_wire(T.MembersPreviewInviteResult(**raw))
    with pytest.raises(AssertionError):
        validate(raw, REF + "result")


@pytest.fixture
def core(tmp_path, request):
    mode = getattr(request, "param", "raw")
    plugin_dir = tmp_path / "plugin"
    plugin_dir.mkdir()
    (plugin_dir / "plugin.json").write_text(json.dumps({
        "id": "echo", "name": "Pair preview fixture", "version": "0.0.0", "api_version": API_VERSION,
        "entry": ["python", "member_invite_plugin.py"], "brand_color": "#123456", "multi_account": True,
        "auth_methods": ["phone_code"],
    }))
    value = FakeCore([sys.executable, str(HERE / "member_invite_plugin.py"), mode], plugin_dir=plugin_dir,
                     tmp=tmp_path, env={"PYTHONPATH": str(HERE)}, check=schema_check(SCHEMAS), timeout=5)
    yield value
    value.close()
    sys.stderr.write(value.stderr_text[-3000:])


@pytest.mark.parametrize("core", ["raw", "typed", "encoded", "known-encoded"], indirect=True)
def test_actual_ndjson_preserves_nulls_and_strict_params_before_handler(core):
    assert core.initialize()["capabilities"]["members.invite.preview"] is True
    core.start(PARAMS["account_id"])
    assert core.call("members.preview_invite", PARAMS) == RESULT
    frames = [json.loads(line) for line in core.raw]
    assert any(frame.get("result") == RESULT for frame in frames)
    error = core.error("members.preview_invite", {**PARAMS, "dry_run": None}, check=False)
    assert error["data"]["code"] == "INVALID_PARAMS"
    assert core.call("x-echo.preview_calls") == {"calls": 1}
    assert core.call("members.invite", {"account_id": PARAMS["account_id"], "chat_id": "group", "user_ids": ["42"]}) == {"failed": ["42"]}
    assert core.shutdown() == 0


@pytest.mark.parametrize("core", ["missing", "extra", "bad-bool", "bad-enum", "none", "lossy-untyped"], indirect=True)
def test_actual_ndjson_bad_result_never_becomes_a_success(core):
    core.initialize()
    core.start(PARAMS["account_id"])
    assert core.error("members.preview_invite", PARAMS)["data"]["code"] == "INTERNAL"
    assert core.call("ping") == {}
    assert core.shutdown() == 0


@pytest.mark.parametrize("core_version", ["1.0.0", "1.1.0", "1.2.0", "1.3.0"])
def test_old_peer_keeps_existing_members_features_without_preview(core, core_version):
    result = core.initialize(api_version=core_version)
    assert result["api_version"] == API_VERSION
    assert "members.invite.preview" not in result["capabilities"]
    core.start(PARAMS["account_id"])
    assert core.call("members.list", {"account_id": PARAMS["account_id"], "chat_id": "group", "limit": 1}) == {"members": []}
    assert core.call("members.invite", {"account_id": PARAMS["account_id"], "chat_id": "group", "user_ids": ["42"]}) == {"failed": ["42"]}
    assert core.error("members.preview_invite", PARAMS)["data"]["code"] == "NOT_SUPPORTED"
    assert core.call("x-echo.preview_calls") == {"calls": 0}
    assert core.shutdown() == 0
