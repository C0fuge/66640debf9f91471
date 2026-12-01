"""Frozen Timestamp validation must not depend on optional format packages."""

from copy import deepcopy

import pytest
from jsonschema import Draft202012Validator

from conftest import format_checker, validate


@pytest.mark.parametrize("value", [
    "2024-02-29T23:59:59Z",
    "2000-02-29T00:00:00.123456789Z",
    "2026-12-02T13:20:30.001+03:00",
    "2026-12-02T10:20:30-03:30",
    "2026-12-02T10:20:30+23:59",
    "2026-12-02T10:20:30-00:00",
])
def test_frozen_timestamp_accepts_calendar_dates_fractions_and_offsets(value):
    validate(value, "common.json#/$defs/Timestamp")


@pytest.mark.parametrize("value", [
    "2026-13-02T10:20:30Z",
    "2026-02-29T10:20:30Z",
    "2100-02-29T10:20:30Z",
    "2026-12-02T24:00:00Z",
    "2026-12-02T10:20:30+24:00",
    "2026-12-02T10:20:30+00:60",
    "2026-12-02T10:20:30",
    "2026-12-02T10:20:30.001",
    "2026-12-02 10:20:30Z",
    None,
    123,
])
def test_frozen_timestamp_rejects_invalid_calendar_naive_and_bad_offsets(value):
    with pytest.raises(AssertionError):
        validate(value, "common.json#/$defs/Timestamp")


def test_format_checker_adds_missing_datetime_without_changing_other_formats(monkeypatch):
    baseline = deepcopy(Draft202012Validator.FORMAT_CHECKER)
    baseline.checkers.pop("date-time", None)
    before = baseline.checkers.copy()
    monkeypatch.setattr(Draft202012Validator, "FORMAT_CHECKER", baseline)
    checker = format_checker.__wrapped__()

    assert checker.conforms("2024-02-29T10:20:30.123+03:00", "date-time")
    assert not checker.conforms("2026-13-02T10:20:30Z", "date-time")
    assert {key: value for key, value in checker.checkers.items() if key != "date-time"} == before
    assert baseline.checkers == before
    assert checker.conforms("127.0.0.1", "ipv4")
    assert not checker.conforms("999.0.0.1", "ipv4")
