"""Verify the new shapes normalized by the immutable earlier snapshots."""
import ast
import json
from pathlib import Path

from contact_hub_sdk import types as dto
from contact_hub_sdk.registry import METHODS
from contact_hub_sdk.wire import from_wire, to_wire
from sign_out_frozen import (
    LIVE_EVENT_CLASSES,
    LIVE_FIELD,
    STORIES_PARAMS_CLASS,
    STORIES_PARAMS_RUST,
    STORIES_PARAMS_SCHEMA,
)


def test_story_selection_is_exactly_additive():
    root = Path(__file__).resolve().parents[3]
    defs = json.loads((root / "schemas/methods/contacts.json").read_text())["$defs"]
    assert defs["stories.list.params"] == STORIES_PARAMS_SCHEMA
    python = ast.parse((root / "sdk/python/src/contact_hub_sdk/types.py").read_text())
    candidates = [node for node in python.body if isinstance(node, ast.ClassDef) and node.name == "StoriesListParams"]
    assert [ast.dump(node, include_attributes=False) for node in candidates] == [STORIES_PARAMS_CLASS]
    rust = (root / "crates/ch-protocol/src/methods.rs").read_text()
    assert rust.count(STORIES_PARAMS_RUST) == 1

    method = METHODS["stories.list"]
    assert method.params is dto.StoriesListParams
    assert method.result is dto.StoriesListResult
    base = {"account_id": "demo", "user_id": "42"}
    for params in (base, {**base, "story_id": "7"}):
        assert to_wire(from_wire(method.params, params)) == params


def test_notification_live_fields_are_optional_false_booleans():
    root = Path(__file__).resolve().parents[3]
    defs = json.loads((root / "schemas/events.json").read_text())["$defs"]
    python = ast.parse((root / "sdk/python/src/contact_hub_sdk/types.py").read_text())
    classes = {node.name: node for node in python.body if isinstance(node, ast.ClassDef)}
    payloads = {
        "messages.upsert": {"account_id": "demo", "messages": []},
        "reaction.changed": {"account_id": "demo", "chat_id": "42", "message_id": "7", "reactions": []},
        "message.edited": {"account_id": "demo", "message": {
            "id": "7", "chat_id": "42", "direction": "in", "sent_at": "2026-01-01T00:00:00Z"
        }},
        "read.outbox": {"account_id": "demo", "chat_id": "42", "max_message_id": "7"},
        "presence": {"account_id": "demo", "user_id": "7", "chat_id": "42", "action": "typing"},
    }
    for event, name in LIVE_EVENT_CLASSES.items():
        assert "live" not in defs[event]["required"]
        description = (
            "True only for a live platform callback; false for snapshots, history and action results. A hint, not notification authority."
            if event in {"messages.upsert", "reaction.changed"}
            else "True only for a current live platform callback."
        )
        assert defs[event]["properties"]["live"] == {
            "type": "boolean",
            "default": False,
            "description": description,
        }
        assert ast.dump(classes[name].body[1], include_attributes=False) == LIVE_FIELD
        assert from_wire(getattr(dto, name), payloads[event]).live is False
        assert from_wire(getattr(dto, name), {**payloads[event], "live": True}).live is True
