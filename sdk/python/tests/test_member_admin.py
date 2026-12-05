"""API1.6 strict preview shape and explicit required nulls on actual SDK transport."""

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
          "kind": None, "state": "unavailable", "rights": None, "grantable": None, "rank": None,
          "can_set": False, "can_demote": False}
RIGHTS = {key: False for key in ("change_info", "delete_messages", "ban_users", "invite_users",
                                "pin_messages", "add_admins", "manage_call", "manage_topics")}
REF = "methods/groups.json#/$defs/members.preview_admin."


def test_preview_is_one_optional_registry_entry_and_boolean_capability():
    info = METHODS["members.preview_admin"]
    assert API_VERSION == "1.13.0"
    assert (info.direction, info.capability, info.timeout_seconds) == ("core_to_plugin", "members.admin.preview", 60)
    assert (info.params, info.result) == (T.MembersPreviewAdminParams, T.MembersPreviewAdminResult)
    assert len([m for m in METHODS.values() if m.direction == "core_to_plugin"]) == 127
    assert len([m for m in METHODS.values() if m.direction == "plugin_to_core"]) == 3
    assert "members.admin.preview" in CAPABILITY_KEYS
    assert all(key not in PARAMS_OF for key in ("members.admin.preview", "members.ban.preview", "members.invite.preview"))
    for flag in (True, False):
        validate({"members.admin.preview": flag}, "capabilities.json#/$defs/Capabilities")
    for flag in ({}, {"enabled": True}, 1, "true", None):
        with pytest.raises(AssertionError):
            validate({"members.admin.preview": flag}, "capabilities.json#/$defs/Capabilities")
    setter = METHODS["members.set_admin"]
    assert (setter.capability, setter.timeout_seconds) == ("members.admin", 60)
    assert setter.params is T.MembersSetAdminParams and setter.result is T.MembersSetAdminResult
    raw = {"account_id": "a", "chat_id": "c", "user_id": "42", "admin": True,
           "rank": "tag", "rights": {"other": True, "future": False}}
    assert to_wire(from_wire(T.MembersSetAdminParams, raw)) == raw
    assert to_wire(T.MembersSetAdminResult()) == {}


@pytest.mark.parametrize("raw", [RESULT, {**RESULT, "title": "Group", "user_label": "Person", "kind": "supergroup",
                                      "state": "member", "can_set": True},
                                {**RESULT, "kind": "supergroup", "state": "admin", "rights": RIGHTS, "grantable": RIGHTS, "rank": ""}])
def test_exact_required_null_roundtrip_and_repeated_encoding(raw):
    value = from_wire(T.MembersPreviewAdminResult, raw)
    for _ in range(3):
        value = to_wire(value)
        assert json.loads(json.dumps(value)) == raw
        validate(value, REF + "result")
    assert to_wire({"title": None, "user_label": None, "kind": None, "kept": False}) == {"kept": False}
    assert to_wire(T.Folder(id="f", title="F", is_shared=None))["is_shared"] is None
    assert from_wire(T.Folder, {"id": "f", "title": "F"}).is_shared is False
    assert to_wire(T.Conversation(id="c", kind="dm", pinned=None)) == {"id": "c", "kind": "dm"}


@pytest.mark.parametrize("cls,raw,suffix", [(T.MembersPreviewAdminParams, PARAMS, "params"),
                                         (T.MembersPreviewAdminResult, RESULT, "result")])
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


@pytest.mark.parametrize("key,bad", [("kind", "channel"), ("kind", "basicGroup"), ("kind", False), ("state", "future"),
                                    ("state", None), ("can_set", 0), ("can_set", "false"), ("can_set", {}), ("can_set", None), ("can_demote", 1), ("can_demote", "false"),
                                    ("can_demote", None), ("rank", 7), ("rights", []), ("grantable", False),
                                    ("title", {}), ("user_label", 42)])
def test_new_result_literals_and_scalars_reject_malformed_values(key, bad):
    raw = {**RESULT, key: bad}
    with pytest.raises(DecodeError):
        from_wire(T.MembersPreviewAdminResult, raw)
    with pytest.raises(DecodeError):
        to_wire(T.MembersPreviewAdminResult(**raw))
    with pytest.raises(AssertionError):
        validate(raw, REF + "result")


