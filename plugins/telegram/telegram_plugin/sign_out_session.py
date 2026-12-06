"""Original AccountStart-owned SQLite session cleanup, never logout authority.

All application session pathname creation/open/reopen enters this module's
namespace gate. A final lease excludes those cooperative application writers and
holds no-follow directory/main descriptors through close, unlink and directory
sync. An advisory flock is NOT an atomic conditional unlink against arbitrary
uncooperative same-uid filesystem mutation. Parent Native/Host lifecycle fences
must retain the original account/root and settle all original transport work.
"""
import contextlib
import fcntl
import hashlib
import inspect
import os
import re
import stat
import threading
import types
import weakref
from dataclasses import dataclass
from pathlib import Path

from contact_hub_sdk import Account, current_request, errors as rpc, types as dto
from contact_hub_sdk.transport import RequestContext
from telethon import TelegramClient
from telethon.sessions import SQLiteSession

_NAME = "telegram.session"
_SIDECARS = tuple(_NAME + suffix for suffix in ("-journal", "-wal", "-shm"))
_LOCK = threading.RLock()
_SPACES = {}
_RECORDS = weakref.WeakKeyDictionary()
_SESSIONS = weakref.WeakKeyDictionary()
_BIND = object()
_CURSOR = SQLiteSession._cursor
_CLOSE = SQLiteSession.close
_SQLITE_DIGESTS = {'__init__': 'aa5d44707355b86ca565c9710cac96fa07f3ab93c9242c1a9d57e7217624f159', '_cursor': 'eea1a4c9e982e3dafdd317518cc9156ed18253bd3826566f07cc27c50acb927a', 'close': 'f6be134d99e63a312e57080728e724270e1ccfe552f8036baade1d63acb0e54d', 'save': '44fd3f2c0d0bbfb863fd24b0e2e3a40379b120f662016702267eb020a4d5ea67', 'set_dc': '66f0700ec53ea98db958bb67d118c06da17ddc085bd13325b9137501a6ecfc03', '_update_session_table': '1ec7854310b35ca7d7c8958af5b499ef583c40849b361529b91f4add420a05b4'}
_SQLITE = tuple((name, getattr(SQLiteSession, name), getattr(SQLiteSession, name).__code__)
                for name in _SQLITE_DIGESTS)
try:
    _SQLITE_SOURCES = all(hashlib.sha256(inspect.getsource(getattr(SQLiteSession, name)).encode()).hexdigest() == sha
                          for name, sha in _SQLITE_DIGESTS.items())
except (OSError, TypeError):
    _SQLITE_SOURCES = False


def unavailable():
    return rpc.Unavailable("The original private session cleanup is unavailable.")


def _mount(fd):
    # Fixed Linux descriptor metadata, never a renderer/native-selected path.
    raw_fd = os.open("/proc/self/fdinfo/" + str(fd), os.O_RDONLY | os.O_CLOEXEC)
    try:
        raw = os.read(raw_fd, 4097)
    finally:
        os.close(raw_fd)
    if len(raw) > 4096:
        raise unavailable()
    match = re.search(rb"(?m)^mnt_id:\s*([0-9]+)$", raw)
    if match is None:
        raise unavailable()
    return int(match.group(1))


def _facts(fd):
    row = os.fstat(fd)
    return (row.st_dev, row.st_ino, row.st_mode, row.st_uid, row.st_nlink, _mount(fd))


def _directory_facts(fd):
    row = _facts(fd)
    # Directory child counts may legitimately change under unrelated accounts.
    # Identity/mount/owner/mode are the anchor, not a mutable descendant count.
    return row[:4] + (0,) + row[5:]


def _file(facts):
    return (stat.S_ISREG(facts[2]) and stat.S_IMODE(facts[2]) == 0o600
            and facts[3] == os.geteuid() and facts[4] == 1)


def _chain(directory):
    directory = Path(directory)
    if not directory.is_absolute() or len(directory.parts) > 128:
        raise unavailable()
    descriptors = []
    try:
        descriptors.append(os.open("/", os.O_RDONLY | os.O_DIRECTORY | os.O_CLOEXEC))
        for part in directory.parts[1:]:
            if not part or part in (".", "..") or len(os.fsencode(part)) > 255:
                raise unavailable()
            descriptors.append(os.open(part, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW
                                       | os.O_CLOEXEC, dir_fd=descriptors[-1]))
        facts = tuple(_directory_facts(fd) for fd in descriptors)
        return descriptors, facts
    except BaseException:
        for fd in reversed(descriptors):
            os.close(fd)
        raise


