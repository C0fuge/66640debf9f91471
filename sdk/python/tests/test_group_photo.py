"""API1.8 source-only regression sources. No fixture establishes managed authority."""
import base64
import json
from copy import deepcopy
from dataclasses import dataclass

import pytest

from contact_hub_sdk import API_VERSION, METHODS, DecodeError, Plugin, from_wire, to_wire, types as T
from contact_hub_sdk.capabilities import GroupPhotoUploadParams
from contact_hub_sdk.capability_policy import group_photo_upload_supported
from contact_hub_sdk.errors import PluginError
from contact_hub_sdk.group_photo import decode_json, validate_parent_result
from contact_hub_sdk.wire import _method_result_payload
from conftest import validate

SOURCE = {"size": 1, "sha256": "a" * 64, "format": "png_rgb8_square_v1", "width": 160, "height": 160}
PREVIEW = {"context": "b" * 32, "title": "Synthetic group", "kind": "supergroup", "current": "absent",
           "operation": "set", "source": SOURCE}
RESULT = {"path": "/synthetic/stage/bytes", "source": SOURCE, "review_context": None,
          "bytes_base64": None, "remaining_ms": 600000}
PARAMS = {"account_id": "a", "chat_id": "group", "path": RESULT["path"]}
CALLBACK = {"account_id": "a", "parent_request_id": 1}
CAP = {"source": "host_bytes_v1", "image": "png_rgb8_square_v1", "max_bytes": 1048576}
REF = "methods/groups.json#/$defs/"
CASES = [(T.GroupPhotoSource, SOURCE, "GroupPhotoSource"),
         (T.GroupPreviewPhotoParams, PARAMS, "group.preview_photo.params"),
         (T.GroupPreviewPhotoResult, PREVIEW, "group.preview_photo.result"),
         (T.SourcesGroupPhotoParams, CALLBACK, "sources.group_photo.params"),
         (T.SourcesGroupPhotoResult, RESULT, "sources.group_photo.result")]


def test_registry_is_additive_and_never_promises_native_activation():
    assert API_VERSION == "1.11.0"
    assert len(METHODS) == 130
    assert sum(m.direction == "core_to_plugin" for m in METHODS.values()) == 127
    assert sum(m.direction == "plugin_to_core" for m in METHODS.values()) == 3
    for name, direction, seconds in [("group.preview_photo", "core_to_plugin", 60),
                                     ("sources.group_photo", "plugin_to_core", 30)]:
        m = METHODS[name]
        assert (m.direction, m.timeout_seconds, m.progress, m.capability) == (direction, seconds, False, "group.photo.upload")
    old = METHODS["group.edit_photo"]
    assert (old.capability, old.timeout_seconds, old.progress) == ("group.photo", 600, True)
    assert to_wire(from_wire(T.GroupEditPhotoParams, {"account_id": "a", "chat_id": "group"})) == {"account_id": "a", "chat_id": "group"}
    # Old optional null decoding and open DTO policy stays exactly as before. Runtime
    # removal/upload dispatch must inspect raw presence before this frozen decoder.
    assert to_wire(from_wire(T.GroupEditPhotoParams, {"account_id": "a", "chat_id": "group", "path": None, "old_extra": 1})) == {"account_id": "a", "chat_id": "group"}
    assert to_wire(T.Conversation(id="c", kind="dm", pinned=None)) == {"id": "c", "kind": "dm"}
    assert not group_photo_upload_supported({"group.photo": True, "send.file": True, "chat.get": True})


@pytest.mark.parametrize("cls,raw,definition", CASES)
def test_closed_roundtrip_missing_extra_duplicates_and_no_defaults(cls, raw, definition):
    validate(raw, REF + definition)
    assert to_wire(decode_json(cls, json.dumps(raw))) == raw
    for field in raw:
        bad = {k: v for k, v in raw.items() if k != field}
        with pytest.raises(DecodeError): from_wire(cls, bad)
        with pytest.raises(AssertionError): validate(bad, REF + definition)
    with pytest.raises(DecodeError): from_wire(cls, {**raw, "extra": None})
    with pytest.raises(AssertionError): validate({**raw, "extra": None}, REF + definition)
    first = next(iter(raw))
    text = json.dumps(raw)
    with pytest.raises(DecodeError): decode_json(cls, text[:-1] + ',' + json.dumps(first) + ':' + json.dumps(raw[first]) + '}')


@pytest.mark.parametrize("field,bad", [("size", 0), ("size", 1048577), ("size", True), ("size", 1.0),
    ("sha256", "A" * 64), ("sha256", "a" * 63), ("format", "png"), ("format", "jpeg"),
    ("width", 159), ("width", 1025), ("height", 161), ("height", False), ("height", 160.0)])
def test_source_scalar_and_square_bounds_are_checked_by_codec(field, bad):
    raw = {**SOURCE, field: bad}
    with pytest.raises(DecodeError): from_wire(T.GroupPhotoSource, raw)
    with pytest.raises(DecodeError): to_wire(T.GroupPhotoSource(**raw))


