"""Synthetic API1.7 transport fixture; no platform or native answer authority."""

import sys
from dataclasses import dataclass

from contact_hub_sdk import from_wire, method, to_wire, types as T
from echo_plugin import Echo

MODE = sys.argv[1] if len(sys.argv) > 1 else "raw"


@dataclass
class PreviewWrapper:
    preview: T.JoinRequestsPreviewAnswerResult


@dataclass
class NestedPreviewWrapper:
    inner: PreviewWrapper


@dataclass
class PreviewContainers:
    previews: list[T.JoinRequestsPreviewAnswerResult]
    by_name: dict[str, T.JoinRequestsPreviewAnswerResult]


class PreviewEcho(Echo):
    calls = 0
    setter_calls = 0

    def get_capabilities(self):
        caps = {**super().get_capabilities(), "join_requests": True}
        version = self.core_api_version
        if version is not None and version[0] == 1 and version[1] >= 7:
            caps["join_requests.preview"] = True
        return caps

    @method("join_requests.list")
    async def requests_list(self, account, params):
        return T.JoinRequestsListResult(requests=[])

    @method("join_requests.answer")
    async def answer(self, account, params):
        # Exercise only the frozen Empty wrapper; no real answer is performed.
        self.setter_calls += 1
        return T.JoinRequestsAnswerResult()

    @method("join_requests.preview_answer")
    async def preview(self, account, params):
        self.calls += 1
        value = {"chat_id": params.chat_id, "user_id": params.user_id, "title": None,
                 "user_label": None, "kind": None, "state": "unavailable", "requested_at": None,
                 "about": None, "can_approve": False, "can_decline": False}
        if MODE in ("pending", "already_member", "empty-about"):
            value.update(title="Group", user_label="Person", kind="supergroup",
                         state="already_member" if MODE == "already_member" else "pending",
                         requested_at="2026-12-02T10:20:30.000Z",
                         about="" if MODE == "empty-about" else "Literal request bio",
                         can_approve=MODE != "already_member", can_decline=MODE != "already_member")
        if MODE == "missing":
            value.pop("requested_at")
        elif MODE == "extra":
            value["proof"] = None
        elif MODE == "bad-bool":
            value["can_approve"] = 0
        elif MODE == "bad-decline":
            value["can_decline"] = "false"
        elif MODE == "bad-enum":
            value["state"] = "future"
        elif MODE == "bad-date":
            value["requested_at"] = 123
        elif MODE == "bad-about":
            value["about"] = {}
        elif MODE == "none":
            return None
        if MODE == "wrapper":
            return to_wire(PreviewWrapper(preview=value))["preview"]
        if MODE == "known-wrapper":
            return to_wire(from_wire(PreviewWrapper, {"preview": value}))["preview"]
        if MODE == "nested-wrapper":
            return to_wire(NestedPreviewWrapper(inner=PreviewWrapper(preview=value)))["inner"]["preview"]
        if MODE == "container-wrapper":
            return to_wire(PreviewContainers(previews=[value], by_name={"selected": value}))["by_name"]["selected"]
        if MODE in ("typed", "encoded"):
            value = T.JoinRequestsPreviewAnswerResult(**value)
        elif MODE == "known-encoded":
            value = from_wire(T.JoinRequestsPreviewAnswerResult, value)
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
