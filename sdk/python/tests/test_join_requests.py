"""API1.7 strict preview shape and explicit required nulls on actual SDK transport."""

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
          "kind": None, "state": "unavailable", "requested_at": None, "about": None,
          "can_approve": False, "can_decline": False}
REF = "methods/groups.json#/$defs/join_requests.preview_answer."


def test_preview_is_one_optional_registry_entry_and_boolean_capability():
    info = METHODS["join_requests.preview_answer"]
    assert API_VERSION == "1.18.0"
    assert (info.direction, info.capability, info.timeout_seconds) == ("core_to_plugin", "join_requests.preview", 60)
    assert (info.params, info.result) == (T.JoinRequestsPreviewAnswerParams, T.JoinRequestsPreviewAnswerResult)
    assert len([m for m in METHODS.values() if m.direction == "core_to_plugin"]) == 131
    assert len([m for m in METHODS.values() if m.direction == "plugin_to_core"]) == 3
    assert "join_requests.preview" in CAPABILITY_KEYS
    assert "join_requests.preview" not in PARAMS_OF
    for flag in (True, False):
        validate({"join_requests.preview": flag}, "capabilities.json#/$defs/Capabilities")
    for flag in ({}, {"enabled": True}, 1, "true", None):
        with pytest.raises(AssertionError):
            validate({"join_requests.preview": flag}, "capabilities.json#/$defs/Capabilities")
    setter = METHODS["join_requests.answer"]
    assert (setter.capability, setter.timeout_seconds) == ("join_requests", 60)
    assert setter.params is T.JoinRequestsAnswerParams and setter.result is T.JoinRequestsAnswerResult
    raw = {"account_id": "a", "chat_id": "c", "user_id": "42", "approve": True, "future": True}
    assert to_wire(from_wire(T.JoinRequestsAnswerParams, raw)) == {k: v for k, v in raw.items() if k != "future"}
    assert to_wire(T.JoinRequestsAnswerResult()) == {}
    listed = {"account_id": "a", "chat_id": "c", "limit": 1, "future": True}
    assert to_wire(from_wire(T.JoinRequestsListParams, listed)) == {k: v for k, v in listed.items() if k != "future"}


@pytest.mark.parametrize("raw", [RESULT, {**RESULT, "title": "Group", "user_label": "Person", "kind": "supergroup",
                                      "state": "pending", "requested_at": "2026-12-02T10:20:30.000Z",
                                      "about": "Literal request bio", "can_approve": True, "can_decline": True},
                                {**RESULT, "kind": "supergroup", "state": "already_member", "about": ""}])
def test_exact_required_null_roundtrip_and_repeated_encoding(raw):
    value = from_wire(T.JoinRequestsPreviewAnswerResult, raw)
    for _ in range(3):
        value = to_wire(value)
        assert json.loads(json.dumps(value)) == raw
        validate(value, REF + "result")
    assert to_wire({"title": None, "user_label": None, "kind": None, "kept": False}) == {"kept": False}
    assert to_wire(T.Folder(id="f", title="F", is_shared=None))["is_shared"] is None
    assert from_wire(T.Folder, {"id": "f", "title": "F"}).is_shared is False
    assert to_wire(T.Conversation(id="c", kind="dm", pinned=None)) == {"id": "c", "kind": "dm"}


@pytest.mark.parametrize("cls,raw,suffix", [(T.JoinRequestsPreviewAnswerParams, PARAMS, "params"),
                                         (T.JoinRequestsPreviewAnswerResult, RESULT, "result")])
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
                                    ("state", None), ("can_approve", 0), ("can_approve", "false"), ("can_approve", {}), ("can_approve", None),
                                    ("can_decline", 1), ("can_decline", "false"), ("can_decline", None),
                                    ("requested_at", 123), ("requested_at", "2026-12-02"), ("requested_at", "2026-13-02T10:20:30Z"),
                                    ("about", {}), ("title", {}), ("user_label", 42)])
