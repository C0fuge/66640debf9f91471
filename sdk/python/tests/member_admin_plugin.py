"""Synthetic API1.6 transport fixture; no platform or native admin work."""

import sys
from dataclasses import dataclass

from contact_hub_sdk import from_wire, method, to_wire, types as T
from echo_plugin import Echo

MODE = sys.argv[1] if len(sys.argv) > 1 else "raw"


@dataclass
class PreviewWrapper:
    preview: T.MembersPreviewAdminResult


@dataclass
class NestedPreviewWrapper:
    inner: PreviewWrapper


@dataclass
class PreviewContainers:
    previews: list[T.MembersPreviewAdminResult]
    by_name: dict[str, T.MembersPreviewAdminResult]


class PreviewEcho(Echo):
    calls = 0
    setter_calls = 0

    def get_capabilities(self):
        caps = {**super().get_capabilities(), "members": True, "members.admin": True}
        version = self.core_api_version
        if version is not None and version[0] == 1 and version[1] >= 6:
            caps["members.admin.preview"] = True
        return caps

    @method("members.list")
    async def members_list(self, account, params):
        return T.MembersListResult(members=[])

    @method("members.set_admin")
    async def members_admin(self, account, params):
        # Exercise the unchanged Empty wrapper; never perform a mutation.
        self.setter_calls += 1
        return T.MembersSetAdminResult()

    @method("members.preview_admin")
    async def preview(self, account, params):
        self.calls += 1
        value = {"chat_id": params.chat_id, "user_id": params.user_id, "title": None,
                 "user_label": None, "kind": None, "state": "unavailable", "rights": None, "grantable": None, "rank": None,
                 "can_set": False, "can_demote": False}
        if MODE in ("member", "admin", "ranked", "demotable"):
            rights = dict.fromkeys(("change_info", "delete_messages", "ban_users", "invite_users",
                "pin_messages", "add_admins", "manage_call", "manage_topics"), False)
            value.update(title="Group", user_label="Person", kind="supergroup",
                state="member" if MODE == "member" else "admin", grantable=rights,
                rights=None if MODE == "member" else rights,
                rank="tag" if MODE == "ranked" else "" if MODE == "admin" else None,
                can_set=True, can_demote=MODE == "demotable")
        if MODE == "missing":
            value.pop("title")
        elif MODE == "extra":
            value["dry_run"] = None
        elif MODE == "bad-bool":
            value["can_set"] = 0
        elif MODE == "bad-enum":
            value["state"] = "future"
        elif MODE == "none":
            return None
        if MODE in ("bad-rights", "missing-right", "extra-right"):
            value["rights"] = dict.fromkeys(("change_info", "delete_messages", "ban_users", "invite_users",
                "pin_messages", "add_admins", "manage_call", "manage_topics"), False)
            if MODE == "bad-rights":
                value["rights"]["add_admins"] = 1
            elif MODE == "missing-right":
                value["rights"].pop("add_admins")
            else:
                value["rights"]["other"] = True
        if MODE == "wrapper":
            return to_wire(PreviewWrapper(preview=value))["preview"]
        if MODE == "known-wrapper":
            return to_wire(from_wire(PreviewWrapper, {"preview": value}))["preview"]
        if MODE == "nested-wrapper":
            return to_wire(NestedPreviewWrapper(inner=PreviewWrapper(preview=value)))["inner"]["preview"]
        if MODE == "container-wrapper":
            return to_wire(PreviewContainers(previews=[value], by_name={"selected": value}))["by_name"]["selected"]
        if MODE in ("typed", "encoded"):
            value = T.MembersPreviewAdminResult(**value)
        elif MODE == "known-encoded":
            value = from_wire(T.MembersPreviewAdminResult, value)
        if MODE in ("encoded", "known-encoded", "lossy-untyped"):
            value = to_wire(value)
        return value

    @method("x-echo.setter_calls")
    async def mutation_calls(self, account, params):
        return {"calls": self.setter_calls}

    @method("x-echo.preview_calls")
    async def preview_calls(self, account, params):
        return {"calls": self.calls}


if __name__ == "__main__":
    PreviewEcho().run()