def _private(anchors):
    for row in anchors[-2:]:
        if not stat.S_ISDIR(row[2]) or stat.S_IMODE(row[2]) != 0o700 or row[3] != os.geteuid():
            raise unavailable()


def _close_chain(descriptors):
    for fd in reversed(descriptors):
        os.close(fd)


def _absent(directory_fd, name):
    try:
        os.stat(name, dir_fd=directory_fd, follow_symlinks=False)
    except FileNotFoundError:
        return True
    return False


def _no_sidecars(directory_fd):
    if not all(_absent(directory_fd, name) for name in _SIDECARS):
        raise unavailable()


class _Space:
    def __init__(self, path, anchors):
        self.path, self.anchors = path, anchors
        self.records = weakref.WeakSet()
        self.lease = None


class _Record:
    def __init__(self, space, client, session, main):
        self.space, self.client, self.session = space, weakref.ref(client), weakref.ref(session)
        self.main, self.owner, self.closed, self.sealed = main, None, False, False
        self.generation, self.last_closed_generation = 1, None


def _active(record):
    if not record.closed:
        return True
    if record.owner is None or record.sealed:
        return False
    try:
        account, _, _ = record.owner._current(closed_ok=True)
        return account.running is True
    except rpc.PluginError:
        return False


def _space(path, anchors):
    old = _SPACES.get(str(path))
    if old is not None:
        if old.lease is not None or any(_active(row) for row in old.records):
            raise unavailable()
        if not old.records:
            _SPACES.pop(str(path), None)
            old = None
    if old is not None and old.anchors != anchors:
        # Old closed observations never authorize a replacement namespace.
        _SPACES.pop(str(path), None)
        old = None
    if old is None:
        old = _SPACES[str(path)] = _Space(str(path), anchors)
    return old


@contextlib.contextmanager
def opening(directory):
    """The synchronous nonwaiting gate for every application session path/open.

    Directory creation belongs to Core/account startup; callers may prepare an
    absent directory before this gate only while no original account is running.
    """
    if not _LOCK.acquire(blocking=False):
        raise unavailable()
    descriptors = []
    try:
        descriptors, anchors = _chain(directory)
        space = _space(directory, anchors)
        fcntl.flock(descriptors[-1], fcntl.LOCK_EX | fcntl.LOCK_NB)
        yield descriptors[-1], space
    finally:
        try:
            _close_chain(descriptors)
        finally:
            _LOCK.release()


def tracked(client, path, space, directory_fd):
    """Called by the original make_client while its opening gate is held."""
    if type(client) is not TelegramClient or type(client.session) is not SQLiteSession:
        return
    session = client.session
    if session.filename != str(path) or getattr(session._cursor, "__func__", None) is not _CURSOR:
        raise unavailable()
    fd = os.open(_NAME, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_CLOEXEC,
                 dir_fd=directory_fd)
    try:
        main = _facts(fd)
        if not _file(main):
            raise unavailable()
    finally:
        os.close(fd)
    record = _Record(space, client, session, main)
    _RECORDS[client] = record
    _SESSIONS[session] = record
    space.records.add(record)
    # Keep the original concrete SQLiteSession type; only controlled reopen is
    # wrapped. Existing SQLite operations/close retain the original implementation.
    session._cursor = types.MethodType(_cursor, session)


