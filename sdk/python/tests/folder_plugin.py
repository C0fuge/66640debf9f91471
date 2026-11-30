"""Synthetic folder wire fixture, never a native account or a folder implementation."""

import sys

from contact_hub_sdk import NotSupported, from_wire, method, to_wire, types as T
from echo_plugin import Echo

MODE = sys.argv[1] if len(sys.argv) > 1 else "raw"
RAW = {"id": "2", "title": "Literal folder", "kind": "chatlist", "matching": "telegram", "is_shared": None}


def folder():
    if MODE == "bad":
        return {**RAW, "is_shared": 0}
    if MODE in ("typed", "encoded"):
        return from_wire(T.Folder, RAW)
    return dict(RAW)


class FolderEcho(Echo):
    calls = 0

    def get_capabilities(self):
        caps = super().get_capabilities()
        version = self.core_api_version
        if version is not None and version[0] == 1 and version[1] >= 3:
            # Synthetic create-result transport coverage needs its real frozen
            # gate too. This does not enable a native folder mutation feature.
            caps.update({"folders": True, "folders.matching": True, "folders.manage": True})
        return caps

    async def on_account_start(self, account):
        await account.status("connected")
        if "folders" in self.get_capabilities():
            # Emitted in the start hook: it must remain a queued notification even
            # when ack=True, and raw nested Folder dictionaries need normalization.
            await account.folders_synced([dict(RAW)], ack=True)

    @method("folders.list")
    async def folders_list(self, account, params):
        self.calls += 1
        value = {"folders": [folder()], "future": {"null_omitted": None, "kept": True}}
        if MODE in ("typed", "typed-raw", "encoded", "typed-raw-encoded"):
            value = T.FoldersListResult(folders=[folder()])
        if MODE == "known-encoded":
            value = from_wire(T.FoldersListResult, value)
        if MODE in ("encoded", "known-encoded", "typed-raw-encoded", "untyped-encoded"):
            value = to_wire(value)
        return value

    @method("folders.create")
    async def folders_create(self, account, params):
        self.calls += 1
        if params.title == "ack":
            await account.folders_synced([folder()], ack=True)
        else:
            await account.folders_synced([folder()])
        value = {"folder": folder(), "unknown_omitted": None, "future": True}
        if MODE in ("typed", "typed-raw", "encoded", "typed-raw-encoded"):
            value = T.FoldersCreateResult(folder=folder())
        if MODE == "known-encoded":
            value = from_wire(T.FoldersCreateResult, value)
        return to_wire(value) if MODE in ("encoded", "known-encoded", "typed-raw-encoded") else value

    @method("folders.rename")
    async def rename(self, account, params):
        raise NotSupported(capability="folders")

    @method("folders.delete")
    async def delete(self, account, params):
        raise NotSupported(capability="folders")

    @method("folders.set_chats")
    async def set_chats(self, account, params):
        raise NotSupported(capability="folders")

    @method("folders.set_rules")
    async def set_rules(self, account, params):
        raise NotSupported(capability="folders")

    @method("x-echo.folder_calls")
    async def folder_calls(self, account, params):
        return {"calls": self.calls}


if __name__ == "__main__":
    FolderEcho().run()
