"""Synthetic MAX folder list and exact manual write controls."""
import asyncio
from types import SimpleNamespace

import pytest
from contact_hub_sdk import PluginError
from pymax.protocol import Opcode

from max_plugin import folders
from test_account_groups import adapter


ID = "00000000-0000-4000-8000-000000000001"
OTHER = "00000000-0000-4000-8000-000000000002"
MANUAL = {"id": ID, "title": "Fixture folder", "include": [-10, -20], "favorites": [-20], "emoji": "❤"}
DYNAMIC = {"id": OTHER, "title": "Fixture dynamic folder", "include": [-30], "filters": [12]}


def test_exact_order_reads_manual_rosters_but_marks_dynamic_membership_unavailable():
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
        assert manual.ext["max"] == {"manual": True, "membership_supported": True}
        assert dynamic.chat_ids is None and dynamic.ext["max"] == {"manual": False, "membership_supported": False}
        assert calls == [(Opcode.FOLDERS_GET, {"folderSync": 0}), (Opcode.FOLDERS_GET_BY_ID, {"folderIds": [ID]})]

    asyncio.run(run())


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