def _cursor(session):
    with _LOCK:
        row = _SESSIONS.get(session)
        if row is None or row.session() is not session or row.client() is None:
            raise unavailable()
        lease = row.space.lease
        if lease is not None and lease.record is not row:
            raise unavailable()
        if session._conn is not None:
            return _CURSOR(session)  # Existing owned handle may finish normal teardown.
        if row.sealed or lease is not None:
            raise unavailable()
        if row.owner is not None:
            account, _, _ = row.owner._current(closed_ok=True)
            if account.running is not True:
                raise unavailable()
        if (_SPACES.get(row.space.path) is not row.space
                or any(other is not row and _active(other) for other in row.space.records)
                or row.generation >= 2**63 - 1):
            raise unavailable()
        descriptors, anchors = _chain(row.space.path)
        fd = None
        try:
            if anchors != row.space.anchors:
                raise unavailable()
            fcntl.flock(descriptors[-1], fcntl.LOCK_EX | fcntl.LOCK_NB)
            fd = os.open(_NAME, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_CLOEXEC,
                         dir_fd=descriptors[-1])
            if _facts(fd) != row.main:
                raise unavailable()
            # Normal _supervise reconnect reopens the SAME active original
            # SQLiteSession, under the same cooperative namespace gate. It does
            # not reuse a sign-out read's old SQLite-open interval.
            cursor = _CURSOR(session)
            row.closed = False
            row.generation += 1
            return cursor
        finally:
            if fd is not None:
                os.close(fd)
            _close_chain(descriptors)


def closed(client):
    """Record actual close, not cancellation or an empty ownership map."""
    with _LOCK:
        row = _RECORDS.get(client)
        if row is not None and row.session() is client.session:
            if client.session._conn is not None:
                raise unavailable()
            row.closed = True
            row.last_closed_generation = row.generation


@dataclass(frozen=True, repr=False)
class Snapshot:
    """Detached original filesystem facts. No fd/worker/network owner is kept."""
    issuer: object
    anchors: tuple
    main: tuple
    generation: int


class _Noncopyable:
    def __copy__(self):
        raise TypeError("original cleanup capability cannot be copied")

    def __deepcopy__(self, _):
        raise TypeError("original cleanup capability cannot be copied")

    def __reduce_ex__(self, _):
        raise TypeError("original cleanup capability cannot be serialized")


class SessionOwner(_Noncopyable):
    def __init__(self, issuer, account, client, row, params):
        if issuer is not _BIND:
            raise unavailable()
        self._issuer, self._nonce = issuer, object()
        self._account, self._client = weakref.ref(account), weakref.ref(client)
        self._plugin, self._connection = weakref.ref(account.plugin), weakref.ref(account.plugin._conn)
        self._session, self._row, self._params = weakref.ref(client.session), row, params
        self._account_id, self._state_dir = account.id, str(account.state_dir)
        self._path = str(account.state_dir / _NAME)

    def _current(self, *, closed_ok=False):
        account, client, session = self._account(), self._client(), self._session()
        plugin, connection = self._plugin(), self._connection()
        if (not pinned() or self._issuer is not _BIND or account is None or client is None or session is None
                or type(account) is not Account or type(client) is not TelegramClient
                or type(session) is not SQLiteSession or account.params is not self._params
                or type(self._params) is not dto.AccountStartParams
                or account.id != self._account_id or self._params.account_id != account.id
                or str(account.state_dir) != self._state_dir or self._params.state_dir != self._state_dir
                or plugin is None or connection is None or account.plugin is not plugin
                or plugin._conn is not connection or plugin.accounts.get(account.id) is not account
                or account.data.get("client") is not client or client.session is not session
                or session.filename != self._path or _RECORDS.get(client) is not self._row
                or self._row.owner is not self or self._row.session() is not session
                or self._row.client() is not client or not closed_ok and self._row.closed
                or getattr(session._cursor, "__func__", None) is not _cursor
                or SQLiteSession._cursor is not _CURSOR or SQLiteSession.close is not _CLOSE):
            raise unavailable()
        return account, client, session

    def snapshot(self):
        with _LOCK:
            self._current()
            if self._row.space.lease is not None:
                raise unavailable()
            descriptors, anchors = _chain(self._state_dir)
            fd = None
            try:
                _private(anchors)
                if anchors != self._row.space.anchors:
                    raise unavailable()
                _no_sidecars(descriptors[-1])
                fd = os.open(_NAME, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_CLOEXEC,
                             dir_fd=descriptors[-1])
                main = _facts(fd)
                if not _file(main) or main != self._row.main:
                    raise unavailable()
                return Snapshot(self._nonce, anchors, main, self._row.generation)
            finally:
                if fd is not None:
                    os.close(fd)
                _close_chain(descriptors)

    def acquire(self, snapshot, check):
        """Acquire only under the actual original reviewed final's context.

        `check` is the parent Native original-final guard, not a wire flag. This
        helper protects file ownership; it does not manufacture remote ACKs.
        """
        account, _, _ = self._current()
        ctx = current_request()
        if (type(snapshot) is not Snapshot or snapshot.issuer is not self._nonce
                or not callable(check) or getattr(check, "__self__", None) is None
                or type(ctx) is not RequestContext or ctx.method != "account.sign_out"
                or ctx.account is not account or ctx.conn is not account.plugin._conn
                or type(ctx.id) is not int or not 0 < ctx.id < 2**63
                or ctx.conn._inflight.get(ctx.id, (None, None))[1] is not ctx):
            raise unavailable()
        check()
        return CleanupLease(_BIND, self, snapshot, check)


