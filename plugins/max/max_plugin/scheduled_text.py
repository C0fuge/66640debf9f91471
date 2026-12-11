"""One original delayed MAX text send, using the locked native wire models."""
from datetime import UTC, datetime, timedelta
from time import time_ns

from contact_hub_sdk import InvalidParams, PluginError

EPOCH = datetime(1970, 1, 1, tzinfo=UTC)


def supported() -> bool:
    try:
        from pymax import __version__
        from pymax.api.messages import payloads
        from pymax.types.domain.message import DelayedAttributes, Message
    except ImportError:
        return False
    return (__version__ == "2.5.0" and "delayed_attributes" in Message.model_fields
            and set(payloads.DelayedAttributes.model_fields) == {"time_to_fire", "notify_sender"}
            and set(DelayedAttributes.model_fields) == {"time_to_fire", "notify_sender", "notify_opponents"})


def deadline(value: datetime) -> int:
    error = InvalidParams("Use a concrete whole-second future scheduled time", field="schedule_at")
    if value.tzinfo is None or value.utcoffset() is None:
        raise error
    try:
        elapsed = value - EPOCH
    except OverflowError:
        raise error from None
    millis = (elapsed.days * 86400 + elapsed.seconds) * 1000
    if elapsed.microseconds or not 0 < millis < 2**63:
        raise error
    return millis


def require_future(millis: int) -> None:
    if millis * 1_000_000 < time_ns() + 60_000_000_000:
        raise InvalidParams("Choose a scheduled time at least one minute ahead", field="schedule_at")


def fire_time(millis: int) -> datetime:
    return EPOCH + timedelta(milliseconds=millis)


def require_response(frame, millis: int) -> dict:
    from pymax.api.response import require_payload_dict
    from pymax.protocol import Command, InboundFrame, Opcode

    # The original pending resolver binds the sequence and command but not the opcode.
    if (type(frame) is not InboundFrame or frame.opcode != Opcode.MSG_SEND
            or frame.cmd != Command.RESPONSE or frame.seq is None):
        raise PluginError("MAX returned an unrelated scheduled send response")
    row = require_payload_dict(frame)
    observed = row.get("delayedAttributes")
    if (not isinstance(observed, dict) or type(observed.get("timeToFire")) is not int
            or observed["timeToFire"] != millis or observed.get("notifySender") is not True
            or type(observed.get("notifyOpponents")) is not bool
            or any(key in observed for key in ("time_to_fire", "notify_sender", "notify_opponents"))):
        raise PluginError("MAX did not confirm the requested scheduled time")
    return row