@pytest.fixture
def core(tmp_path, request):
    mode = getattr(request, "param", "raw")
    plugin_dir = tmp_path / "plugin"
    plugin_dir.mkdir()
    (plugin_dir / "plugin.json").write_text(json.dumps({
        "id": "echo", "name": "Pair preview fixture", "version": "0.0.0", "api_version": API_VERSION,
        "entry": ["python", "member_admin_plugin.py"], "brand_color": "#123456", "multi_account": True,
        "auth_methods": ["phone_code"],
    }))
    value = FakeCore([sys.executable, str(HERE / "member_admin_plugin.py"), mode], plugin_dir=plugin_dir,
                     tmp=tmp_path, env={"PYTHONPATH": str(HERE)}, check=schema_check(SCHEMAS), timeout=5)
    value.mode = mode
    yield value
    value.close()
    sys.stderr.write(value.stderr_text[-3000:])


@pytest.mark.parametrize("core", ["raw", "typed", "encoded", "known-encoded", "wrapper", "known-wrapper", "container-wrapper", "nested-wrapper", "member", "admin", "ranked", "demotable"], indirect=True)
def test_actual_ndjson_preserves_nulls_and_strict_params_before_handler(core):
    assert core.initialize()["capabilities"]["members.admin.preview"] is True
    core.start(PARAMS["account_id"])
    expected = RESULT
    if core.mode in ("member", "admin", "ranked", "demotable"):
        expected = {**RESULT, "title": "Group", "user_label": "Person", "kind": "supergroup",
                    "state": "member" if core.mode == "member" else "admin", "grantable": RIGHTS,
                    "rights": None if core.mode == "member" else RIGHTS,
                    "rank": "tag" if core.mode == "ranked" else "" if core.mode == "admin" else None,
                    "can_set": True, "can_demote": core.mode == "demotable"}
    assert core.call("members.preview_admin", PARAMS) == expected
    frames = [json.loads(line) for line in core.raw]
    assert any(frame.get("result") == expected for frame in frames)
    error = core.error("members.preview_admin", {**PARAMS, "dry_run": None}, check=False)
    assert error["data"]["code"] == "INVALID_PARAMS"
    assert core.call("x-echo.preview_calls") == {"calls": 1}
    assert core.call("x-echo.setter_calls") == {"calls": 0}
    assert core.shutdown() == 0


@pytest.mark.parametrize("core", ["missing", "extra", "bad-bool", "bad-enum", "none", "lossy-untyped", "bad-rights", "missing-right", "extra-right"], indirect=True)
def test_actual_ndjson_bad_result_never_becomes_a_success(core):
    core.initialize()
    core.start(PARAMS["account_id"])
    assert core.error("members.preview_admin", PARAMS)["data"]["code"] == "INTERNAL"
    assert core.call("ping") == {}
    assert core.shutdown() == 0


@pytest.mark.parametrize("core_version", ["1.0.0", "1.1.0", "1.2.0", "1.3.0", "1.4.0", "1.5.0"])
def test_old_peer_keeps_existing_members_features_without_preview(core, core_version):
    result = core.initialize(api_version=core_version)
    assert result["api_version"] == API_VERSION
    assert "members.admin.preview" not in result["capabilities"]
    core.start(PARAMS["account_id"])
    assert core.call("members.list", {"account_id": PARAMS["account_id"], "chat_id": "group", "limit": 1}) == {"members": []}
    assert core.call("members.set_admin", {**PARAMS, "admin": True}) == {}
    assert core.error("members.preview_admin", PARAMS)["data"]["code"] == "NOT_SUPPORTED"
    assert core.call("x-echo.preview_calls") == {"calls": 0}
    assert core.shutdown() == 0


def test_declared_preview_capability_requires_a_handler():
    from echo_plugin import Echo

    class MissingPreview(Echo):
        capabilities = {**Echo.capabilities, "members.admin.preview": True}

    with pytest.raises(TypeError, match=r"members\.preview_admin \(members\.admin\.preview\)"):
        MissingPreview()