class CleanupLease(_Noncopyable):
    def __init__(self, issuer, owner, snapshot, check):
        if issuer is not _BIND:
            raise unavailable()
        self.owner, self.record, self.snapshot, self._guard = owner, owner._row, snapshot, check
        self._descriptors, self._fd = [], None
        self._closed, self._unlinked, self._completed = False, False, False
        self._close_failed = False
        self._guard_identity = (check.__self__, getattr(check, "__func__", None))
        if not _LOCK.acquire(blocking=False):
            raise unavailable()
        try:
            owner._current()
            if (self.record.space.lease is not None or snapshot.generation != self.record.generation
                    or any(other is not self.record and _active(other) for other in self.record.space.records)):
                raise unavailable()
            self._descriptors, anchors = _chain(owner._state_dir)
            _private(anchors)
            if anchors != snapshot.anchors or anchors != self.record.space.anchors:
                raise unavailable()
            fcntl.flock(self._descriptors[-1], fcntl.LOCK_EX | fcntl.LOCK_NB)
            _no_sidecars(self._descriptors[-1])
            self._fd = os.open(_NAME, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_CLOEXEC,
                               dir_fd=self._descriptors[-1])
            if _facts(self._fd) != snapshot.main or snapshot.main != self.record.main:
                raise unavailable()
            self.record.space.lease = self
            self.record.sealed = True
        except BaseException:
            self._close_descriptors()
            raise
        finally:
            _LOCK.release()

    def check(self):
        if (self._closed or self.record.space.lease is not self
                or self.snapshot.generation != self.record.generation
                or (self._guard.__self__, getattr(self._guard, "__func__", None)) != self._guard_identity):
            raise unavailable()
        self._guard()
        self.owner._current(closed_ok=True)
        descriptors, anchors = _chain(self.owner._state_dir)
        try:
            if anchors != self.snapshot.anchors or tuple(_directory_facts(fd) for fd in self._descriptors) != anchors:
                raise unavailable()
        finally:
            _close_chain(descriptors)
        if self._fd is None:
            raise unavailable()
        actual = _facts(self._fd)
        expected = self.snapshot.main
        if actual[:4] + actual[5:] != expected[:4] + expected[5:] or actual[4] != (0 if self._unlinked else 1):
            raise unavailable()
        if self._unlinked:
            if not _absent(self._descriptors[-1], _NAME):
                raise unavailable()
            _no_sidecars(self._descriptors[-1])
        else:
            row = os.stat(_NAME, dir_fd=self._descriptors[-1], follow_symlinks=False)
            expected = self.snapshot.main
            if (row.st_dev, row.st_ino, row.st_mode, row.st_uid, row.st_nlink) != expected[:5]:
                raise unavailable()

    def unlink(self):
        """Called by parent only after genuine remote ACK and all owned teardown.

        Thread safe for an actually awaited to_thread worker. No RLock is held
        across an await and the original fd remains open through directory sync.
        """
        if not _LOCK.acquire(blocking=False):
            raise unavailable()
        try:
            self.check()
            if self._unlinked:
                raise unavailable()  # No automatic retry of this local effect.
            _, client, session = self.owner._current(closed_ok=True)
            if (session._conn is not None or client._sender._user_connected is not False
                    or not self.record.closed or self.record.last_closed_generation != self.snapshot.generation):
                raise unavailable()
            if getattr(client, "_borrowed_senders", None):
                raise unavailable()
            for name in ("_updates_handle", "_keepalive_handle"):
                task = getattr(client, name, None)
                if task is not None and not task.done():
                    raise unavailable()
            if getattr(client, "_event_handler_tasks", None):
                raise unavailable()
            for name in ("_send_loop_handle", "_recv_loop_handle"):
                task = getattr(client._sender, name, None)
                if task is not None and not task.done():
                    raise unavailable()
            _no_sidecars(self._descriptors[-1])
            # This synchronous sequence is inside the actual cooperative
            # namespace exclusion shared by all application path/open/reopen
            # entry points. It is not claimed atomic against hostile OS writers.
            self.check()
            os.unlink(_NAME, dir_fd=self._descriptors[-1])
            self._unlinked = True
            if not _absent(self._descriptors[-1], _NAME):
                raise unavailable()
            _no_sidecars(self._descriptors[-1])
            os.fsync(self._descriptors[-1])
            self.check()
            self._completed = True
        finally:
            _LOCK.release()

    @property
    def completed(self):
        return self._completed

    def _close_descriptors(self):
        error = None
        if self._fd is not None:
            try:
                os.close(self._fd)
            except OSError as cause:
                error = cause
            else:
                self._fd = None
        remaining = []
        for fd in reversed(self._descriptors):
            try:
                os.close(fd)
            except OSError as cause:
                error = error or cause
                remaining.append(fd)
        self._descriptors = list(reversed(remaining))
        if error is not None:
            raise unavailable() from None

    def close(self):
        with _LOCK:
            if self._closed:
                return
            if self._close_failed:
                # A failed close has no reusable descriptor-number authority.
                # Parent retains actual ownership until owned process drain;
                # never retry against a possibly reused integer descriptor.
                raise unavailable()
            try:
                self._close_descriptors()
            except BaseException:
                self._close_failed = True
                raise
            self._closed = True
            if self.record.space.lease is self:
                self.record.space.lease = None

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.close()