@pytest.mark.parametrize("bad", [None, False, True, 0, -1, 9223372036854775808, "1", 1.0, {}, []])
def test_parent_id_is_positive_i64_never_a_request_id_union(bad):
    with pytest.raises(DecodeError): from_wire(T.SourcesGroupPhotoParams, {**CALLBACK, "parent_request_id": bad})
    assert from_wire(T.SourcesGroupPhotoParams, {**CALLBACK, "parent_request_id": 9223372036854775807}).parent_request_id == 9223372036854775807


@pytest.mark.parametrize("key,bad", [("context", "B" * 32), ("context", "b" * 31), ("title", " \t "),
    ("title", "bad\u202etitle"), ("title", "bad\x00title"), ("title", "\ud800"),
    ("title", "я" * 16385), ("current", "present"), ("operation", "replace"), ("kind", "group")])
def test_preview_safety_and_current_operation_relation(key, bad):
    with pytest.raises(DecodeError): from_wire(T.GroupPreviewPhotoResult, {**PREVIEW, key: bad})
    good = {**PREVIEW, "current": "present", "operation": "replace"}
    assert to_wire(from_wire(T.GroupPreviewPhotoResult, good)) == good
    validate(good, REF + "group.preview_photo.result")


@pytest.mark.parametrize("raw", [{**PARAMS, "path": "\0"}, {**PARAMS, "path": "я" * 2049},
                                 {**PARAMS, "account_id": "я" * 129}, {**PARAMS, "chat_id": ""}])
def test_new_path_and_id_utf8_byte_bounds(raw):
    with pytest.raises(DecodeError): from_wire(T.GroupPreviewPhotoParams, raw)


def final_result():
    return {**RESULT, "review_context": PREVIEW["context"], "bytes_base64": "YQ=="}


@pytest.mark.parametrize("key,bad", [("review_context", "c" * 31), ("review_context", None),
    ("bytes_base64", None), ("bytes_base64", "YQ"), ("bytes_base64", "YQ=\n"),
    ("bytes_base64", "YR=="), ("bytes_base64", "YQ==="), ("bytes_base64", "-w=="),
    ("bytes_base64", "YWJj"), ("bytes_base64", "YQ==" * 349527),
    ("remaining_ms", 0), ("remaining_ms", 600001), ("remaining_ms", True), ("remaining_ms", 1.0)])
def test_source_result_phase_base64_and_budget_reject_malformed_callbacks(key, bad):
    with pytest.raises(DecodeError): from_wire(T.SourcesGroupPhotoResult, {**final_result(), key: bad})


def test_source_maximum_boundary_and_actual_raw_result_caps():
    raw = {**final_result(), "source": {**SOURCE, "size": 1048576},
           "bytes_base64": base64.b64encode(b'a' * 1048576).decode("ascii")}
    assert len(raw["bytes_base64"]) == 1398104
    assert to_wire(from_wire(T.SourcesGroupPhotoResult, raw)) == raw
    validate(raw, REF + "sources.group_photo.result")
    for cls, value, limit in [(T.SourcesGroupPhotoResult, RESULT, 1572864),
                              (T.GroupPreviewPhotoResult, PREVIEW, 131072)]:
        with pytest.raises(DecodeError): decode_json(cls, json.dumps(value) + " " * limit)


@dataclass
class Wrapper:
    source: T.SourcesGroupPhotoResult | None


@dataclass
class Containers:
    sources: list[T.SourcesGroupPhotoResult]
    by_name: dict[str, T.SourcesGroupPhotoResult]


@dataclass
class Nested:
    wrapped: Wrapper


def test_required_nulls_survive_direct_known_nested_container_and_repeated_encoding():
    for value, expected in [(from_wire(T.SourcesGroupPhotoResult, RESULT), RESULT),
        (_method_result_payload(RESULT, T.SourcesGroupPhotoResult), RESULT),
        (Wrapper(source=RESULT), {"source": RESULT}),
        (Containers(sources=[RESULT], by_name={"selected": RESULT}), {"sources": [RESULT], "by_name": {"selected": RESULT}}),
        (Nested(wrapped=Wrapper(source=RESULT)), {"wrapped": {"source": RESULT}}),
        (from_wire(Nested, {"wrapped": {"source": RESULT}}), {"wrapped": {"source": RESULT}})]:
        for _ in range(3):
            value = to_wire(value)
            assert json.loads(json.dumps(value)) == expected
    assert to_wire({"review_context": None, "bytes_base64": None, "keep": False}) == {"keep": False}
    lossy = to_wire(RESULT)
    with pytest.raises(DecodeError): from_wire(T.SourcesGroupPhotoResult, lossy)


