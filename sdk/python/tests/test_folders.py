"""Exact API1.3 semantic null across DTO, SDK normalization and real NDJSON."""

import json
import sys
from pathlib import Path

import pytest

from conftest import SCHEMAS, validate
from contact_hub_sdk import API_VERSION, DecodeError, from_wire, to_wire, types as T
from contact_hub_sdk.testing import FakeCore, schema_check

HERE = Path(__file__).resolve().parent
RAW = {"id": "2", "title": "Literal folder", "kind": "chatlist", "matching": "telegram", "is_shared": None}
ACC = {"account_id": "echo#1"}


@pytest.mark.parametrize("shared", [False, True, None])
def test_exact_folder_shared_roundtrip_and_repeated_encoding(shared):
    raw = {**RAW, "is_shared": shared}
    dto = from_wire(T.Folder, raw)
    assert dto.is_shared is shared
    value = T.FoldersListResult(folders=[dto])
    for _ in range(3):
        value = to_wire(value)
        assert value == {"folders": [raw]}
        # Inspect actual JSON, not a helper that erases null on both sides.
        assert json.loads(json.dumps(value)) == {"folders": [raw]}
        validate(value, "methods/chats.json#/$defs/folders.list.result")


def test_omitted_defaults_and_global_null_policy_remain_distinct():
    folder = from_wire(T.Folder, {"id": "old", "title": "Old"})
    assert folder.is_shared is False and T.Folder(id="old", title="Old").is_shared is False
    assert folder.kind is T.FolderKind.CUSTOM and folder.matching is T.FolderMatching.GENERIC
    assert to_wire(folder) == {"id": "old", "title": "Old", "kind": "custom", "matching": "generic", "is_shared": False}
    assert to_wire({"is_shared": None, "folder": {"is_shared": None}, "kept": False}) == {"folder": {}, "kept": False}
    generic = {"id": "old", "title": "Old", "is_shared": None}
    # A deliberately untyped first encoding has lost the intent; missing != unknown.
    assert from_wire(T.Folder, to_wire(generic)).is_shared is False
    assert to_wire(T.Folder(id="x", title="X", is_shared=None,
                            ext={"x-test": {"is_shared": None, "other": None, "kept": False}}))["ext"] == {"x-test": {"kept": False}}
    assert to_wire(T.Conversation(id="c", kind="dm", pinned=None)) == {"id": "c", "kind": "dm"}
    assert to_wire(T.Topic(id="t", chat_id="c", title="Topic", closed=None)) == {"id": "t", "chat_id": "c", "title": "Topic"}


@pytest.mark.parametrize("bad", [0, 1, "false", [], {}])
def test_folder_shared_nonnull_boolean_stays_strict(bad):
    with pytest.raises(DecodeError) as exc:
        from_wire(T.Folder, {**RAW, "is_shared": bad})
    assert exc.value.field == "is_shared"
    with pytest.raises(AssertionError):
        validate({**RAW, "is_shared": bad}, "dto/folder.json#/$defs/Folder")


def test_future_folder_enum_and_explicit_only_rules_are_not_default_routing():
    dto = from_wire(T.Folder, {**RAW, "kind": "future-kind", "matching": "future-matching", "rules": {"include_kinds": []}})
    assert type(dto.kind) is str and type(dto.matching) is str
    encoded = to_wire(dto)
    assert encoded["kind"] == "future-kind" and encoded["matching"] == "future-matching"
    assert encoded["rules"]["include_kinds"] == []
    assert to_wire(T.Folder(id="0", title="", kind="default", matching="telegram", is_shared=None))["kind"] == "default"


@pytest.fixture
def core(tmp_path, request):
    mode = getattr(request, "param", "raw")
    plugin_dir = tmp_path / "plugin"
    plugin_dir.mkdir()
    (plugin_dir / "plugin.json").write_text(json.dumps({
        "id": "echo", "name": "Folder fixture", "version": "0.0.0", "api_version": API_VERSION,
        "entry": ["python", "folder_plugin.py"], "brand_color": "#123456", "multi_account": True,
        "auth_methods": ["phone_code"],
    }))
    value = FakeCore([sys.executable, str(HERE / "folder_plugin.py"), mode], plugin_dir=plugin_dir,
                     tmp=tmp_path, env={"PYTHONPATH": str(HERE)}, check=schema_check(SCHEMAS), timeout=5)
    yield value
    value.close()
    sys.stderr.write(value.stderr_text[-3000:])