def bind(account, client, path):
    """Mint from the actual SDK AccountStart hook, never a later path/DTO."""
    try:
        ctx = current_request()
        if (type(account) is not Account or type(client) is not TelegramClient
                or type(client.session) is not SQLiteSession or type(ctx) is not RequestContext
                or ctx is not account._start_ctx or ctx.account is not account
                or ctx.method != "account.start" or ctx.conn is not account.plugin._conn
                or ctx.conn._inflight.get(ctx.id, (None, None))[1] is not ctx
                or account.plugin.accounts.get(account.id) is not account
                or account.state_dir.name != "state"
                or account.data.get("client") is not client or Path(path) != account.state_dir / _NAME
                or type(account.params) is not dto.AccountStartParams):
            return None
        with _LOCK:
            row = _RECORDS.get(client)
            if row is None or row.owner is not None or row.closed or row.client() is not client:
                return None
            owner = SessionOwner(_BIND, account, client, row, account.params)
            row.owner = owner
            owner.snapshot()
            return owner
    except (OSError, ValueError, rpc.PluginError):
        return None


# Installation identity/code pins cover file namespace coordination and all
# capability operations. Parent advertises this purpose only with these facts.
_IMPLEMENTATIONS = tuple((name, globals()[name], globals()[name].__code__) for name in (
    "_mount", "_facts", "_directory_facts", "_file", "_chain", "_private", "_close_chain",
    "_absent", "_no_sidecars", "_active", "_space", "tracked", "_cursor", "closed", "bind"))
_METHODS = tuple((cls, name, fn, fn.__code__) for cls in (_Noncopyable, SessionOwner, CleanupLease)
                 for name, fn in vars(cls).items() if inspect.isfunction(fn))
_OPENING = (opening, opening.__code__, opening.__wrapped__, opening.__wrapped__.__code__)
from . import session as _runtime
_RUNTIME = tuple((name, getattr(_runtime, name), getattr(_runtime, name).__code__)
                 for name in ("session_path", "make_client", "disconnect"))


def pinned():
    return (_SQLITE_SOURCES
        and all(getattr(SQLiteSession, name) is fn and fn.__code__ is code for name, fn, code in _SQLITE)
        and all(globals().get(name) is fn and fn.__code__ is code for name, fn, code in _IMPLEMENTATIONS)
        and all(getattr(cls, name) is fn and fn.__code__ is code for cls, name, fn, code in _METHODS)
        and opening is _OPENING[0] and opening.__code__ is _OPENING[1]
        and opening.__wrapped__ is _OPENING[2] and opening.__wrapped__.__code__ is _OPENING[3]
        and all(getattr(_runtime, name) is fn and fn.__code__ is code for name, fn, code in _RUNTIME))
