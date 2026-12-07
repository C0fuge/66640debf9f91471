"""Synthetic MAX folder list and exact manual write controls."""
import asyncio
from types import SimpleNamespace

import pytest
from contact_hub_sdk import InvalidParams, PluginError
from pymax.protocol import Opcode

from max_plugin import folders
from test_account_groups import adapter


ID = "00000000-0000-4000-8000-000000000001"
OTHER = "00000000-0000-4000-8000-000000000002"
MANUAL = {"id": ID, "title": "Fixture folder", "include": [-10, -20], "favorites": [-20], "emoji": "❤"}
DYNAMIC = {"id": OTHER, "title": "Fixture dynamic folder", "include": [-30], "favorites": [-40], "filters": [11, 3, 0]}


def test_exact_order_preserves_dynamic_filters_and_independent_favorites():
    async def run():
        calls = []

        async def invoke(opcode, payload):
            calls.append((opcode, payload))
            if opcode == Opcode.FOLDERS_GET:
                return SimpleNamespace(payload={"folderSync": 231, "foldersOrder": ["all.chat.folder", ID, OTHER],
                                                "folders": [DYNAMIC]})
            return SimpleNamespace(payload={"folders": [MANUAL]})

        manual, dynamic = await folders.list_folders(adapter(invoke))
        assert manual.chat_ids == ["-10", "-20"] and manual.rules.pinned_chat_ids == ["-20"]
        assert manual.ext["max"]["manual"] and manual.ext["max"]["membership_supported"]
        assert manual.ext["max"]["rules_review"]["rules"] == {
            "includeKinds": [], "excludeRead": False, "excludeMuted": False}
        assert dynamic.chat_ids == ["-30"] and dynamic.rules.pinned_chat_ids == ["-40"]
        assert not dynamic.ext["max"]["manual"] and dynamic.ext["max"]["membership_supported"]
        assert dynamic.ext["max"]["filters"] == [0, 3, 11]
        assert dynamic.ext["max"]["rules_review"]["rules"] == {
            "includeKinds": ["groups"], "excludeRead": True, "excludeMuted": True}
        assert calls == [(Opcode.FOLDERS_GET, {"folderSync": 0}), (Opcode.FOLDERS_GET_BY_ID, {"folderIds": [ID]})]

    asyncio.run(run())


@pytest.mark.parametrize("patch", [{"filters": [11, 11]}, {"filters": [True]}, {"filters": [15]},
                                   {"filterSubjects": {"13": [-1]}}, {"options": [6]}, {"exclude": [-30]}])
def test_unknown_dynamic_definitions_do_not_project_as_empty_folders(patch):
    dynamic = folders.project(dict(DYNAMIC, **patch))
    assert dynamic.chat_ids is None and dynamic.rules is None
    assert dynamic.ext["max"] == {"manual": False, "membership_supported": False}


@pytest.mark.parametrize("corruption", [None, "foreign", "roster", "rules"])
def test_dynamic_rules_confirm_exact_definition_and_reject_stale_revision(corruption):
    async def run():
        row = dict(DYNAMIC, updateTime=7, emoji="❤")
        calls = []
        sent = []

        async def invoke(opcode, payload):
            calls.append((opcode, payload))
            if opcode == Opcode.FOLDERS_GET_BY_ID:
                return SimpleNamespace(payload={"folders": [row]})
            assert sent == [True]
            result = dict(payload, updateTime=8)
            if corruption == "foreign":
                result["id"] = ID
            if corruption == "roster":
                result["favorites"] = []
            if corruption == "rules":
                result["filters"] = [8]
            return SimpleNamespace(payload={"folder": result})

        value = adapter(invoke)
        digest = folders.project(row).ext["max"]["rules_review"]["proof"]
        rules = folders.requested_filters({"include_kinds": ["contacts", "channels"],
                                          "exclude_read": False, "exclude_muted": True})
        row["updateTime"] = 8
        with pytest.raises(InvalidParams, match="changed"):
            await folders.set_rules(value, OTHER, rules, digest, lambda: sent.append(True))
        assert not sent and len(calls) == 1
        row["updateTime"] = 7
        write = folders.set_rules(value, OTHER, rules, digest, lambda: sent.append(True))
        if corruption is None:
            await write
        else:
            with pytest.raises(PluginError, match="confirm"):
                await write
        assert sent == [True]
        assert calls[-1] == (Opcode.FOLDERS_UPDATE, dict(DYNAMIC, emoji="❤", filters=[2, 8, 11]))

    asyncio.run(run())


def test_registered_folder_rules_handler_requires_a_fresh_max_review(core_factory):
    from test_wire import sign_in

    core = core_factory()
    core.start()
    core.event("status", state="auth_required")
    sign_in(core)
    params = {"account_id": "max", "folder_id": ID,
              "rules": {"include_kinds": ["channels"], "exclude_read": True, "exclude_muted": False}}
    assert core.error("folders.set_rules", params)["data"]["code"] == "INVALID_PARAMS"
    assert core.error("folders.set_rules", dict(params, **{"x-max-folder-proof": "0" * 64},
                                                rules={**params["rules"], "exclude_archived": True}))["data"]["code"] == "INVALID_PARAMS"


@pytest.mark.parametrize("foreign", [False, True])
def test_folder_delta_preserves_other_current_fields_and_rejects_a_foreign_receipt(foreign):
    async def run():
        calls = []

        async def invoke(opcode, payload):
            calls.append((opcode, payload))
            if opcode == Opcode.FOLDERS_GET_BY_ID:
                return SimpleNamespace(payload={"folders": [MANUAL]})
            return SimpleNamespace(payload={"folder": dict(payload, id=OTHER if foreign else ID)})

        op = folders.write(adapter(invoke), ID, lambda: None, add=[-30], remove=[-10])
        if foreign:
            with pytest.raises(PluginError, match="folder definition"):
                await op
        else:
            assert (await op).chat_ids == ["-20", "-30"]
        assert calls == [(Opcode.FOLDERS_GET_BY_ID, {"folderIds": [ID]}),
                         (Opcode.FOLDERS_UPDATE, dict(MANUAL, include=[-20, -30]))]

    asyncio.run(run())