def test_new_result_literals_and_scalars_reject_malformed_values(key, bad):
    raw = {**RESULT, key: bad}
    with pytest.raises(DecodeError):
        from_wire(T.JoinRequestsPreviewAnswerResult, raw)
    with pytest.raises(DecodeError):
        to_wire(T.JoinRequestsPreviewAnswerResult(**raw))
    with pytest.raises(AssertionError):
        validate(raw, REF + "result")


@pytest.fixture
def core(tmp_path, request):
    mode = getattr(request, "param", "raw")
    plugin_dir = tmp_path / "plugin"
    plugin_dir.mkdir()
    (plugin_dir / "plugin.json").write_text(json.dumps({
        "id": "echo", "name": "Pair preview fixture", "version": "0.0.0", "api_version": API_VERSION,
        "entry": ["python", "join_requests_plugin.py"], "brand_color": "#123456", "multi_account": True,
        "auth_methods": ["phone_code"],
    }))
    value = FakeCore([sys.executable, str(HERE / "join_requests_plugin.py"), mode], plugin_dir=plugin_dir,
                     tmp=tmp_path, env={"PYTHONPATH": str(HERE)}, check=schema_check(SCHEMAS), timeout=5)
    value.mode = mode
    yield value
    value.close()
    sys.stderr.write(value.stderr_text[-3000:])


@pytest.mark.parametrize("core", ["raw", "typed", "encoded", "known-encoded", "wrapper", "known-wrapper", "container-wrapper", "nested-wrapper", "pending", "already_member", "empty-about"], indirect=True)
def test_actual_ndjson_preserves_nulls_and_strict_params_before_handler(core):
    assert core.initialize()["capabilities"]["join_requests.preview"] is True
    core.start(PARAMS["account_id"])
    expected = RESULT
    if core.mode in ("pending", "already_member", "empty-about"):
        expected = {**RESULT, "title": "Group", "user_label": "Person", "kind": "supergroup",
                    "state": "already_member" if core.mode == "already_member" else "pending",
                    "requested_at": "2026-12-02T10:20:30.000Z", "about": "" if core.mode == "empty-about" else "Literal request bio",
                    "can_approve": core.mode != "already_member", "can_decline": core.mode != "already_member"}
    assert core.call("join_requests.preview_answer", PARAMS) == expected
    frames = [json.loads(line) for line in core.raw]
    assert any(frame.get("result") == expected for frame in frames)
    error = core.error("join_requests.preview_answer", {**PARAMS, "dry_run": None}, check=False)
    assert error["data"]["code"] == "INVALID_PARAMS"
    assert core.call("x-echo.preview_calls") == {"calls": 1}
    assert core.call("x-echo.setter_calls") == {"calls": 0}
    assert core.shutdown() == 0


@pytest.mark.parametrize("core", ["missing", "extra", "bad-bool", "bad-enum", "none", "lossy-untyped", "bad-date", "bad-about", "bad-decline"], indirect=True)
def test_actual_ndjson_bad_result_never_becomes_a_success(core):
    core.initialize()
    core.start(PARAMS["account_id"])
    assert core.error("join_requests.preview_answer", PARAMS)["data"]["code"] == "INTERNAL"
    assert core.call("ping") == {}
    assert core.shutdown() == 0


@pytest.mark.parametrize("core_version", ["1.0.0", "1.1.0", "1.2.0", "1.3.0", "1.4.0", "1.5.0", "1.6.0"])
def test_old_peer_keeps_frozen_join_request_features_without_preview(core, core_version):
    result = core.initialize(api_version=core_version)
    assert result["api_version"] == API_VERSION
    assert "join_requests.preview" not in result["capabilities"]
    core.start(PARAMS["account_id"])
    assert core.call("join_requests.list", {"account_id": PARAMS["account_id"], "chat_id": "group", "limit": 1}) == {"requests": []}
    assert core.call("join_requests.answer", {**PARAMS, "approve": True}) == {}
    assert core.error("join_requests.preview_answer", PARAMS)["data"]["code"] == "NOT_SUPPORTED"
    assert core.call("x-echo.preview_calls") == {"calls": 0}
    assert core.shutdown() == 0