@pytest.mark.parametrize("core", ["raw", "typed-raw", "typed", "encoded", "known-encoded", "typed-raw-encoded"], indirect=True)
def test_real_ndjson_known_folder_positions_results_notifications_and_start_queue(core):
    init = core.initialize(api_version="1.3.0")
    assert init["api_version"] == API_VERSION and init["capabilities"]["folders.matching"] is True
    assert init["capabilities"]["folders.manage"] is True, "synthetic create must pass its actual frozen method gate"
    start = core.send_request("account.start", core.start_params(ACC["account_id"]))
    assert core.response(start)["result"] == {}
    assert core.event("folders.synced")["folders"] == [RAW]
    frames = [json.loads(line) for line in core.raw]
    queued = next(frame for frame in frames if frame.get("method") == "folders.synced")
    assert "id" not in queued
    reply_index = next(i for i, frame in enumerate(frames) if frame.get("id") == start and "result" in frame)
    assert frames.index(queued) > reply_index
    listed = core.call("folders.list", ACC)
    assert listed["folders"] == [RAW]
    if "future" in listed:
        assert listed["future"] == {"kept": True}
    created = core.call("folders.create", {**ACC, "title": "create", "chat_ids": []})
    assert created["folder"] == RAW and "unknown_omitted" not in created
    assert core.event("folders.synced")["folders"] == [RAW]
    assert core.call("x-echo.folder_calls") == {"calls": 2}, "both exact result handlers really ran"
    assert core.shutdown() == 0


@pytest.mark.parametrize("core_version", ["1.0.0", "1.1.0", "1.2.0", "2.3.0", "invalid"])
def test_real_ndjson_old_core_keeps_major_compat_but_never_enters_folder_handler(core, core_version):
    if core_version == "invalid":
        # Intentionally malformed version bypasses only the FakeCore's *input*
        # schema check; the actual SDK initialize/dispatch path still handles it.
        result = core.call("initialize", {"api_version": core_version, "core_version": "0.0.0-test",
            "plugin_dir": str(core.plugin_dir), "locale": "en-US", "log_level": "debug"}, check=False)
        core.init_result = result
    else:
        result = core.initialize(api_version=core_version)
    assert result["api_version"] == API_VERSION
    assert "folders" not in result["capabilities"] and "folders.matching" not in result["capabilities"]
    assert "folders.manage" not in result["capabilities"]
    core.start(ACC["account_id"])
    assert core.call("ping") == {}
    error = core.error("folders.list", ACC)
    assert error["data"]["code"] == "NOT_SUPPORTED"
    assert core.error("folders.create", {**ACC, "title": "No handler entry", "chat_ids": []})["data"]["code"] == "NOT_SUPPORTED"
    assert core.call("x-echo.folder_calls") == {"calls": 0}
    assert core.shutdown() == 0


def test_real_ndjson_ack_folder_null_is_preserved_and_error_is_not_success(core):
    core.initialize()
    core.start(ACC["account_id"])
    core.event("folders.synced")
    startup = next(json.loads(line) for line in core.raw if json.loads(line).get("method") == "folders.synced")
    assert "id" not in startup, "startup ack=True is queued as a notification, never a fabricated ACK request"
    core.auto_answer = False
    request_id = core.send_request("folders.create", {**ACC, "title": "ack", "chat_ids": []})
    ack = core.request("folders.synced")
    assert ack["params"]["folders"] == [RAW]
    core.send({"jsonrpc": "2.0", "id": ack["id"], "error": {
        "code": -32603, "message": "Synthetic refusal", "data": {"code": "INTERNAL"}}})
    assert core.response(request_id)["error"]["data"]["code"] == "INTERNAL"
    # The same actual ACK lane remains usable after the failure.
    request_id = core.send_request("folders.create", {**ACC, "title": "ack", "chat_ids": []})
    ack = core.request("folders.synced")
    assert ack["params"]["folders"] == [RAW]
    core.answer(ack, {"future_empty_extension": True})
    assert core.response(request_id)["result"]["folder"] == RAW
    assert core.shutdown() == 0


@pytest.mark.parametrize("core", ["bad"], indirect=True)
def test_real_ndjson_invalid_known_folder_boolean_fails_instead_of_coercing(core):
    core.initialize()
    core.start(ACC["account_id"])
    core.event("folders.synced")
    assert core.error("folders.list", ACC)["data"]["code"] == "INTERNAL"
    assert core.call("ping") == {}
    assert core.shutdown() == 0


@pytest.mark.parametrize("core", ["untyped-encoded"], indirect=True)
def test_real_ndjson_already_lossy_untyped_encoding_cannot_recover_unknown(core):
    core.initialize()
    core.start(ACC["account_id"])
    assert core.event("folders.synced")["folders"] == [RAW]
    result = core.call("folders.list", ACC)
    assert result["folders"] == [{**RAW, "is_shared": False}]
    assert core.shutdown() == 0


@pytest.mark.parametrize("wrapper,expected", [
    (T.FoldersListResult(folders=[dict(RAW)]), {"folders": [RAW]}),
    (T.FoldersCreateResult(folder=dict(RAW)), {"folder": RAW}),
    (T.FoldersSyncedEvent(account_id="owner", folders=[dict(RAW)]), {"account_id": "owner", "folders": [RAW]}),
])
def test_typed_wrapper_raw_folder_is_normalized_before_the_first_encoding(wrapper, expected):
    # These values are typed outer wrappers, so unlike an entirely untyped dict
    # their Folder positions are known even before Plugin._call/Account.emit.
    value = wrapper
    for _ in range(3):
        value = to_wire(value)
        assert value == expected
        assert json.loads(json.dumps(value)) == expected
    if isinstance(wrapper, T.FoldersCreateResult):
        assert wrapper.folder == RAW
    else:
        assert wrapper.folders == [RAW]
