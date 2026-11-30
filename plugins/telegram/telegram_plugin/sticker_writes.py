"""Finite negative cross-write admission; records never leave the native runtime."""
from contact_hub_sdk import errors as rpc


def writers(plugin):
    if not hasattr(plugin, "_sticker_writers"):
        plugin._sticker_writers = {}
    return plugin._sticker_writers


def available(plugin, account):
    active = writers(plugin)
    if account.id in active or len(active) >= 4:
        raise rpc.Unavailable("Another sticker write is active.")


def readable(plugin, account):
    record = writers(plugin).get(account.id)
    if record is not None and record.method != "stickers.send":
        raise rpc.Unavailable("A sticker collection change is still active.")


class Record:
    def __init__(self, plugin, account, client, catalog, caps, method, state):
        self.plugin, self.account, self.client, self.catalog = plugin, account, client, catalog
        self.account_id, self.caps, self.method, self.state = account.id, caps, method, state
        self.me, self.task = catalog.me, None

    def reserve(self):
        available(self.plugin, self.account)
        writers(self.plugin)[self.account_id] = self
        if self.method != "stickers.send":
            self.catalog.invalidate_public(self)

    def check(self):
        if (writers(self.plugin).get(self.account_id) is not self
                or self.plugin.accounts.get(self.account_id) is not self.account
                or self.account.id != self.account_id or not self.account.running
                or self.account.state != "connected" or self.account.data.get("client") is not self.client
                or self.account.data.get("sticker_catalog") is not self.catalog
                or self.plugin.capabilities is not self.caps or self.catalog.me != self.me):
            raise rpc.Unavailable("The original sticker writer is no longer available.")
        self.catalog.check()

    def release(self):
        if self.catalog.writer is self:
            self.catalog.writer = None
        if writers(self.plugin).get(self.account_id) is self:
            del writers(self.plugin)[self.account_id]
