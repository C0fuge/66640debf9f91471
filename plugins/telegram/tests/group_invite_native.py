"""Synthetic bearer strings only; actual pinned request/reply codec fixtures."""
import copy

from telethon import functions, types as tl

from group_metadata_native import Native, GroupMetadataStub, codec
from stub import NOW

# These deliberately synthetic values never identify a live invitation.
OLD = "https://t.me/+CH_FAKE_INVITE_ORIGINAL_000"
NEW = "https://t.me/joinchat/CH_FAKE_INVITE_REPLACEMENT_000"
EDIT = functions.messages.EditExportedChatInviteRequest
FORBIDDEN = (functions.messages.ExportChatInviteRequest,
             functions.messages.DeleteExportedChatInviteRequest,
             functions.messages.GetExportedChatInvitesRequest,
             functions.messages.GetChatInviteImportersRequest)


def exported(url=OLD, *, revoked=False):
    return tl.ChatInviteExported(url, 100, NOW, permanent=True, revoked=revoked)


class InviteNative(Native):
    def __init__(self, kind="supergroup"):
        super().__init__(kind)
        self.full.exported_invite = exported()

    async def __call__(self, request):
        assert type(request) not in FORBIDDEN, "No export, enumeration or fallback is authorized"
        if type(request) is not EDIT:
            return await super().__call__(request)
        request = codec(request)
        self.calls.append(request)
        if self.request_hook is not None:
            await self.request_hook(request)
        assert request.peer == self.peer and request.link == OLD and request.revoked is True
        assert all(getattr(request, name) is None for name in ("expire_date", "usage_limit", "request_needed", "title"))
        if self.reject is not None:
            raise self.reject
        old = copy.deepcopy(self.full.exported_invite)
        old.revoked = True
        self.full.exported_invite = exported(NEW)
        reply = codec(tl.messages.ExportedChatInviteReplaced(old, copy.deepcopy(self.full.exported_invite), []))
        if self.after_write is not None:
            self.after_write(self)
        return self.reply_hook(reply) if self.reply_hook is not None else reply


class GroupInviteStub(GroupMetadataStub):
    def __init__(self, *args):
        super().__init__(*args)
        self.group_metadata = InviteNative({231: "basicGroup", 232: "supergroup", 233: "broadcast"}.get(self.mode, "supergroup"))

    async def __call__(self, request):
        assert type(request) not in FORBIDDEN
        if type(request) is EDIT:
            return await self.group_metadata(request)
        return await super().__call__(request)
