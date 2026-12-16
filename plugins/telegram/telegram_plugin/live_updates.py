"""Notification provenance at the locked Telethon 1.46.0 MessageBox boundary.

Socket processing and recovered account/channel differences converge before
callbacks. Tag their original update objects first, including buffered gap
objects, so a later socket flush cannot promote recovered history to live data.
This changes no Telegram state, catch-up, update ordering or ingestion behavior.
"""
from datetime import UTC, datetime, timedelta

from telethon import __version__, types as tl
from telethon._updates.messagebox import MessageBox

_MARK = "_contact_hub_socket_update"
_READY = "desktop_updates_ready"
_TYPING_ORIGIN = "_contact_hub_typing_origin"
_ACTIVITY_ORIGIN = "_contact_hub_activity_origin"
TYPING_UPDATES = (tl.UpdateUserTyping, tl.UpdateChatUserTyping, tl.UpdateChannelUserTyping)
ACTIVITY_UPDATES = (tl.UpdateUserStatus, tl.UpdateEditMessage, tl.UpdateReadHistoryOutbox)


def _mark(updates, live):
    for update in updates:
        setattr(update, _MARK, live)


class NotificationMessageBox:
    """Delegate all state to the original MessageBox; intercept only its outputs."""

    def __init__(self, original):
        self._original = original
        self.typing_owner = None

    def __getattr__(self, name):
        return getattr(self._original, name)

    def process_updates(self, updates, chat_hashes, result):
        values = getattr(updates, "updates", None) or [updates.update if isinstance(updates, tl.UpdateShort) else updates]
        _mark(values, True)
        account = self.typing_owner
        origin = None
        if (account is not None and account.running and account.state == "connected"
                and account.data.get("sign_out_retiring") is None):
            origin = account.data.get(_READY)
        for update in values:
            if type(update) in TYPING_UPDATES:
                setattr(update, _TYPING_ORIGIN, (origin, datetime.now(UTC) + timedelta(seconds=6)))
            elif type(update) in ACTIVITY_UPDATES:
                setattr(update, _ACTIVITY_ORIGIN, origin)
        # Do not mark the result list: it can contain a recovered update buffered
        # by an earlier difference, whose original False tag must survive.
        return self._original.process_updates(updates, chat_hashes, result)

    def apply_difference(self, diff, chat_hashes):
        _mark(getattr(diff, "other_updates", None) or [], False)
        result = self._original.apply_difference(diff, chat_hashes)
        _mark(result[0], False)
        return result

    def apply_channel_difference(self, request, diff, chat_hashes):
        _mark(getattr(diff, "other_updates", None) or [], False)
        result = self._original.apply_channel_difference(request, diff, chat_hashes)
        _mark(result[0], False)
        return result


def install(client):
    # Unknown versions preserve synchronization but cannot assert live origin.
    if __version__ == "1.46.0" and type(getattr(client, "_message_box", None)) is MessageBox:
        client._message_box = NotificationMessageBox(client._message_box)



def bind_typing_owner(account, client):
    box = getattr(client, "_message_box", None)
    if type(box) is NotificationMessageBox and box.typing_owner is None:
        box.typing_owner = account


def typing_expiry(account, update):
    observed = getattr(update, _TYPING_ORIGIN, None)
    if observed is not None:
        origin, expires_at = observed
        if observation(account, update) is origin and is_current(account, origin) and datetime.now(UTC) < expires_at:
            return expires_at
    return None


def activity_is_live(account, update):
    """Only original socket input received in this ready interval can record activity."""
    origin = getattr(update, _ACTIVITY_ORIGIN, None)
    return getattr(update, _MARK, False) is True and is_current(account, origin)


def pause(account):
    account.data.pop(_READY, None)


def activate(account):
    account.data[_READY] = object()


def observation(account, update):
    """Capture connection readiness without granting lifecycle authority."""
    if getattr(account, "state", None) == "connected" and getattr(update, _MARK, False) is True:
        return account.data.get(_READY)
    return None


def is_current(account, observation):
    return observation is not None and getattr(account, "state", None) == "connected" and account.data.get(_READY) is observation
