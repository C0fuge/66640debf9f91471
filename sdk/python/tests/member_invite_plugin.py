"""Synthetic API1.4 transport fixture; no platform or native invitation work."""

import sys

from contact_hub_sdk import from_wire, method, to_wire, types as T
from echo_plugin import Echo

MODE = sys.argv[1] if len(sys.argv) > 1 else "raw"


class PreviewEcho(Echo):
    calls = 0

    def get_capabilities(self):
        caps = {**super().get_capabilities(), "members": True, "members.invite": True}
        version = self.core_api_version
        if version is not None and version[0] == 1 and version[1] >= 4:
            caps["members.invite.preview"] = True
        return caps

    @method("members.list")
    async def members_list(self, account, params):
        return T.MembersListResult(members=[])

    @method("members.invite")
    async def members_invite(self, account, params):
        # Exercise the unchanged failed-user wrapper; never perform a mutation.
        return T.MembersInviteResult(failed=params.user_ids)

    @method("members.preview_invite")
    async def preview(self, account, params):
        self.calls += 1
        value = {"chat_id": params.chat_id, "user_id": params.user_id, "title": None,
                 "user_label": None, "kind": None, "eligibility": "unavailable", "can_invite": False}
        if MODE == "missing":
            value.pop("title")
        elif MODE == "extra":
            value["dry_run"] = None
        elif MODE == "bad-bool":
            value["can_invite"] = 0
        elif MODE == "bad-enum":
            value["eligibility"] = "future"
        elif MODE == "none":
            return None
        if MODE in ("typed", "encoded"):
            value = T.MembersPreviewInviteResult(**value)
        elif MODE == "known-encoded":
            value = from_wire(T.MembersPreviewInviteResult, value)
        if MODE in ("encoded", "known-encoded", "lossy-untyped"):
            value = to_wire(value)
        return value

    @method("x-echo.preview_calls")
    async def preview_calls(self, account, params):
        return {"calls": self.calls}


if __name__ == "__main__":
    PreviewEcho().run()