def test_declared_preview_capability_requires_a_handler():
    from echo_plugin import Echo

    class MissingPreview(Echo):
        capabilities = {**Echo.capabilities, "join_requests.preview": True}

    with pytest.raises(TypeError, match=r"join_requests\.preview_answer \(join_requests\.preview\)"):
        MissingPreview()


@pytest.mark.parametrize("core_version", ["2.5.0", "invalid"])
def test_incompatible_or_malformed_core_never_advertises_or_enters_preview(core, core_version):
    result = core.call("initialize", {"api_version": core_version, "core_version": "test",
        "plugin_dir": str(core.plugin_dir), "locale": "en-US", "log_level": "debug"}, check=False)
    core.init_result = result
    assert "join_requests.preview" not in result["capabilities"]
    core.start(PARAMS["account_id"])
    assert core.error("join_requests.preview_answer", PARAMS)["data"]["code"] == "NOT_SUPPORTED"
    assert core.call("x-echo.preview_calls") == {"calls": 0}
    assert core.call("ping") == {}
    assert core.shutdown() == 0


def test_known_typed_wrappers_preserve_only_join_request_null_intent():
    from join_requests_plugin import PreviewWrapper, PreviewContainers, NestedPreviewWrapper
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
        from_wire(T.JoinRequestsPreviewAnswerParams, value)
    with pytest.raises(AssertionError):
        validate(value, REF + "params")


def test_primary_preview_declaration_never_enables_sibling_capabilities_or_setter():
    from contact_hub_sdk import method
    from echo_plugin import Echo

    class PreviewOnly(Echo):
        capabilities = {**Echo.capabilities, "join_requests.preview": True}

        @method("join_requests.preview_answer")
        async def preview(self, account, params):
            return RESULT

    plugin = PreviewOnly()
    caps = plugin.get_capabilities()
    assert caps["join_requests.preview"] is True
    assert "join_requests" not in caps
    assert "join_requests.answer" not in plugin._handlers


def test_raw_malformed_requests_reach_sdk_decoder_and_never_enter_handler(core):
    core.initialize()
    core.start(PARAMS["account_id"])
    malformed = [{k: v for k, v in PARAMS.items() if k != name} for name in PARAMS]
    malformed += [{**PARAMS, name: bad} for name in PARAMS for bad in (None, False, 42, {}, [])]
    malformed += [{**PARAMS, name: None} for name in ("link", "hash", "proof", "approve", "dry_run")]
    for raw in malformed:
        # Bypass only outbound validation: inbound JSON-RPC/error schemas stay checked.
        assert core.error("join_requests.preview_answer", raw, check=False)["data"]["code"] == "INVALID_PARAMS"
    assert core.call("x-echo.preview_calls") == {"calls": 0}
    assert core.call("x-echo.setter_calls") == {"calls": 0}
    assert core.shutdown() == 0


def test_timestamp_uses_existing_datetime_rfc3339_policy_and_old_join_request_nulls():
    from datetime import UTC, datetime
    from typing import get_type_hints

    assert get_type_hints(T.JoinRequestsPreviewAnswerResult)["requested_at"] == datetime | None
    value = from_wire(T.JoinRequestsPreviewAnswerResult, {**RESULT, "requested_at": "2026-12-02T13:20:30+03:00"})
    assert value.requested_at == datetime(2026, 12, 2, 10, 20, 30, tzinfo=UTC)
    assert to_wire(value)["requested_at"] == "2026-12-02T10:20:30.000Z"
    raw = {"user": {"id": "42"}, "requested_at": None, "about": None}
    assert to_wire(from_wire(T.JoinRequest, raw)) == {"user": {"id": "42"}}
