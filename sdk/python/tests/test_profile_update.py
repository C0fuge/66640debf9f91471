"""Synthetic API1.12 source regressions; no native proof or remote authority."""
import asyncio
import dataclasses
import json
from datetime import UTC, datetime
from pathlib import Path

import pytest
from contact_hub_sdk import API_VERSION, Connection, DecodeError, METHODS, from_wire, to_wire, types as T
from contact_hub_sdk.errors import PluginError
from contact_hub_sdk.profile_update import (
    decode_json, decode_profile_request, decode_profile_result, decode_read_request,
    decode_profile_response, decode_matching_profile_response, decode_read_response_metadata,
    declarations_supported, profile_request_admission, decode_matching_refusal_response,
    normalize_result,
)
from conftest import validate

REVIEW = {"proof_id": "a" * 64, "read_id": 41}
FIELDS = {"first_name": "First", "last_name": "", "bio": ""}
META = {"version": 1, "can_edit": True, **REVIEW, "fields": FIELDS}
OFF = {"version": 1, "can_edit": False, "proof_id": None, "read_id": None, "fields": None}
PROFILE = {"user_id": "7", "display_name": "First", "first_name": "First", "last_name": None, "bio": None}
ACK = {"profile": PROFILE, "profile_update": {"version": 1, **REVIEW}}
PARAMS = {"account_id": "synthetic", "review": REVIEW, "last_name": "", "bio": ""}


def test_shared_original_raw_table():
    cases = json.loads((Path(__file__).parent / "fixtures/profile_update_raw.json").read_text())
    for case in cases:
        cls = getattr(T, case["type"])
        if case["valid"]:
            value = decode_json(cls, case["raw"])
            encoded = to_wire(value)
            assert encoded == json.loads(case["raw"]), case["name"]
            validate(encoded, f'profile_update.json#/$defs/{case["type"]}')
        else:
            with pytest.raises((DecodeError, ValueError), match="."):
                decode_json(cls, case["raw"])


def test_required_nulls_nested_and_ordinary_profile_unchanged():
    @dataclasses.dataclass
    class Wrapper:
        observations: list[T.ProfileUpdateMetadata]
        final: T.ProfileUpdateProfileParams
    value = Wrapper(observations=[OFF], final=PARAMS)
    expected = {"observations": [OFF], "final": PARAMS}
    assert to_wire(value) == expected
    assert to_wire(to_wire(value)) == expected
    with pytest.raises(DecodeError): to_wire(Wrapper(observations=[OFF], final={**PARAMS, "first_name": None}))
    profile = from_wire(T.Profile, PROFILE)
    assert to_wire(profile) == {k: v for k, v in PROFILE.items() if v is not None}
    legacy = from_wire(T.ProfileUpdateParams, {"account_id": "synthetic", "bio": None, "username": None, "remove_photo": False, "future": True})
    assert to_wire(legacy) == {"account_id": "synthetic", "remove_photo": False}
    # The complete edit text does not overwrite unknown ordinary DTO fields.
    result = {"profile": {**PROFILE, "ext": {"telegram": {"profile_update": META}}}}
    typed = normalize_result(result, profile=False, read_id=41)
    encoded = to_wire(typed)
    assert "last_name" not in encoded["profile"] and encoded["profile"]["ext"]["telegram"]["profile_update"] == META
    # Typed optional status timestamps retain ordinary SDK serialization.
    result["profile"]["status"] = {"state": "online", "until": datetime(2026, 12, 4, tzinfo=UTC)}
    assert to_wire(normalize_result(result, profile=False, read_id=41))["profile"]["status"]["until"].endswith("Z")


def test_raw_envelopes_all_params_and_exact_original_tuple():
    raw = json.dumps({"jsonrpc": "2.0", "id": 42, "method": "profile.update", "params": PARAMS})
    assert profile_request_admission(raw) == (42, True)
    for bad in [raw.replace('"id": 42', '"id":42,"\\u0069d":42'), raw.replace('"params":', '"params":{},"params":'), raw[:-1] + ',"params":{}}', raw.replace('"review":', '"review":null,"review":'), raw.replace('"read_id": 41', '"read_id":4.1e1')]:
        assert profile_request_admission(bad)[1] is False
        with pytest.raises((DecodeError, ValueError)): decode_profile_request(bad)
    response = json.dumps({"jsonrpc": "2.0", "id": 42, "result": ACK})
    assert decode_matching_profile_response(response, 42, REVIEW, "7")["result"] == ACK
    for rid, user in [(41, "7"), (42, "8"), (42, "07"), (True, "7")]:
        with pytest.raises(DecodeError): decode_matching_profile_response(response, rid, REVIEW, user)
    for bad in [response.replace('"profile":', '"profile":null,"profile":'), response.replace('"user_id": "7"', '"user_id":"7","\\u0075ser_id":"7"')]:
        with pytest.raises(DecodeError): decode_profile_response(bad)
    with pytest.raises(DecodeError): decode_profile_result(json.dumps({"profile": PROFILE}))
    with pytest.raises(DecodeError): normalize_result(ACK, profile=True)
    assert to_wire(normalize_result(ACK, profile=True, review=REVIEW))["profile_update"] == ACK["profile_update"]


