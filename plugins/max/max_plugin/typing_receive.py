"""Typing provenance and original service fields at the locked PyMax receive boundary."""
from dataclasses import dataclass
from datetime import UTC, datetime, timedelta
from time import monotonic

from . import service_receive

_MAX_AGE = 6
_MARK = "_contact_hub_typing_receive"


@dataclass(frozen=True)
class _Observation:
    owner: object
    connection: object
    self_id: int
    scope: tuple[int, int]
    deadline: float
    expires_at: datetime


def _scope(frame):
    from pymax.protocol import Command, InboundFrame, Opcode

    if (type(frame) is not InboundFrame or frame.opcode != Opcode.NOTIF_TYPING
            or frame.cmd != Command.REQUEST):
        return None
    payload = frame.payload
    # The pinned notification proves only chat and composer IDs.
    if type(payload) is not dict or set(payload) != {"chatId", "userId"}:
        return None
    chat, sender = payload["chatId"], payload["userId"]
    if (type(chat) is not int or chat == 0 or not -(2**63) <= chat < 2**63
            or type(sender) is not int or not 0 < sender < 2**63):
        return None
    return chat, sender


class TypingReceive:
    def __init__(self, client, ready, self_id):
        self._client = client
        self._ready = ready
        self._self_id = self_id
        self._owner = object()

    def _owns(self, connection):
        return (connection is self._client._connection and connection is self._client._app.connection
                and connection.is_open)

    def _current(self, connection):
        return self._owns(connection) and self._ready()

    def _capture(self, connection, frame):
        if _MARK in frame.__dict__:
            return
        frame.__dict__[_MARK] = None
        scope = _scope(frame)
        me = self._self_id()
        if (scope is not None and type(me) is int and 0 < me < 2**63
                and scope[1] != me and self._current(connection)):
            frame.__dict__[_MARK] = _Observation(
                self._owner, connection, me, scope, monotonic() + _MAX_AGE,
                datetime.now(UTC) + timedelta(seconds=_MAX_AGE),
            )

    def take(self, frame):
        from pymax.protocol import InboundFrame

        if type(frame) is not InboundFrame:
            return None
        observed = frame.__dict__.get(_MARK)
        if type(observed) is not _Observation or observed.owner is not self._owner:
            return None
        frame.__dict__[_MARK] = None
        if (monotonic() >= observed.deadline or not self._current(observed.connection)
                or self._self_id() != observed.self_id or _scope(frame) != observed.scope):
            return None
        chat, sender = observed.scope
        return str(sender), str(chat), observed.expires_at

    def _attach(self, connection):
        from pymax.connection import ConnectionManager
        from pymax.protocol import InboundFrame, Opcode

        original = getattr(connection, "_handle_inbound", None)
        implementation = getattr(original, "__func__", None)
        if (type(connection) is not ConnectionManager or getattr(original, "__self__", None) is not connection
                or implementation is not ConnectionManager._handle_inbound
                or implementation.__module__ != "pymax.connection.connection"
                or implementation.__qualname__ != "ConnectionManager._handle_inbound"):
            return

        async def receive(frame):
            if type(frame) is InboundFrame:
                if frame.opcode == Opcode.NOTIF_TYPING:
                    self._capture(connection, frame)
                elif self._owns(connection):
                    service_receive.observe(frame)
            await original(frame)

        connection._handle_inbound = receive


def install(client, ready, self_id):
    from pymax import Client, WebClient, __version__

    kind = type(client)
    if __version__ != "2.5.0" or kind not in {Client, WebClient}:
        return None
    original = getattr(client, "_build_connection", None)
    implementation = getattr(original, "__func__", None)
    if (implementation is None or getattr(original, "__self__", None) is not client
            or implementation is not getattr(kind, "_build_connection", None)
            or implementation.__module__ != kind.__module__
            or implementation.__qualname__ != f"{kind.__name__}._build_connection"):
        return None

    source = TypingReceive(client, ready, self_id)

    def build():
        # BaseClient.connect calls _ensure_runtime again and replaces the first
        # unopened connection. Attach only to this client's real constructed
        # connection, before its receive loop can schedule any dispatcher task.
        connection = original()
        source._attach(connection)
        return connection

    client._build_connection = build
    return source