def test_parent_comparison_is_pure_and_requires_the_correct_phase_and_context():
    validate_parent_result(RESULT, parent_method="group.preview_photo", expected_path=RESULT["path"], expected_source=SOURCE)
    validate_parent_result(final_result(), parent_method="group.edit_photo", expected_path=RESULT["path"], expected_source=SOURCE, review_context=PREVIEW["context"])
    for changes in [dict(parent_method="group.edit_photo"), dict(expected_path="/foreign/bytes"),
                    dict(expected_source={**SOURCE, "sha256": "c" * 64}), dict(parent_method="messages.send_file"),
                    dict(review_context=PREVIEW["context"])]:
        args = dict(parent_method="group.preview_photo", expected_path=RESULT["path"], expected_source=SOURCE)
        with pytest.raises(DecodeError): validate_parent_result(RESULT, **{**args, **changes})
    with pytest.raises(DecodeError): validate_parent_result(final_result(), parent_method="group.edit_photo", expected_path=RESULT["path"], expected_source=SOURCE, review_context="c" * 32)


def test_only_exact_known_capability_object_grants_support():
    assert group_photo_upload_supported({"group.photo.upload": CAP})
    assert Plugin._enabled({"group.photo.upload": CAP}, "group.photo.upload")
    assert to_wire(from_wire(GroupPhotoUploadParams, CAP)) == CAP
    validate({"group.photo.upload": False}, "capabilities.json#/$defs/Capabilities")
    validate({"group.photo.upload": CAP}, "capabilities.json#/$defs/Capabilities")
    invalid = [True, None, 1, "true", {}, {**CAP, "extra": 1}, {**CAP, "max_bytes": True},
               {**CAP, "max_bytes": 1048577}, {**CAP, "source": "path_v1"}, {**CAP, "image": "png"}]
    invalid += [{k: v for k, v in CAP.items() if k != field} for field in CAP]
    for flag in [False, *invalid]:
        assert not group_photo_upload_supported({"group.photo.upload": flag})
        assert not Plugin._enabled({"group.photo.upload": flag}, "group.photo.upload")
    for flag in invalid:
        with pytest.raises(AssertionError): validate({"group.photo.upload": flag}, "capabilities.json#/$defs/Capabilities")
    for flag in [True, {}, {"future": 1}]:
        assert Plugin._enabled({"old.flag": flag}, "old.flag")


def test_optional_prefinal_error_detail_is_narrow_and_does_not_change_standard_errors():
    detail = {"version": 1, "phase": "upload_only", "final_dispatched": False, "retry_safe": False}
    raw = {"code": -32006, "message": "synthetic", "data": {"code": "NETWORK", "group_photo_upload": detail}}
    assert to_wire(PluginError.from_wire(raw).group_photo_upload_detail()) == detail
    validate(raw, "errors.json#/$defs/ErrorObject")
    for key, bad in [("version", True), ("phase", "final_possible"), ("final_dispatched", True), ("retry_safe", 0), ("extra", None)]:
        changed = deepcopy(raw)
        changed["data"]["group_photo_upload"][key] = bad
        error = PluginError.from_wire(changed)
        assert error.code == "NETWORK" and error.group_photo_upload_detail() is None
        with pytest.raises(AssertionError): validate(changed, "errors.json#/$defs/ErrorObject")
    assert PluginError.from_wire({"code": -32007, "message": "timeout"}).group_photo_upload_detail() is None


@pytest.mark.parametrize("peer", ["1.7.0", "1.8.0"])
def test_actual_sdk_transport_keeps_old_peer_removal_and_never_implicitly_calls_source_or_upload(tmp_path, peer):
    import sys
    from pathlib import Path
    from contact_hub_sdk.testing import FakeCore, schema_check
    from conftest import SCHEMAS
    here = Path(__file__).resolve().parent
    plugin_dir = tmp_path / "plugin"
    plugin_dir.mkdir()
    (plugin_dir / "plugin.json").write_text(json.dumps({
        "id": "echo", "name": "Synthetic photo fixture", "version": "0.0.0", "api_version": API_VERSION,
        "entry": ["python", "group_photo_plugin.py"], "brand_color": "#123456", "multi_account": True,
        "auth_methods": ["phone_code"]}))
    core = FakeCore([sys.executable, str(here / "group_photo_plugin.py")], plugin_dir=plugin_dir,
                    tmp=tmp_path, env={"PYTHONPATH": str(here)}, check=schema_check(SCHEMAS), timeout=5)
    try:
        caps = core.initialize(api_version=peer)["capabilities"]
        assert group_photo_upload_supported(caps) is (peer == "1.8.0")
        core.start("a")
        if peer == "1.8.0":
            assert core.call("group.preview_photo", PARAMS) == PREVIEW
            assert core.error("group.preview_photo", {**PARAMS, "source": SOURCE}, check=False)["data"]["code"] == "INVALID_PARAMS"
            assert core.call("x-echo.photo_counts") == {"preview": 1, "edit": 0}
        else:
            assert core.error("group.preview_photo", PARAMS)["data"]["code"] == "NOT_SUPPORTED"
            assert core.call("x-echo.photo_counts") == {"preview": 0, "edit": 0}
        assert core.call("group.edit_photo", {"account_id": "a", "chat_id": "group"}) == {}
        assert core.error("sources.group_photo", CALLBACK, check=False)["data"]["code"] == "METHOD_NOT_FOUND"
        frames = [json.loads(line) for line in core.raw]
        assert not any(frame.get("method") == "sources.group_photo" for frame in frames)
        assert core.shutdown() == 0
    finally:
        core.close()