def test_original_read_metadata_identity_agreement_and_missing_authority():
    request = {"jsonrpc": "2.0", "id": 41, "method": "profile.get", "params": {"account_id": "synthetic"}}
    assert decode_read_request(json.dumps(request)) == request
    for meta in [META, OFF]:
        raw = json.dumps({"jsonrpc": "2.0", "id": 41, "result": {"profile": {**PROFILE, "ext": {"telegram": {"profile_update": meta}}}}})
        assert decode_read_response_metadata(raw, 41).can_edit is meta["can_edit"]
        with pytest.raises(DecodeError): decode_read_response_metadata(raw, 42)
        with pytest.raises(DecodeError): decode_read_response_metadata(raw.replace('"profile_update":', '"profile_update":null,"profile_update":'), 41)
    raw = json.dumps({"jsonrpc": "2.0", "id": 41, "result": {"profile": PROFILE}})
    assert decode_read_response_metadata(raw, 41) is None
    contradiction = {**PROFILE, "first_name": "Other", "ext": {"telegram": {"profile_update": META}}}
    with pytest.raises(DecodeError): decode_read_response_metadata(json.dumps({"jsonrpc": "2.0", "id": 41, "result": {"profile": contradiction}}), 41)


def test_exact_declarations_and_error_detail_keep_generic_fallback_unchanged():
    assert API_VERSION == "1.16.0" and len(METHODS) == 133
    caps = {"profile": True, "profile.edit": {"review_profile": 1, "fields": ["first_name", "last_name", "bio"]}}
    methods = ["profile.get", "profile.update"]
    assert declarations_supported("1.12.0", "1.12.0", caps, methods)
    for bad in ["1.11.0", "2.12.0", "bad"]: assert not declarations_supported(bad, "1.12.0", caps, methods)
    for bad in [True, False, None, {"review_profile": True, "fields": ["first_name", "last_name", "bio"]}, {"review_profile": 1, "fields": ["bio", "last_name", "first_name"]}]:
        assert not declarations_supported("1.12.0", "1.12.0", {**caps, "profile.edit": bad}, methods)
    detail = {"version": 1, **REVIEW, "phase": "server_refused", "retry_safe": False}
    error = {"code": -32602, "message": "Profile update was refused.", "data": {"code": "INVALID_PARAMS", "profile_update": detail}}
    assert PluginError.from_wire(error).profile_update_detail().read_id == 41
    raw = json.dumps({"jsonrpc": "2.0", "id": 42, "error": error})
    assert decode_matching_refusal_response(raw, 42, REVIEW)["error"] == error
    for bad in [raw.replace('-32602', '-32005'), raw.replace('"read_id": 41', '"read_id":42'), raw.replace('"retry_safe": false', '"retry_safe":true'), raw.replace('"data":', '"data":null,"data":')]:
        with pytest.raises(DecodeError): decode_matching_refusal_response(bad, 42, REVIEW)
    assert PluginError.from_wire({"code": -32602, "message": "ordinary"}).profile_update_detail() is None


def test_actual_connection_admission_and_original_result_validation():
    async def run():
        replies, calls = [], []
        result = ACK
        async def write(frame): replies.append(json.loads(frame))
        async def handler(ctx): calls.append(ctx.method); return result
        conn = Connection(asyncio.StreamReader(), write, handler)
        try:
            raw = json.dumps({"jsonrpc": "2.0", "id": 42, "method": "profile.update", "params": PARAMS})
            await conn._dispatch((raw[:-1] + ',"params":{}}').encode())
            assert not calls and "error" in replies[-1]
            for value, valid in [(ACK, True), ({"profile": PROFILE}, False), ({**ACK, "profile_update": {"version": 1, **REVIEW, "read_id": 42}}, False), ({**ACK, "extra": None}, False)]:
                result = value
                await conn._dispatch(raw.encode()); await conn.finish_inflight(1)
                assert ("result" in replies[-1]) is valid
            for meta in [META, OFF]:
                result = {"profile": {**PROFILE, "ext": {"telegram": {"profile_update": meta}}}}
                await conn._dispatch(json.dumps({"jsonrpc": "2.0", "id": 41, "method": "profile.get", "params": {"account_id": "synthetic"}}).encode())
                await conn.finish_inflight(1)
                assert replies[-1]["result"]["profile"]["ext"]["telegram"]["profile_update"] == meta
        finally:
            await conn.finish_inflight(1)
            conn.closed = True
            assert not conn._inflight
    asyncio.run(run())