@pytest.mark.parametrize("core_version", ["2.5.0", "invalid"])
def test_incompatible_or_malformed_core_never_advertises_or_enters_preview(core, core_version):
    result = core.call("initialize", {"api_version": core_version, "core_version": "test",
        "plugin_dir": str(core.plugin_dir), "locale": "en-US", "log_level": "debug"}, check=False)
    core.init_result = result
    assert "members.admin.preview" not in result["capabilities"]
    core.start(PARAMS["account_id"])
    assert core.error("members.preview_admin", PARAMS)["data"]["code"] == "NOT_SUPPORTED"
    assert core.call("x-echo.preview_calls") == {"calls": 0}
    assert core.call("ping") == {}
    assert core.shutdown() == 0


@pytest.mark.parametrize("key", RIGHTS)
def test_rights_and_grantable_are_exact_eight_literal_booleans(key):
    for value in (True, False):
        good = {**RIGHTS, key: value}
        assert to_wire(from_wire(T.AdminRights, good)) == good
        validate(good, "methods/groups.json#/$defs/AdminRights")
    for bad in (None, 0, 1, "false", {}, []):
        raw = {**RIGHTS, key: bad}
        with pytest.raises(DecodeError):
            from_wire(T.AdminRights, raw)
        with pytest.raises(AssertionError):
            validate(raw, "methods/groups.json#/$defs/AdminRights")
        for field in ("rights", "grantable"):
            with pytest.raises(DecodeError):
                from_wire(T.MembersPreviewAdminResult, {**RESULT, field: raw})
    for raw in ({k: v for k, v in RIGHTS.items() if k != key}, {**RIGHTS, "other": True}):
        with pytest.raises(DecodeError):
            from_wire(T.AdminRights, raw)
        with pytest.raises(AssertionError):
            validate(raw, "methods/groups.json#/$defs/AdminRights")


def test_known_typed_wrappers_preserve_only_admin_null_intent():
    from member_admin_plugin import PreviewWrapper, PreviewContainers, NestedPreviewWrapper
    for wrapper, expected in (
        (PreviewWrapper(preview=RESULT), {"preview": RESULT}),
        (NestedPreviewWrapper(inner=PreviewWrapper(preview=RESULT)), {"inner": {"preview": RESULT}}),
        (from_wire(NestedPreviewWrapper, {"inner": {"preview": RESULT}}), {"inner": {"preview": RESULT}}),
        (PreviewContainers(previews=[RESULT], by_name={"selected": RESULT}),
         {"previews": [RESULT], "by_name": {"selected": RESULT}}),
    ):
        value = wrapper
        for _ in range(3):
            value = to_wire(value)
            assert json.loads(json.dumps(value)) == expected
    assert to_wire({"nested": RESULT}) == {"nested": {k: v for k, v in RESULT.items() if v is not None}}
    assert to_wire(T.Conversation(id="c", kind="dm", pinned=None)) == {"id": "c", "kind": "dm"}


@pytest.mark.parametrize("name", PARAMS)
@pytest.mark.parametrize("bad", [None, False, 42, {}, []])
def test_exact_params_do_not_coerce_identifiers(name, bad):
    value = {**PARAMS, name: bad}
    with pytest.raises(DecodeError):
        from_wire(T.MembersPreviewAdminParams, value)
    with pytest.raises(AssertionError):
        validate(value, REF + "params")


def test_primary_preview_declaration_never_enables_sibling_capabilities_or_setter():
    from contact_hub_sdk import method
    from echo_plugin import Echo

    class PreviewOnly(Echo):
        capabilities = {**Echo.capabilities, "members.admin.preview": True}

        @method("members.preview_admin")
        async def preview(self, account, params):
            return RESULT

    plugin = PreviewOnly()
    caps = plugin.get_capabilities()
    assert caps["members.admin.preview"] is True
    assert "members" not in caps and "members.admin" not in caps
    assert "members.set_admin" not in plugin._handlers
